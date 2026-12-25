"""Independent media oracle: concatenate served segments, then ffprobe/ffmpeg them.

Everything the tests need to judge bytes lands here: writing initialization plus
media segments to a file a demuxer can read, measuring packet counts, keyframes
and presentation timestamps, running a whole-stream decode, strict WebVTT cue
parsing and the cheap container checks (MPEG-TS sync bytes, ISO-BMFF fragments,
WebM headers) that catch truncation before ffmpeg's leniency would.
"""

from __future__ import annotations

import re
import struct
import subprocess
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable, Sequence

from regression.harness import ffprobe, mp4box


class MediaError(RuntimeError):
    """Served bytes do not satisfy the media contract being checked."""

    def __init__(self, message: str, *, cmd: Sequence[str] | None = None, stderr: str = ""):
        super().__init__(message)
        self.cmd = list(cmd or [])
        self.stderr = stderr


@dataclass(frozen=True)
class PacketStats:
    count: int
    keyframes: int
    pts: tuple[int, ...]
    dts: tuple[int, ...]

    def pts_seconds(self, time_base: float) -> list[float]:
        return [value * time_base for value in self.pts]


@dataclass(frozen=True)
class Stream:
    index: int
    codec_type: str
    codec_name: str | None
    time_base: float
    duration: float | None
    tail_duration: float | None
    packets: PacketStats

    def pts_seconds(self) -> list[float]:
        return self.packets.pts_seconds(self.time_base)

    def dts_seconds(self) -> list[float]:
        return [value * self.time_base for value in self.packets.dts]

    def extent_seconds(self) -> float:
        """Presentation extent: last minus first PTS plus the last frame's duration."""
        pts = self.pts_seconds()
        if not pts:
            return 0.0
        return max(pts) - min(pts) + (self.tail_duration or 0.0)

    def max_pts_step(self) -> float:
        deltas = pts_deltas(self)
        return max(deltas) if deltas else 0.0

    def max_dts_step(self) -> float:
        values = sorted(self.dts_seconds())
        deltas = [later - earlier for earlier, later in zip(values, values[1:])]
        return max(deltas) if deltas else 0.0


@dataclass(frozen=True)
class MediaInfo:
    duration: float | None
    streams: tuple[Stream, ...]

    def by_type(self, codec_type: str) -> list[Stream]:
        return [stream for stream in self.streams if stream.codec_type == codec_type]

    def first(self, codec_type: str) -> Stream:
        matches = self.by_type(codec_type)
        if not matches:
            raise MediaError(f"no {codec_type} stream in {[s.codec_type for s in self.streams]}")
        return matches[0]


def _time_base(raw: str | None) -> float:
    if not raw or "/" not in raw:
        return 1.0
    numerator, denominator = raw.split("/", 1)
    try:
        return float(numerator) / float(denominator)
    except (ValueError, ZeroDivisionError):
        return 1.0


def _float(value) -> float | None:
    if value is None:
        return None
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def analyse(path_or_url) -> MediaInfo:
    """Probe *path_or_url* and collect per-stream packet, keyframe and PTS data."""
    payload = ffprobe.probe(path_or_url)
    streams: list[Stream] = []
    for raw in payload.get("streams", []):
        index = int(raw["index"])
        time_base = _time_base(raw.get("time_base"))
        packets = ffprobe.packets(path_or_url, str(index))
        timed = [packet for packet in packets if packet.pts is not None]
        tail = max(timed, key=lambda packet: packet.pts) if timed else None
        stats = PacketStats(
            count=len(packets),
            keyframes=sum(1 for packet in packets if packet.keyframe),
            pts=tuple(packet.pts for packet in timed),
            dts=tuple(packet.dts for packet in packets if packet.dts is not None),
        )
        streams.append(
            Stream(
                index=index,
                codec_type=raw.get("codec_type", "unknown"),
                codec_name=raw.get("codec_name"),
                time_base=time_base,
                duration=_float(raw.get("duration")),
                tail_duration=None if tail is None or tail.duration is None else tail.duration * time_base,
                packets=stats,
            )
        )
    duration = _float(payload.get("format", {}).get("duration"))
    if duration is None:
        # Pipe-written Matroska has no Duration element (ffprobe reports N/A):
        # fall back to the packet extent of the longest audio/video stream.
        extents = [s.extent_seconds() for s in streams if s.codec_type in ("video", "audio")]
        duration = max(extents) if extents and max(extents) > 0 else None
    return MediaInfo(duration=duration, streams=tuple(streams))


def concat(parts: Iterable[bytes], destination: Path) -> Path:
    """Write *parts* back to back to *destination* and return it."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    with destination.open("wb") as handle:
        for part in parts:
            handle.write(part)
    return destination


def segment_file(
    destination: Path,
    init: bytes | None,
    segments: Sequence[bytes],
    *,
    with_init: bool,
) -> Path:
    """Write an initialization segment (when the container needs one) + segments."""
    parts: list[bytes] = []
    if with_init:
        if init is None:
            raise MediaError("container needs an initialization segment but none was served")
        parts.append(init)
    parts.extend(segments)
    if not parts:
        raise MediaError("no segments to write")
    return concat(parts, destination)


def check_ts_framing(body: bytes, *, label: str = "segment") -> None:
    """Every 188-byte MPEG-TS packet must start with the 0x47 sync byte."""
    if len(body) < 188:
        raise MediaError(f"{label}: {len(body)} bytes is shorter than one MPEG-TS packet")
    if len(body) % 188:
        raise MediaError(f"{label}: {len(body)} bytes is not a multiple of 188")
    for offset in range(0, len(body), 188):
        if body[offset] != 0x47:
            raise MediaError(f"{label}: MPEG-TS sync byte missing at offset {offset}")


def check_fragmented_mp4(init: bytes, segments: Sequence[bytes]) -> list[str]:
    """Structurally parse init and every fragment; return consistency problems.

    A ``traf`` with ``tfhd``/``tfdt`` and no ``trun`` is an empty track fragment,
    which vod emits for the video track in a short tail segment that only carries
    audio; it is accepted here but every other structural rule stays strict.
    """
    problems: list[str] = []
    try:
        parsed = mp4box.parse_init(init)
    except mp4box.ParseError as exc:
        raise MediaError(f"init segment is malformed: {exc}") from exc
    track_ids = {track.track_id for track in parsed.tracks}
    for number, body in enumerate(segments, 1):
        try:
            fragment = mp4box.parse_fragment(body)
        except mp4box.ParseError as exc:
            if "has no trun" not in str(exc):
                raise MediaError(f"fragment {number} is malformed: {exc}") from exc
            problems.extend(_empty_traf_problems(body, track_ids, number))
            continue
        for traf in fragment.trafs:
            if traf.track_id not in track_ids:
                problems.append(
                    f"fragment {number} addresses track {traf.track_id}, "
                    f"init declares {sorted(track_ids)}"
                )
            if not traf.samples:
                problems.append(f"fragment {number} has no samples for track {traf.track_id}")
    return problems


def _empty_traf_problems(body: bytes, track_ids: set[int], number: int) -> list[str]:
    """Validate a fragment whose first traf has no trun, without relaxing the rest."""
    problems: list[str] = []
    try:
        top = list(mp4box.boxes(body))
    except mp4box.ParseError as exc:
        raise MediaError(f"fragment {number} is malformed: {exc}") from exc
    moof = next((box for box in top if box.type == "moof"), None)
    mdat = next((box for box in top if box.type == "mdat"), None)
    if moof is None or mdat is None:
        raise MediaError(f"fragment {number} is missing moof or mdat")
    if mdat.payload_offset == mdat.end:
        problems.append(f"fragment {number} has an empty mdat")
    samples = 0
    for traf in (
        box for box in mp4box.boxes(body, moof.payload_offset, moof.end) if box.type == "traf"
    ):
        children = list(mp4box.boxes(body, traf.payload_offset, traf.end))
        types = [child.type for child in children]
        if "tfhd" not in types:
            problems.append(f"fragment {number}: traf is missing tfhd")
            continue
        tfhd = children[types.index("tfhd")]
        track_id = struct.unpack_from(">I", body, tfhd.payload_offset + 4)[0]
        if track_id not in track_ids:
            problems.append(
                f"fragment {number} addresses track {track_id}, "
                f"init declares {sorted(track_ids)}"
            )
        if "trun" in types:
            samples += 1
    if samples == 0:
        problems.append(f"fragment {number} carries no samples")
    return problems


def check_webm(init: bytes, segments: Sequence[bytes]) -> list[str]:
    """Check the EBML header and that every fragment starts a Cluster."""
    problems: list[str] = []
    if not init.startswith(b"\x1aE\xdf\xa3"):
        raise MediaError("WebM init segment does not start with an EBML header")
    for number, body in enumerate(segments, 1):
        if not body.startswith(b"\x1fC\xb6u"):
            problems.append(f"WebM fragment {number} does not start with a Cluster element")
    return problems


def vtt_timestamp_map(text: str) -> str | None:
    """Return the ``X-TIMESTAMP-MAP`` header value, or None when absent."""
    for line in text.splitlines():
        if line.startswith("WEBVTT"):
            continue
        if not line.strip():
            break
        if line.upper().startswith("X-TIMESTAMP-MAP="):
            return line.split("=", 1)[1].strip()
    return None


_TIMESTAMP = re.compile(
    r"^(?:(\d+):)?(\d{2}):(\d{2})[.,](\d{3})$"
)


def _timestamp_seconds(raw: str) -> float:
    match = _TIMESTAMP.match(raw.strip())
    if match is None:
        raise MediaError(f"invalid WebVTT timestamp {raw!r}")
    hours, minutes, seconds, millis = match.groups()
    return int(hours or 0) * 3600 + int(minutes) * 60 + int(seconds) + int(millis) / 1000


@dataclass(frozen=True)
class Cue:
    start: float
    end: float
    text: str


def vtt_cues(text: str) -> list[Cue]:
    """Parse WebVTT cues strictly; malformed cue timing raises MediaError."""
    lines = text.splitlines()
    if not lines or not lines[0].strip().startswith("WEBVTT"):
        raise MediaError("WebVTT body does not start with WEBVTT")
    cues: list[Cue] = []
    index = 1
    while index < len(lines):
        line = lines[index]
        if "-->" not in line:
            index += 1
            continue
        start_raw, end_raw = [part.strip() for part in line.split("-->", 1)]
        end_raw = end_raw.split()[0] if end_raw.split() else end_raw
        body: list[str] = []
        index += 1
        while index < len(lines) and lines[index].strip():
            body.append(lines[index])
            index += 1
        cues.append(
            Cue(
                start=_timestamp_seconds(start_raw),
                end=_timestamp_seconds(end_raw),
                text="\n".join(body),
            )
        )
    return cues


def pts_deltas(stream: Stream) -> list[float]:
    """Sorted presentation-timestamp gaps in seconds, duplicates included."""
    ordered = sorted(stream.pts_seconds())
    return [later - earlier for earlier, later in zip(ordered, ordered[1:])]


def max_frame_interval(stream: Stream) -> float:
    """Largest observed presentation step, i.e. the slowest frame in the source."""
    deltas = pts_deltas(stream)
    return max(deltas) if deltas else 0.0


def ffmpeg_decode(
    source,
    *,
    copy: bool,
    seconds: float | None = None,
    allowed_warnings: Sequence[str] = (),
    timeout: float = 120,
) -> None:
    """Run ``ffmpeg ... -f null -`` and require exit 0 with no unexpected stderr."""
    cmd = ["ffmpeg", "-v", "error"]
    if seconds is not None:
        cmd += ["-t", f"{seconds:g}"]
    cmd += ["-i", str(source)]
    if copy:
        cmd += ["-c", "copy"]
    cmd += ["-f", "null", "-"]
    try:
        completed = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    except FileNotFoundError as exc:
        raise MediaError("ffmpeg is not installed", cmd=cmd, stderr=str(exc)) from exc
    except subprocess.TimeoutExpired as exc:
        stderr = exc.stderr if isinstance(exc.stderr, str) else ""
        raise MediaError(f"ffmpeg timed out after {timeout:g}s", cmd=cmd, stderr=stderr) from exc
    unexpected = [
        line
        for line in completed.stderr.splitlines()
        if line.strip() and not any(re.search(pattern, line) for pattern in allowed_warnings)
    ]
    if completed.returncode != 0 or unexpected:
        raise MediaError(
            f"ffmpeg {source} exited {completed.returncode} with unexpected stderr",
            cmd=cmd,
            stderr=completed.stderr,
        )


