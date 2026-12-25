"""Timeline fixtures and a frame-index reader for the timeline test (group R).

Every frame of the generated fixtures carries its own index as a 16-bit code in
16 squares along the top-left edge, so a decoded frame can be matched to the
same frame in another rendition no matter which timestamps it carries.
"""

from __future__ import annotations

import subprocess
from pathlib import Path

from regression.harness import ffprobe
from regression.harness.transcode import real_ffmpeg

WIDTH, HEIGHT, FPS, SECONDS = 1920, 1080, 25, 10
SQUARE = 48
BITS = 16

FIXTURE_NAMES = ("zero_start.mp4", "bframes.mp4", "nonzero_start.mp4", "editlist.mp4", "bframes.mkv")

_CODE_FILTER = (
    "geq=lum='if(lt(X,768)*lt(Y,48),255*mod(floor(N/pow(2,floor(X/48))),2),lum(X,Y))'"
    ":cb='if(lt(X,768)*lt(Y,48),128,cb(X,Y))':cr='if(lt(X,768)*lt(Y,48),128,cr(X,Y))'"
)

_X264 = ["-c:v", "libx264", "-preset", "veryfast", "-crf", "18", "-pix_fmt", "yuv420p", "-g", "25", "-sc_threshold", "0"]


def _run(cmd: list[str], timeout: float = 300) -> None:
    subprocess.run(cmd, check=True, capture_output=True, timeout=timeout)


def _encode(dest: Path, vf: str, video_extra: list[str], pre_input: list[str] | None = None) -> None:
    ffmpeg = real_ffmpeg()
    assert ffmpeg, "ffmpeg is not on PATH"
    cmd = [ffmpeg, "-v", "error", "-y"]
    cmd += ["-f", "lavfi", "-i", f"testsrc2=size={WIDTH}x{HEIGHT}:rate={FPS}:duration={SECONDS}"]
    cmd += (pre_input or []) + ["-f", "lavfi", "-i", f"sine=frequency=440:sample_rate=48000:duration={SECONDS}"]
    cmd += ["-vf", vf, *_X264, *video_extra, "-c:a", "aac", "-b:a", "96k", "-shortest", str(dest)]
    _run(cmd)


def make_timeline_fixtures(directory: Path) -> dict[str, Path]:
    """Write the five timeline fixtures into ``directory`` and return name -> path."""
    ffmpeg = real_ffmpeg()
    assert ffmpeg, "ffmpeg is not on PATH"
    directory.mkdir(parents=True, exist_ok=True)
    out = {name: directory / name for name in FIXTURE_NAMES}

    _encode(out["zero_start.mp4"], _CODE_FILTER, ["-bf", "0", "-movflags", "+faststart"])
    _encode(
        out["bframes.mp4"], _CODE_FILTER,
        ["-bf", "3", "-b_strategy", "2", "-movflags", "+faststart+negative_cts_offsets"],
    )
    _encode(
        out["nonzero_start.mp4"], _CODE_FILTER + ",setpts=PTS+5/TB",
        ["-bf", "0", "-avoid_negative_ts", "disabled", "-movflags", "+faststart"],
    )
    _run([
        ffmpeg, "-v", "error", "-y", "-ss", "0.5", "-i", str(out["bframes.mp4"]),
        "-c", "copy", "-t", "8", "-movflags", "+faststart", str(out["editlist.mp4"]),
    ])
    _run([ffmpeg, "-v", "error", "-y", "-i", str(out["bframes.mp4"]), "-c", "copy", str(out["bframes.mkv"])])
    return out


def frames(source: str | Path) -> list[tuple[float, int]]:
    """``(pts_time, index)`` of each video frame of ``source`` (file or URL), in output order.

    The index is decoded from the code squares; the PTS is ffprobe's raw
    ``pts_time`` (unshifted). The two lists are paired by order.
    """
    ffmpeg = real_ffmpeg()
    assert ffmpeg, "ffmpeg is not on PATH"
    vf = f"scale={WIDTH}:{HEIGHT}:flags=neighbor,crop={BITS * SQUARE}:{SQUARE}:0:0,scale={BITS}:1:flags=area,format=gray"
    raw = subprocess.run(
        [ffmpeg, "-v", "error", "-i", str(source), "-map", "0:v:0", "-fps_mode", "passthrough",
         "-vf", vf, "-f", "rawvideo", "-"],
        check=True, capture_output=True, timeout=600,
    ).stdout
    assert len(raw) % BITS == 0, f"raw output of {len(raw)} bytes is not a multiple of {BITS}"
    indices = []
    for off in range(0, len(raw), BITS):
        chunk = raw[off:off + BITS]
        indices.append(sum(1 << k for k in range(BITS) if chunk[k] >= 128))

    text = ffprobe._run(
        ["-select_streams", "v", "-show_frames", "-show_entries", "frame=pts_time", "-of", "csv=p=0", str(source)],
        600,
    )
    times = [float(line.split(",")[0]) for line in text.splitlines() if line.strip() and line.split(",")[0] != "N/A"]
    assert len(times) == len(indices), f"{source}: {len(times)} timestamps but {len(indices)} decoded frames"
    return list(zip(times, indices))
