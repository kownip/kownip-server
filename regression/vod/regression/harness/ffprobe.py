"""Small ffprobe wrapper used as the independent media oracle.

Every ffprobe invocation is explicit; failures raise :class:`ProbeError` carrying
the command and the stderr text so a test failure is reproducible.
"""

from __future__ import annotations

import json
import shutil
import subprocess
from dataclasses import dataclass


class ProbeError(RuntimeError):
    """ffprobe failed or produced output that is not the promised JSON."""

    def __init__(
        self,
        message: str,
        cmd: list[str],
        stderr: str,
        returncode: int | None,
    ):
        super().__init__(message)
        self.cmd = cmd
        self.stderr = stderr
        self.returncode = returncode


@dataclass(frozen=True)
class Packet:
    pts: int | None
    dts: int | None
    duration: int | None
    size: int | None
    keyframe: bool
    pos: int | None


def have_ffprobe() -> bool:
    """True when ``ffprobe`` is on PATH."""
    return shutil.which("ffprobe") is not None


def _run(args: list[str], timeout: float) -> str:
    cmd = ["ffprobe", "-v", "error", *args]
    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    except FileNotFoundError as exc:
        raise ProbeError("ffprobe is not installed", cmd, str(exc), None) from exc
    except subprocess.TimeoutExpired as exc:
        raise ProbeError(
            f"ffprobe timed out after {timeout}s",
            cmd,
            (exc.stderr or "") if isinstance(exc.stderr, str) else "",
            None,
        ) from exc
    if proc.returncode != 0:
        raise ProbeError(
            f"ffprobe failed (exit {proc.returncode}): {proc.stderr.strip()}",
            cmd,
            proc.stderr,
            proc.returncode,
        )
    return proc.stdout


def probe(path_or_url, timeout: float = 30) -> dict:
    """Run ``-show_format -show_streams`` and return the parsed JSON."""
    output = _run(
        [
            "-show_format",
            "-show_streams",
            "-of",
            "json",
            str(path_or_url),
        ],
        timeout,
    )
    try:
        return json.loads(output)
    except json.JSONDecodeError as exc:
        raise ProbeError(f"ffprobe returned invalid JSON: {exc}", [], output, None) from exc


def duration(path_or_url, timeout: float = 30) -> float:
    """Return the container duration in seconds."""
    output = _run(
        [
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            str(path_or_url),
        ],
        timeout,
    )
    try:
        return float(output.strip())
    except ValueError as exc:
        raise ProbeError(f"ffprobe returned a non-numeric duration: {output!r}", [], output, None) from exc


def _optional_int(value) -> int | None:
    if value is None:
        return None
    try:
        return int(value)
    except (TypeError, ValueError):
        return None


def packets(path_or_url, stream_selector: str | None = None, timeout: float = 30) -> list[Packet]:
    """Return packets for *stream_selector* (ffprobe syntax, e.g. ``v:0``)."""
    args = ["-show_packets", "-of", "json"]
    if stream_selector is not None:
        args = ["-select_streams", stream_selector, *args]
    output = _run([*args, str(path_or_url)], timeout)
    try:
        payload = json.loads(output)
    except json.JSONDecodeError as exc:
        raise ProbeError(f"ffprobe returned invalid JSON: {exc}", [], output, None) from exc
    result = []
    for raw in payload.get("packets", []):
        flags = raw.get("flags", "")
        result.append(
            Packet(
                pts=_optional_int(raw.get("pts")),
                dts=_optional_int(raw.get("dts")),
                duration=_optional_int(raw.get("duration")),
                size=_optional_int(raw.get("size")),
                keyframe="K" in flags,
                pos=_optional_int(raw.get("pos")),
            )
        )
    return result
