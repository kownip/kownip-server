"""Unit tests for the strict MP4/ISO-BMFF box parser."""

import struct
from pathlib import Path

import pytest

from regression.harness import corpus
from regression.harness.mp4box import (
    ParseError,
    boxes,
    find,
    parse_fragment,
    parse_init,
    parse_sidx,
)

DATA = Path(__file__).with_name("data")
CORPUS = corpus.DIRECTORY or Path("no-corpus-configured")

needs_ffmpeg = pytest.mark.skipif(
    not __import__("shutil").which("ffprobe") or not CORPUS.is_dir(),
    reason="ffprobe and the vod corpus are needed for the computed expectations",
)


def read(name: str) -> bytes:
    return (DATA / name).read_bytes()


def box(fourcc: str, payload: bytes = b"") -> bytes:
    return struct.pack(">I4s", 8 + len(payload), fourcc.encode("latin-1")) + payload


def fullbox(fourcc: str, version: int, flags: int, payload: bytes = b"") -> bytes:
    return box(fourcc, struct.pack(">I", (version << 24) | flags) + payload)


# ---------------------------------------------------------------------------
# boxes() and find()
# ---------------------------------------------------------------------------


def test_boxes_walk_top_level():
    data = box("ftyp", b"isom\x00\x00\x00\x01isom") + box("moov", box("mvhd", b"\0" * 4))
    found = list(boxes(data))
    assert [(b.type, b.offset, b.size, b.header_size) for b in found] == [
        ("ftyp", 0, 20, 8),
        ("moov", 20, 20, 8),
    ]
    moov = find(data, "moov")
    assert moov is not None and moov.offset == 20 and moov.size == 20


def test_boxes_size_zero_runs_to_end():
    data = struct.pack(">I4s", 0, b"mdat") + b"\x01" * 24
    (b,) = list(boxes(data))
    assert b.type == "mdat"
    assert b.size == 32
    assert b.header_size == 8


def test_boxes_size_one_is_64_bit():
    payload = b"\x02" * 8
    total = 16 + len(payload)
    data = struct.pack(">I4sQ", 1, b"mdat", total) + payload
    (b,) = list(boxes(data))
    assert b.type == "mdat"
    assert b.size == total
    assert b.header_size == 16


def test_boxes_nested_find():
    data = box(
        "moov",
        box("trak", box("mdia", box("mdhd", b"\0" * 8)))
        + box("trak", box("mdia", box("hdlr", b"\0" * 8))),
    )
    mdhd = find(data, "moov/trak/mdia/mdhd")
    assert mdhd is not None
    assert mdhd.offset == 24
    assert find(data, "moov/trak/mdia/missing") is None
    assert find(data, "nope") is None


def test_find_returns_first_match():
    data = box("moov", box("trak", box("tkhd", b"\0" * 4)) + box("trak", box("tkhd", b"\1" * 4)))
    tk = find(data, "moov/trak")
    assert tk is not None and tk.offset == 8


def test_boxes_empty_input():
    assert list(boxes(b"")) == []


@pytest.mark.parametrize(
    "data",
    [
        b"\x00\x00\x00",  # partial header
        struct.pack(">I4s", 4, b"free"),  # size below header size
        struct.pack(">I4s", 100, b"mdat") + b"\0" * 8,  # declared size past the end
        struct.pack(">I4s", 1, b"mdat") + b"\0" * 4,  # 64-bit size missing
    ],
)
def test_boxes_rejects_truncated_or_invalid(data):
    with pytest.raises(ParseError):
        list(boxes(data))


# ---------------------------------------------------------------------------
# real init segments
# ---------------------------------------------------------------------------


def test_parse_hls_init():
    init = parse_init(read("fmp4_hls_init_v1_a1.mp4"))
    assert init.ftyp is not None
    assert init.ftyp.major_brand == "isom"
    assert init.ftyp.minor_version == 1
    assert init.ftyp.compatible_brands == ["isom", "avc1"]
    assert len(init.tracks) == 2
    video, audio = init.tracks
    assert (video.track_id, video.handler, video.timescale) == (1, "vide", 90000)
    assert (video.sample_entry, video.width, video.height) == ("avc1", 640, 360)
    assert video.codec == "avc1.42c01e"
    assert (audio.track_id, audio.handler, audio.timescale) == (2, "soun", 90000)
    assert audio.sample_entry == "mp4a"
    assert (audio.channels, audio.sample_rate) == (2, 48000)


def test_parse_dash_video_init():
    init = parse_init(read("fmp4_dash_init_v1_x3.mp4"))
    assert init.ftyp is not None
    assert init.ftyp.major_brand == "iso5"
    assert init.ftyp.compatible_brands == ["iso5", "dash", "msix"]
    (track,) = init.tracks
    assert track.track_id == 1
    assert track.handler == "vide"
    assert track.codec == "avc1.42c01e"


def test_parse_dash_audio_init():
    init = parse_init(read("fmp4_dash_init_a1_x3.mp4"))
    (track,) = init.tracks
    assert track.track_id == 1
    assert track.handler == "soun"
    assert track.sample_entry == "mp4a"
    assert (track.channels, track.sample_rate) == (2, 48000)


@needs_ffmpeg
def test_init_tracks_match_ffprobe():
    from regression.harness.ffprobe import probe

    info = probe(CORPUS / "avc_aac.mp4")
    ff = {int(s["id"], 16): s["codec_type"] for s in info["streams"]}
    init = parse_init(read("fmp4_hls_init_v1_a1.mp4"))
    got = {t.track_id: ("video" if t.handler == "vide" else "audio") for t in init.tracks}
    assert got == ff


def test_parse_init_rejects_non_init():
    with pytest.raises(ParseError):
        parse_init(read("fmp4_hls_seg1_v1_a1.m4s"))


def test_parse_init_requires_moov():
    data = box("ftyp", b"isom\x00\x00\x00\x01isom")
    with pytest.raises(ParseError) as excinfo:
        parse_init(data)
    assert "moov" in str(excinfo.value)


def test_parse_init_requires_trak():
    data = box("ftyp", b"isom\x00\x00\x00\x01isom") + box("moov", box("mvhd", b"\0" * 4))
    with pytest.raises(ParseError) as excinfo:
        parse_init(data)
    assert "trak" in str(excinfo.value)


# ---------------------------------------------------------------------------
# real fragments
# ---------------------------------------------------------------------------


def test_parse_hls_fragment():
    frag = parse_fragment(read("fmp4_hls_seg1_v1_a1.m4s"))
    assert frag.moof_offset == 0
    assert frag.mdat_offset == 4136
    assert frag.mdat_size == 1066316
    assert frag.mdat_offset + frag.mdat_size == Path(DATA / "fmp4_hls_seg1_v1_a1.m4s").stat().st_size
    assert [t.track_id for t in frag.trafs] == [1, 2]
    video, audio = frag.trafs
    assert video.base_media_decode_time == 0
    assert audio.base_media_decode_time == 0
    assert len(video.samples) == 120
    assert len(audio.samples) == 188
    assert video.samples[0].duration == 3000
    assert video.samples[0].size == 16449
    assert audio.samples[0].duration == 1920
    assert audio.samples[0].size == 288
    for traf in frag.trafs:
        assert traf.data_offset is not None
        assert frag.mdat_offset + 8 <= traf.data_offset < frag.mdat_offset + frag.mdat_size


def test_parse_dash_video_fragment():
    frag = parse_fragment(read("fmp4_dash_frag1_v1_x3.m4s"))
    assert frag.moof_offset == 68
    assert frag.mdat_offset == 2072
    assert frag.mdat_size == 1002185
    (traf,) = frag.trafs
    assert traf.track_id == 1
    assert traf.base_media_decode_time == 0
    assert len(traf.samples) == 120
    assert traf.data_offset == frag.mdat_offset + 8
    assert frag.mdat_offset <= traf.data_offset < frag.mdat_offset + frag.mdat_size


def test_parse_dash_audio_fragment():
    frag = parse_fragment(read("fmp4_dash_frag1_a1_x3.m4s"))
    (traf,) = frag.trafs
    assert traf.track_id == 1
    assert len(traf.samples) == 188
    assert traf.data_offset == frag.mdat_offset + 8
    assert frag.mdat_offset == 1656
    assert frag.mdat_size == 64139


def test_parse_sidx_real():
    sidx = parse_sidx(read("fmp4_dash_frag1_v1_x3.m4s"))
    assert sidx is not None
    assert sidx.version == 0
    assert sidx.reference_id == 1
    assert sidx.timescale == 90000
    assert sidx.earliest_presentation_time == 0
    assert sidx.first_offset == 0
    assert len(sidx.references) == 1
    ref = sidx.references[0]
    assert (ref.reference_type, ref.referenced_size, ref.subsegment_duration) == (0, 1004189, 360000)
    assert (ref.starts_with_sap, ref.sap_type, ref.sap_delta_time) == (True, 1, 0)
    assert parse_sidx(read("fmp4_hls_seg1_v1_a1.m4s")) is None


def test_parse_sidx_with_references():
    entries = b""
    entries += struct.pack(">III", 1000, 4000, (1 << 31) | (1 << 28))
    entries += struct.pack(">III", 0x80000000 | 500, 2000, (1 << 31) | (1 << 28))
    payload = struct.pack(">IIIIHH", 1, 90000, 0, 0, 0, 2) + entries
    data = fullbox("styp", 0, 0, b"msix") + fullbox("sidx", 0, 0, payload) + box("mdat", b"\0" * 16)
    sidx = parse_sidx(data)
    assert sidx is not None
    assert len(sidx.references) == 2
    first, second = sidx.references
    assert (first.reference_type, first.referenced_size, first.subsegment_duration) == (0, 1000, 4000)
    assert first.starts_with_sap is True
    assert (second.reference_type, second.referenced_size, second.subsegment_duration) == (1, 500, 2000)


def test_parse_sidx_rejects_truncated():
    data = struct.pack(">I4s", 100, b"sidx") + b"\0" * 8
    with pytest.raises(ParseError):
        parse_sidx(data)


# ---------------------------------------------------------------------------
# bad fragments
# ---------------------------------------------------------------------------


def make_moof(trun_offset: int | None) -> bytes:
    tfhd = fullbox("tfhd", 0, 0x020000, struct.pack(">I", 1))
    if trun_offset is None:
        trun = fullbox("trun", 0, 0x300, struct.pack(">III", 1, 1000, 16))
    else:
        # 0x100 = duration present, 0x200 = size present, 0x1 = data offset present
        trun = fullbox(
            "trun",
            0,
            0x301,
            struct.pack(">IiII", 1, trun_offset, 1000, 16),
        )
    return box("moof", box("mfhd", struct.pack(">I", 1)) + box("traf", tfhd + trun))


def test_parse_fragment_synthetic_valid():
    moof = make_moof(None)
    data = moof + box("mdat", b"\xaa" * 32)
    frag = parse_fragment(data)
    assert frag.moof_offset == 0
    assert frag.mdat_offset == len(moof)
    assert frag.mdat_size == 40
    (traf,) = frag.trafs
    assert traf.track_id == 1
    assert len(traf.samples) == 1
    assert traf.samples[0].duration == 1000
    assert traf.samples[0].size == 16


def test_parse_fragment_rejects_data_offset_outside_mdat():
    moof = make_moof(1_000_000)
    data = moof + box("mdat", b"\xaa" * 32)
    with pytest.raises(ParseError) as excinfo:
        parse_fragment(data)
    assert "mdat" in str(excinfo.value)


def test_parse_fragment_requires_moof():
    with pytest.raises(ParseError) as excinfo:
        parse_fragment(read("fmp4_hls_init_v1_a1.mp4"))
    assert "moof" in str(excinfo.value)


def test_parse_fragment_requires_mdat():
    moof = make_moof(None)
    with pytest.raises(ParseError) as excinfo:
        parse_fragment(moof)
    assert "mdat" in str(excinfo.value)


def test_parse_fragment_requires_traf():
    moof = box("moof", box("mfhd", struct.pack(">I", 1)))
    with pytest.raises(ParseError) as excinfo:
        parse_fragment(moof + box("mdat", b"\0" * 8))
    assert "traf" in str(excinfo.value)
