"""Unit tests for the ffprobe wrapper."""

from pathlib import Path

import pytest

from regression.harness import corpus
from regression.harness.ffprobe import (
    Packet,
    ProbeError,
    duration,
    have_ffprobe,
    packets,
    probe,
)

CORPUS = corpus.DIRECTORY or Path("no-corpus-configured")
SAMPLE = CORPUS / "avc_aac.mp4"

pytestmark = [
    pytest.mark.needs_ffmpeg,
    pytest.mark.skipif(not have_ffprobe(), reason="ffprobe is not installed"),
    pytest.mark.skipif(not SAMPLE.is_file(), reason=f"missing corpus file {SAMPLE}"),
]


def test_have_ffprobe():
    assert have_ffprobe() is True


def test_probe_format_and_streams():
    info = probe(SAMPLE)
    assert info["format"]["format_name"]
    assert float(info["format"]["duration"]) > 0
    assert len(info["streams"]) == 2
    codecs = {s["codec_type"]: s["codec_name"] for s in info["streams"]}
    assert codecs == {"video": "h264", "audio": "aac"}


def test_duration_matches_probe():
    info = probe(SAMPLE)
    assert duration(SAMPLE) == pytest.approx(float(info["format"]["duration"]), abs=1e-3)
    assert duration(SAMPLE) == pytest.approx(12.0, abs=0.5)


def test_packets_video():
    pkts = packets(SAMPLE, "v:0")
    assert len(pkts) > 100
    assert all(isinstance(p, Packet) for p in pkts)
    assert all(p.size and p.size > 0 for p in pkts)
    assert any(p.keyframe for p in pkts)
    dts = [p.dts for p in pkts if p.dts is not None]
    assert len(dts) == len(pkts)
    assert dts == sorted(dts)
    assert all(p.pts is not None for p in pkts)


def test_packets_audio():
    pkts = packets(SAMPLE, "a:0")
    assert len(pkts) > 100
    assert any(p.keyframe for p in pkts)
    assert all(p.size and p.size > 0 for p in pkts)


def test_packets_all_streams():
    all_pkts = packets(SAMPLE)
    video = packets(SAMPLE, "v:0")
    audio = packets(SAMPLE, "a:0")
    assert len(all_pkts) == len(video) + len(audio)


def test_probe_missing_file_raises_probe_error(tmp_path):
    missing = tmp_path / "missing.mp4"
    with pytest.raises(ProbeError) as excinfo:
        probe(missing)
    assert "No such file" in excinfo.value.stderr
    assert str(missing) in str(excinfo.value)


def test_probe_non_media_raises_probe_error(tmp_path):
    junk = tmp_path / "junk.mp4"
    junk.write_text("this is not media\n", encoding="utf-8")
    with pytest.raises(ProbeError) as excinfo:
        probe(junk)
    assert excinfo.value.stderr
    assert excinfo.value.returncode != 0
    assert excinfo.value.stderr.strip() in str(excinfo.value)


def test_duration_missing_file_raises(tmp_path):
    with pytest.raises(ProbeError):
        duration(tmp_path / "missing.mp4")


def test_packets_missing_file_raises(tmp_path):
    with pytest.raises(ProbeError):
        packets(tmp_path / "missing.mp4", "v:0")
