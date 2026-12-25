"""Unit tests for the strict HLS playlist parser."""

from pathlib import Path

import pytest

from regression.harness import corpus
from regression.harness.m3u8 import (
    MasterPlaylist,
    MediaPlaylist,
    ParseError,
    parse,
    parse_attributes,
)

DATA = Path(__file__).with_name("data")
BASE = "http://vod.test"
PLAYLIST_URL = f"{BASE}/local/hls/content/avc_aac.mp4/index.m3u8"

CORPUS = corpus.DIRECTORY or Path("no-corpus-configured")

needs_ffmpeg = pytest.mark.skipif(
    not __import__("shutil").which("ffprobe") or not CORPUS.is_dir(),
    reason="ffprobe and the vod corpus are needed for the computed expectations",
)


def read(name: str) -> str:
    return (DATA / name).read_text(encoding="utf-8")


# ---------------------------------------------------------------------------
# attribute lists
# ---------------------------------------------------------------------------


def test_parse_attributes_honours_quoted_commas():
    attrs = parse_attributes(
        'BANDWIDTH=1280000,CODECS="avc1.4d401f,mp4a.40.2",RESOLUTION=1280x720'
    )
    assert attrs["BANDWIDTH"] == "1280000"
    assert attrs["CODECS"] == "avc1.4d401f,mp4a.40.2"
    assert attrs["RESOLUTION"] == "1280x720"


def test_parse_attributes_empty_value_allowed():
    assert parse_attributes("NAME=") == {"NAME": ""}


@pytest.mark.parametrize(
    "text, needle",
    [
        ("BANDWIDTH", "attribute"),
        ("BANDWIDTH=1,CODECS", "attribute"),
        ('CODECS="avc1', "quote"),
        ("BANDWIDTH=1,BANDWIDTH=2", "duplicate"),
        ("BANDWIDTH=1,", "attribute"),
    ],
)
def test_parse_attributes_rejects_malformed(text, needle):
    with pytest.raises(ParseError) as excinfo:
        parse_attributes(text)
    assert needle in str(excinfo.value)


# ---------------------------------------------------------------------------
# good hand-written inputs
# ---------------------------------------------------------------------------


def test_media_playlist_full():
    text = """#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:10
#EXT-X-MEDIA-SEQUENCE:7
#EXT-X-PLAYLIST-TYPE:VOD
#EXTINF:9.5,first
seg1.ts
#EXTINF:10,
seg2.ts
#EXT-X-ENDLIST
"""
    pl = parse(text, PLAYLIST_URL)
    assert isinstance(pl, MediaPlaylist)
    assert not isinstance(pl, MasterPlaylist)
    assert pl.target_duration == 10
    assert pl.media_sequence == 7
    assert pl.playlist_type == "VOD"
    assert pl.version == 3
    assert pl.endlist is True
    assert pl.i_frames_only is False
    assert [s.uri for s in pl.segments] == ["seg1.ts", "seg2.ts"]
    assert [s.duration for s in pl.segments] == [9.5, 10.0]
    assert pl.segments[0].title == "first"
    assert pl.segments[1].title == ""
    assert [s.sequence for s in pl.segments] == [7, 8]
    assert pl.total_duration() == pytest.approx(19.5)
    assert pl.validate() == []
    assert pl.resolved_uris() == [
        f"{BASE}/local/hls/content/avc_aac.mp4/seg1.ts",
        f"{BASE}/local/hls/content/avc_aac.mp4/seg2.ts",
    ]


def test_master_playlist_full():
    text = """#EXTM3U
#EXT-X-VERSION:6
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aud",NAME="Main, stereo",LANGUAGE="en",DEFAULT=YES,AUTOSELECT=YES,CHANNELS="2",URI="audio/a.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=1280000,AVERAGE-BANDWIDTH=1000000,CODECS="avc1.4d401f,mp4a.40.2",RESOLUTION=1280x720,FRAME-RATE=29.97,AUDIO="aud",SUBTITLES="subs"
video/main.m3u8
#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=100000,CODECS="avc1.4d401f",RESOLUTION=1280x720,URI="video/iframes.m3u8"
"""
    pl = parse(text, f"{BASE}/local/hls/content/x/master.m3u8")
    assert isinstance(pl, MasterPlaylist)
    assert pl.version == 6
    assert len(pl.variants) == 1
    v = pl.variants[0]
    assert v.uri == "video/main.m3u8"
    assert v.bandwidth == 1280000
    assert v.average_bandwidth == 1000000
    assert v.codecs == ["avc1.4d401f", "mp4a.40.2"]
    assert v.resolution == (1280, 720)
    assert v.frame_rate == pytest.approx(29.97)
    assert v.audio == "aud"
    assert v.subtitles == "subs"
    assert len(pl.iframe_variants) == 1
    assert pl.iframe_variants[0].bandwidth == 100000
    assert pl.iframe_variants[0].uri == "video/iframes.m3u8"
    assert len(pl.renditions) == 1
    r = pl.renditions[0]
    assert (r.type, r.group_id, r.name, r.language) == (
        "AUDIO",
        "aud",
        "Main, stereo",
        "en",
    )
    assert r.default is True and r.autoselect is True
    assert r.channels == "2"
    assert r.uri == "audio/a.m3u8"
    assert pl.resolved_uris() == [
        f"{BASE}/local/hls/content/x/video/main.m3u8",
        f"{BASE}/local/hls/content/x/video/iframes.m3u8",
        f"{BASE}/local/hls/content/x/audio/a.m3u8",
    ]


def test_media_playlist_map_keys_and_byteranges():
    text = """#EXTM3U
#EXT-X-VERSION:6
#EXT-X-TARGETDURATION:4
#EXT-X-MAP:URI="init.mp4",BYTERANGE="720@0"
#EXT-X-KEY:METHOD=AES-128,URI="key.bin",IV=0x0123,KEYFORMAT="identity"
#EXTINF:4,
#EXT-X-BYTERANGE:1000@0
s1.m4s
#EXTINF:4,
#EXT-X-BYTERANGE:500
s1.m4s
#EXT-X-DISCONTINUITY
#EXTINF:2,
s2.m4s
#EXT-X-ENDLIST
"""
    pl = parse(text, f"{BASE}/p/index.m3u8")
    assert isinstance(pl, MediaPlaylist)
    assert pl.map is not None and pl.map.uri == "init.mp4"
    assert pl.map.byterange.length == 720 and pl.map.byterange.offset == 0
    assert len(pl.keys) == 1
    key = pl.keys[0]
    assert (key.method, key.uri, key.iv, key.keyformat) == (
        "AES-128",
        "key.bin",
        "0x0123",
        "identity",
    )
    assert [s.map.uri for s in pl.segments if s.map] == ["init.mp4"] * 3
    assert [s.key is not None for s in pl.segments] == [True, True, True]
    assert pl.segments[0].byterange.length == 1000
    assert pl.segments[0].byterange.offset == 0
    assert pl.segments[1].byterange.length == 500
    assert pl.segments[1].byterange.offset == 1000
    assert [s.discontinuity for s in pl.segments] == [False, False, True]
    assert pl.resolved_uris() == [
        f"{BASE}/p/init.mp4",
        f"{BASE}/p/key.bin",
        f"{BASE}/p/s1.m4s",
        f"{BASE}/p/s1.m4s",
        f"{BASE}/p/s2.m4s",
    ]


def test_validate_reports_duration_longer_than_target_rounded():
    text = """#EXTM3U
#EXT-X-TARGETDURATION:4
#EXTINF:4.6,long
a.ts
#EXTINF:4.4,rounds-down
b.ts
#EXT-X-ENDLIST
"""
    pl = parse(text, PLAYLIST_URL)
    assert isinstance(pl, MediaPlaylist)
    violations = pl.validate()
    assert len(violations) == 1
    assert "TARGETDURATION" in violations[0]


# ---------------------------------------------------------------------------
# bad hand-written inputs
# ---------------------------------------------------------------------------

BAD = [
    pytest.param(
        "#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n",
        "EXTM3U",
        id="missing-header",
    ),
    pytest.param(
        "# a comment\n#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n",
        "EXTM3U",
        id="header-not-first",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-TARGETDURATION:5\n#EXTINF:4,\na.ts\n",
        "duplicate",
        id="duplicate-targetduration",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n",
        "URI",
        id="extinf-without-uri",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n#EXTINF:4,\na.ts\n",
        "URI",
        id="extinf-followed-by-tag",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\na.ts\n",
        "EXTINF",
        id="uri-without-extinf",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:abc,\na.ts\n",
        "duration",
        id="non-numeric-duration",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:-1,\na.ts\n",
        "negative",
        id="negative-duration",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4\na.ts\n",
        "comma",
        id="extinf-without-comma",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4.5\n#EXTINF:4,\na.ts\n",
        "TARGETDURATION",
        id="targetduration-not-integer",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:-4\n#EXTINF:4,\na.ts\n",
        "TARGETDURATION",
        id="targetduration-negative",
    ),
    pytest.param(
        "#EXTM3U\n#EXTINF:4,\na.ts\n#EXT-X-ENDLIST\n",
        "TARGETDURATION",
        id="media-without-targetduration",
    ),
    pytest.param(
        "#EXTM3U\n",
        "HLS playlist",
        id="header-only",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-STREAM-INF:CODECS=\"avc1.42c01e\"\nv.m3u8\n",
        "BANDWIDTH",
        id="stream-inf-without-bandwidth",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=abc\nv.m3u8\n",
        "BANDWIDTH",
        id="stream-inf-bandwidth-not-integer",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=-1\nv.m3u8\n",
        "BANDWIDTH",
        id="stream-inf-bandwidth-negative",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\n",
        "URI",
        id="stream-inf-without-uri",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\na.m3u8\nb.m3u8\n",
        "URI",
        id="stream-inf-two-uris",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000,RESOLUTION=640\nv.m3u8\n",
        "RESOLUTION",
        id="bad-resolution",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nv.m3u8\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n",
        "both master and media",
        id="both-master-and-media",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=1000\n",
        "URI",
        id="iframe-without-uri",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,NAME=\"x\",URI=\"a.m3u8\"\n",
        "GROUP-ID",
        id="media-without-group-id",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-MEDIA:GROUP-ID=\"x\",NAME=\"x\",URI=\"a.m3u8\"\n",
        "TYPE",
        id="media-without-type",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=BOGUS,GROUP-ID=\"x\",NAME=\"x\"\n",
        "TYPE",
        id="media-bad-type",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"x\",NAME=\"x\",DEFAULT=MAYBE\n",
        "DEFAULT",
        id="media-bad-default",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-MAP:BYTERANGE=\"10@0\"\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\na.ts\n",
        "URI",
        id="map-without-uri",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n#EXT-X-BYTERANGE:abc\na.ts\n",
        "BYTERANGE",
        id="bad-byterange",
    ),
    pytest.param(
        "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-VERSION:x\n#EXTINF:4,\na.ts\n",
        "VERSION",
        id="bad-version",
    ),
]


@pytest.mark.parametrize("text, needle", BAD)
def test_rejects_bad_playlists(text, needle):
    with pytest.raises(ParseError) as excinfo:
        parse(text, PLAYLIST_URL)
    assert needle in str(excinfo.value)


def test_parse_error_carries_line_number():
    with pytest.raises(ParseError) as excinfo:
        parse(
            "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:abc,\na.ts\n",
            PLAYLIST_URL,
        )
    assert excinfo.value.line == 3


# ---------------------------------------------------------------------------
# real samples captured from vod
# ---------------------------------------------------------------------------


def test_real_hls_master():
    pl = parse(read("hls_avc_aac_master.m3u8"), f"{BASE}/local/hls/content/avc_aac.mp4/master.m3u8")
    assert isinstance(pl, MasterPlaylist)
    assert len(pl.variants) == 1
    v = pl.variants[0]
    assert v.bandwidth == 2129327
    assert v.resolution == (640, 360)
    assert v.frame_rate == pytest.approx(30.0)
    assert v.codecs == ["avc1.42c01e", "mp4a.40.2"]
    assert v.program_id == 1
    assert len(pl.iframe_variants) == 1
    assert pl.iframe_variants[0].bandwidth == 154187
    assert pl.iframe_variants[0].uri.endswith("/iframes-v1-a1.m3u8")
    uris = pl.resolved_uris()
    assert len(uris) == 2
    assert all(u.startswith(f"{BASE}/local/hls/content/avc_aac.mp4/") for u in uris)
    assert uris[0].endswith("/index-v1-a1.m3u8")


def test_real_hls_media_playlist():
    pl = parse(read("hls_avc_aac_index.m3u8"), f"{BASE}/local/hls/content/avc_aac.mp4/index.m3u8")
    assert isinstance(pl, MediaPlaylist)
    assert pl.target_duration == 4
    assert pl.media_sequence == 1
    assert pl.playlist_type == "VOD"
    assert pl.version == 3
    assert pl.endlist is True
    assert pl.i_frames_only is False
    assert len(pl.segments) == 4
    assert [s.sequence for s in pl.segments] == [1, 2, 3, 4]
    assert [s.uri.rsplit("/", 1)[-1] for s in pl.segments] == [
        "seg-1-v1-a1.ts",
        "seg-2-v1-a1.ts",
        "seg-3-v1-a1.ts",
        "seg-4-v1-a1.ts",
    ]
    assert pl.total_duration() == pytest.approx(12.021)
    assert pl.validate() == []
    uris = pl.resolved_uris()
    assert len(uris) == 4
    assert all(u.startswith(f"{BASE}/local/hls/content/avc_aac.mp4/") for u in uris)


def test_real_iframe_playlist():
    pl = parse(read("hls_avc_aac_iframes.m3u8"), f"{BASE}/local/hls/content/avc_aac.mp4/iframes.m3u8")
    assert isinstance(pl, MediaPlaylist)
    assert pl.i_frames_only is True
    assert len(pl.segments) == 12
    assert all(s.byterange is not None for s in pl.segments)
    assert pl.segments[0].byterange.length == 16920
    assert pl.segments[0].byterange.offset == 376
    assert {s.uri.rsplit("/", 1)[-1] for s in pl.segments} == {
        "seg-1-v1-a1.ts",
        "seg-2-v1-a1.ts",
        "seg-3-v1-a1.ts",
    }
    assert len(pl.resolved_uris()) == 12
    assert pl.validate() == []


def test_real_fmp4_media_playlist_has_map():
    pl = parse(read("hlsfmp4_avc_aac_index.m3u8"), f"{BASE}/local/hlsfmp4/content/avc_aac.mp4/index.m3u8")
    assert isinstance(pl, MediaPlaylist)
    assert pl.version == 6
    assert pl.map is not None
    assert pl.map.uri.endswith("/init-v1-a1.mp4")
    assert all(s.map is not None and s.map.uri == pl.map.uri for s in pl.segments)
    assert [s.uri.rsplit("/", 1)[-1] for s in pl.segments] == [
        "seg-1-v1-a1.m4s",
        "seg-2-v1-a1.m4s",
        "seg-3-v1-a1.m4s",
        "seg-4-v1-a1.m4s",
    ]
    assert pl.total_duration() == pytest.approx(12.021)
    uris = pl.resolved_uris()
    assert uris[0] == pl.map.uri
    assert uris[0].endswith("/init-v1-a1.mp4")
    assert len(uris) == 5


def test_real_multi_audio_master():
    pl = parse(read("hls_2audio_master.m3u8"), f"{BASE}/local/hls/content/avc_aac_2audio.mp4/master.m3u8")
    assert isinstance(pl, MasterPlaylist)
    assert len(pl.renditions) == 2
    assert [r.language for r in pl.renditions] == ["en", "de"]
    assert [r.default for r in pl.renditions] == [True, False]
    assert [r.autoselect for r in pl.renditions] == [True, False]
    assert all(r.type == "AUDIO" for r in pl.renditions)
    assert all(r.group_id == "audio0" for r in pl.renditions)
    assert pl.variants[0].audio == "audio0"
    assert len(pl.variants) == 1
    assert len(pl.iframe_variants) == 1
    assert len(pl.resolved_uris()) == 4


def test_real_multi_audio_media_playlist():
    pl = parse(read("hls_2audio_index_a2.m3u8"), f"{BASE}/local/hls/content/avc_aac_2audio.mp4/index-a2.m3u8")
    assert isinstance(pl, MediaPlaylist)
    assert len(pl.segments) == 4
    assert all("-a2.ts" in s.uri for s in pl.segments)


def test_real_multi_audio_iframe_playlist():
    pl = parse(
        read("hls_2audio_iframes.m3u8"),
        f"{BASE}/local/hls/content/avc_aac_2audio.mp4/iframes-v1.m3u8",
    )
    assert isinstance(pl, MediaPlaylist)
    assert pl.i_frames_only is True
    assert len(pl.segments) == 12
    assert all(s.byterange is not None for s in pl.segments)
    assert {s.uri for s in pl.segments} == {"seg-1-v1.ts", "seg-2-v1.ts", "seg-3-v1.ts"}


def test_hlsfmp4_master_has_no_iframe_variant():
    pl = parse(read("hlsfmp4_avc_aac_master.m3u8"), f"{BASE}/local/hlsfmp4/content/avc_aac.mp4/master.m3u8")
    assert isinstance(pl, MasterPlaylist)
    assert len(pl.variants) == 1
    assert pl.iframe_variants == []


@needs_ffmpeg
def test_real_media_duration_matches_ffprobe():
    from regression.harness.ffprobe import duration

    pl = parse(read("hls_avc_aac_index.m3u8"), f"{BASE}/local/hls/content/avc_aac.mp4/index.m3u8")
    source = duration(CORPUS / "avc_aac.mp4")
    assert abs(pl.total_duration() - source) < pl.target_duration
