"""Helpers for the transcoding tests (group Q): an ffmpeg wrapper that records
every encode, a long synthetic source, and ffprobe/ffmpeg measurements.

The wrapper is how a black-box test sees the server's ffmpeg runs: vod's
``-ffmpeg`` flag takes any executable, so a shell script that logs its argv and
then ``exec``s the real ffmpeg (or exits 1 in fail mode) shows how many runs
vod started and with which ``-ss``/``-start_number``.
"""

from __future__ import annotations

import os
import re
import shutil
import stat
import subprocess
from dataclasses import dataclass
from pathlib import Path

from regression.harness import ffprobe

#: Capability probes vod runs at startup; the wrapper passes them straight through.
PROBE_FLAGS = ("-version", "-encoders", "-decoders", "-filters")

#: Segment duration (vod's default) and the base timestamp offset B of plan §6.
SEGMENT_SECONDS = 4.0
BASE_OFFSET = 10.0


def real_ffmpeg() -> str | None:
    return shutil.which("ffmpeg")


@dataclass(frozen=True)
class Run:
    """One encode the wrapper saw: the pid it ran under and its argv."""

    pid: int
    argv: tuple[str, ...]

    @property
    def is_encode(self) -> bool:
        """True for an encode of a source: its input is vod's loopback ``/in/<token>`` URL.

        vod's hardware and tone-map probes are ffmpeg runs too (``-f lavfi -i
        testsrc2...``). They start in the background after the server is ready
        and are logged like any run, so a count of runs that includes them
        changes while a test runs.
        """
        source = self.value("-i")
        return source is not None and re.search(r"/in/[0-9a-f]+$", source) is not None

    def value(self, flag: str) -> str | None:
        """The argument after ``flag``, or None when the flag is absent."""
        if flag in self.argv:
            index = self.argv.index(flag)
            if index + 1 < len(self.argv):
                return self.argv[index + 1]
        return None


class Wrapper:
    """A fake ``ffmpeg`` executable that logs encodes.

    ``fail=True`` makes every encode print its argv (which carries the run's
    token) to stderr and exit 1; probes still reach the real ffmpeg so vod
    starts with transcoding enabled.
    """

    def __init__(self, directory: Path, real: str, *, fail: bool = False):
        directory.mkdir(parents=True, exist_ok=True)
        self.path = directory / "ffmpeg-wrapper.sh"
        self.log = directory / "encodes.log"
        self.log.touch()
        # vod probes as `ffmpeg -hide_banner -version`, so look at every argument.
        body = ["#!/bin/sh", 'for a in "$@"; do', '  case "$a" in']
        body.append(f'    {"|".join(PROBE_FLAGS)}) exec "{real}" "$@" ;;')
        body += ["  esac", "done"]
        body.append(f'echo "$$ $*" >> "{self.log}"')
        if fail:
            body.append('echo "wrapper failure: $*" >&2')
            body.append("exit 1")
        else:
            body.append(f'exec "{real}" "$@"')
        self.path.write_text("\n".join(body) + "\n", encoding="utf-8")
        self.path.chmod(self.path.stat().st_mode | stat.S_IXUSR)

    def runs(self) -> list[Run]:
        out = []
        for line in self.log.read_text(encoding="utf-8").splitlines():
            parts = line.split()
            if len(parts) > 1 and parts[0].isdigit():
                out.append(Run(int(parts[0]), tuple(parts[1:])))
        return out


def make_long_source(destination: Path, seconds: int = 300) -> Path:
    """Write a 1280x720 30 fps testsrc2 + sine H.264/AAC MP4 of ``seconds`` seconds."""
    ffmpeg = real_ffmpeg()
    assert ffmpeg, "ffmpeg is not on PATH"
    cmd = [
        ffmpeg, "-v", "error", "-y",
        "-f", "lavfi", "-i", f"testsrc2=size=1280x720:rate=30:duration={seconds}",
        "-f", "lavfi", "-i", f"sine=frequency=440:sample_rate=48000:duration={seconds}",
        "-c:v", "libx264", "-preset", "ultrafast", "-g", "60", "-pix_fmt", "yuv420p",
        "-c:a", "aac", "-b:a", "96k", "-shortest",
        "-movflags", "+faststart", str(destination),
    ]
    subprocess.run(cmd, check=True, capture_output=True, timeout=240)
    return destination


# ---------------------------------------------------------------------------
# measurements
# ---------------------------------------------------------------------------


def video_packets(path, selector: str = "v:0") -> list[ffprobe.Packet]:
    """Packets of the selected stream in decode order."""
    return ffprobe.packets(path, selector)


def first_pts(path, selector: str = "v:0") -> float:
    """Smallest presentation time (seconds) of the selected stream, via ffprobe."""
    out = ffprobe._run(
        ["-select_streams", selector, "-show_entries", "packet=pts_time", "-of", "csv=p=0", str(path)],
        60,
    )
    values = [float(line.split(",")[0]) for line in out.splitlines() if line.strip() and line.strip() != "N/A"]
    assert values, f"no timestamps for {selector} in {path}"
    return min(values)


def keyframe_flags(path, selector: str = "v:0") -> list[bool]:
    """Keyframe flag of each video packet, in presentation order."""
    out = ffprobe._run(
        ["-select_streams", selector, "-show_entries", "packet=pts_time,flags", "-of", "csv=p=0", str(path)],
        60,
    )
    rows = []
    for line in out.splitlines():
        parts = line.strip().split(",")
        if len(parts) >= 2 and parts[0] not in ("", "N/A"):
            rows.append((float(parts[0]), "K" in parts[1]))
    rows.sort()
    return [flag for _, flag in rows]


def profile_level(path) -> dict:
    """First video stream's ``profile``, ``level``, ``pix_fmt``, ``width``, ``height`` and codec."""
    streams = ffprobe.probe(path).get("streams", [])
    video = next(s for s in streams if s.get("codec_type") == "video")
    return {key: video.get(key) for key in ("codec_name", "profile", "level", "pix_fmt", "width", "height", "r_frame_rate")}


def audio_info(path) -> dict:
    streams = ffprobe.probe(path).get("streams", [])
    audio = next(s for s in streams if s.get("codec_type") == "audio")
    return {key: audio.get(key) for key in ("codec_name", "profile", "channels", "channel_layout")}


def _ffmpeg(args: list[str], timeout: float = 120) -> subprocess.CompletedProcess:
    cmd = [real_ffmpeg() or "ffmpeg", "-hide_banner", "-nostdin", *args]
    return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)


def extract_frame(
    source,
    destination: Path,
    *,
    after: float | None = None,
    seek: float | None = None,
    vf: str | None = None,
    filter_complex: str | None = None,
    output_seek: float | None = None,
) -> Path:
    """Decode one video frame to a PNG.

    ``after`` picks the first frame whose time is >= the value, counted from
    the start of the input (ffmpeg rebases a segment's 10 s offset to 0),
    ``seek`` is an input ``-ss`` and
    ``output_seek`` an output ``-ss`` (decodes from the start; exact).
    """
    args = ["-v", "error", "-y"]
    if seek is not None:
        args += ["-ss", f"{seek:.3f}"]
    args += ["-i", str(source)]
    if filter_complex is not None:
        args += ["-filter_complex", filter_complex]
    chain = []
    if after:
        chain.append(f"select=gte(t\\,{after:.3f})")
    if vf:
        chain.append(vf)
    if chain:
        args += ["-vf", ",".join(chain)]
    if output_seek is not None:
        args += ["-ss", f"{output_seek:.3f}"]
    args += ["-fps_mode", "passthrough", "-frames:v", "1", str(destination)]
    done = _ffmpeg(args)
    assert done.returncode == 0 and destination.exists(), f"ffmpeg {' '.join(args)}: {done.stderr}"
    return destination


def psnr(a: Path, b: Path, *, crop: tuple[int, int, int, int] | None = None) -> float:
    """Average PSNR (dB) between two images, optionally of the ``(x, y, w, h)`` box."""
    graph = "psnr"
    if crop is not None:
        x, y, w, h = crop
        graph = f"[0:v]crop={w}:{h}:{x}:{y}[a];[1:v]crop={w}:{h}:{x}:{y}[b];[a][b]psnr"
    done = _ffmpeg(["-v", "info", "-i", str(a), "-i", str(b), "-lavfi", graph, "-f", "null", "-"])
    match = re.search(r"average:(inf|[0-9.]+)", done.stderr)
    assert match, f"no PSNR in ffmpeg output: {done.stderr[-500:]}"
    return float("inf") if match.group(1) == "inf" else float(match.group(1))


def cpu_seconds(pid: int) -> float | None:
    """Accumulated CPU time of ``pid`` (user+system) in seconds, or None when gone."""
    out = subprocess.run(["ps", "-o", "time=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    if not out:
        return None
    seconds = 0.0
    for part in out.split(":"):
        seconds = seconds * 60 + float(part)
    return seconds


def alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    # a zombie answers kill(0); ps -o stat tells them apart
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    return bool(state) and not state.startswith("Z")
