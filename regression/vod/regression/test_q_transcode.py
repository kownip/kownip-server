"""Group Q -- on-the-fly transcoding (vod B6), black box.

``-ffmpeg`` turns on HLS-TS transcoding. A transcode URL carries a ``-q`` token
after the track tokens: ``master-v1-a1-qh480r1000.m3u8`` is "H.264, at most 480
lines, at most 1000 kbit/s". Behaviour pinned here (design: vod
``docs/plans/b6-transcoding.md`` sections 5, 6, 8, 9, 10):

* off by default: without ``-ffmpeg`` every valid ``-q`` URL is 404;
* a malformed or non-canonical token is 400; a valid token on dash, on a
  non-transcodable kind or with transcoding off is 404;
* ``h`` (H.264) is served as MPEG-TS on /hls/ and as fMP4 on /hlsfmp4/; ``x``
  (HEVC) is fMP4 only, so on /hls/ it is 404;
* the master advertises the output geometry and codecs, and the segments
  match it (H.264 High level 4.1, yuv420p, AAC-LC stereo, first video PTS 10 s);
* seeking starts a run at the requested segment (cold seek), concurrent
  viewers share one run, over ``-transcode-max`` is 503, a failed encode is a
  memoised 502, auth is enforced before any run starts;
* idle runs are reaped, a run far ahead of its viewer pauses and resumes.

Not black-box coverable (kept in the vod repo): the capabilities v5 flag,
OnTranscode events, level 5.1, a short idle reap and the 120 s pause case.
The only capability signal here is the stderr line ``transcode enabled``.

Servers: ``transcode_server`` is shared by the session; tests that need their
own flags (``-transcode-max``, ``-auth-token``, a failing ffmpeg wrapper)
use ``spawn_transcode`` and run one at a time. The wrapper
(``harness.transcode.Wrapper``) logs each encode's argv, which is how a test
counts runs. No byte baselines (group D): x264 output varies by build.
"""

from __future__ import annotations

import concurrent.futures
import hashlib
import re
import signal
import subprocess
import time
from pathlib import Path
from urllib.parse import urljoin, urlsplit

import pytest

from regression.harness import contract, ffprobe, m3u8, media, transcode
from regression.harness.client import Client
from regression.harness.crawl import crawl
from regression.harness.grammar import Grammar

pytestmark = [pytest.mark.regression, pytest.mark.needs_spawn, pytest.mark.needs_ffmpeg]

p0 = pytest.mark.p0
p1 = pytest.mark.p1
slow = [pytest.mark.slow, pytest.mark.timeout(300)]

TOKEN = "qh480r1000"
TRACKS = "v1-a1"
LONG = "long_720p.mp4"

#: Fixtures the transcode must play: video codec x audio codec x container.
FIXTURES = ("avc_aac.mp4", "hevc_aac.mp4", "avc_ac3.mp4", "vp9_opus.mkv")

# observed: the master of avc_aac.mp4 (640x360, 30 fps) at qh480r1000.
EXPECT_BANDWIDTH = 1_276_000
EXPECT_CODECS = ["avc1.640029", "mp4a.40.2"]


# ---------------------------------------------------------------------------
# helpers
# ---------------------------------------------------------------------------


def art(kind: str, token: str = TOKEN, tracks: str = TRACKS, n: int = 1) -> str:
    """Artifact name: ``master``/``index``/``seg`` with the track and -q tokens."""
    suffix = f"-{tracks}" if tracks else ""
    suffix += f"-{token}" if token else ""
    if kind == "seg":
        return f"seg-{n}{suffix}.ts"
    return f"{kind}{suffix}.m3u8"


def turl(grammar: Grammar, fixture: str, kind: str, **kw) -> str:
    return grammar.url("hls", fixture, art(kind, **kw))


def gram(server, grammar: Grammar) -> Grammar:
    return Grammar(grammar.kind, server.base_url)


@pytest.fixture(scope="module")
def tgrammar(transcode_server, grammar) -> Grammar:
    return gram(transcode_server, grammar)


@pytest.fixture(scope="module")
def tclient(transcode_server):
    with Client(transcode_server.base_url, timeout=120.0) as http:
        yield http


def source_info(corpus, fixture: str) -> dict:
    """Duration, height and video frame count of the source, from ffprobe."""
    path = corpus[fixture] if isinstance(corpus, dict) else corpus / fixture
    info = media.analyse(path)
    video = info.first("video")
    streams = ffprobe.probe(path)["streams"]
    vstream = next(s for s in streams if s["codec_type"] == "video")
    return {
        "duration": info.duration,
        "frames": video.packets.count,
        "width": int(vstream["width"]),
        "height": int(vstream["height"]),
    }


def fetch_ts(client: Client, url: str, tmp_path: Path, name: str):
    """GET one segment, assert 200, write it to a file and return (response, path)."""
    response = client.get(url)
    assert response.status == 200, f"{response.status} {response.curl()} {response.body[:200]!r}"
    path = tmp_path / name
    path.write_bytes(response.body)
    return response, path


def master_variant(client: Client, url: str) -> m3u8.Variant:
    response = client.get(url)
    assert response.status == 200, f"{response.status} {response.curl()}"
    master = m3u8.parse(response.body.decode(), url)
    assert isinstance(master, m3u8.MasterPlaylist)
    assert len(master.variants) == 1, f"expected one variant: {response.body.decode()}\n{response.curl()}"
    return master.variants[0]


def transcoded_segments(client: Client, url_master: str):
    """Crawl a transcode master; return (crawl, rendition 0)."""
    crawled = crawl(client, url_master)
    assert not crawled.failures(), "\n".join(crawled.failures())
    assert len(crawled.renditions) == 1, [r.name for r in crawled.renditions]
    return crawled, crawled.renditions[0]


# ---------------------------------------------------------------------------
# Q1 -- off by default
# ---------------------------------------------------------------------------


@p0
def test_q1_off_without_ffmpeg(client, grammar) -> None:
    """With no ``-ffmpeg`` a well-formed ``-q`` URL is 404 for every artifact.

    Mutation: serve transcodes with transcoding off (or answer 400/500) -- the
    404 assertion fires. Also no ``transcode enabled`` line on stderr is
    asserted in the session server's log.
    """
    for kind in ("master", "index"):
        response = client.get(turl(grammar, "avc_aac.mp4", kind))
        assert response.status == 404, f"{kind}: {response.status} {response.curl()}"
    response = client.get(turl(grammar, "avc_aac.mp4", "seg"))
    assert response.status == 404, f"seg-1: {response.status} {response.curl()}"
    for proto, name in (
        ("hlsfmp4", f"master-{TRACKS}-{TOKEN}.m3u8"),
        ("dash", f"manifest-{TRACKS}-{TOKEN}.mpd"),
    ):
        response = client.get(grammar.url(proto, "avc_aac.mp4", name))
        assert response.status == 404, f"{proto}: {response.status} {response.curl()}"


@p0
def test_q1_session_server_logs_no_capability_line(vod_server) -> None:
    """The remux-only session server never prints ``transcode enabled``."""
    assert "transcode enabled" not in vod_server.stderr_text()


@p0
def test_q1_capability_line_only_with_ffmpeg(transcode_server) -> None:
    """``-ffmpeg`` prints ``transcode enabled`` on stderr (the capability proxy)."""
    assert "transcode enabled" in transcode_server.stderr_text(), transcode_server.stderr_text()[:800]


@p0
def test_q1_dash_is_404_even_with_ffmpeg(tclient, tgrammar) -> None:
    """A valid token on dash is 404 (not 400, not served) with transcoding on."""
    response = tclient.get(tgrammar.url("dash", "avc_aac.mp4", f"manifest-{TRACKS}-{TOKEN}.mpd"))
    assert response.status == 404, f"{response.status} {response.curl()}"


@p0
def test_q1_hlsfmp4_serves_the_transcode_as_fmp4(tclient, tgrammar, tmp_path) -> None:
    """The same token on hlsfmp4 is served: an init and .m4s segments that decode.

    Mutation: refuse ``-q`` on hlsfmp4 (404), or answer it with MPEG-TS
    segments -- the segment names or the decode fail.
    """
    url = tgrammar.url("hlsfmp4", "avc_aac.mp4", f"master-{TRACKS}-{TOKEN}.m3u8")
    crawled, rendition = transcoded_segments(tclient, url)
    playlist = rendition.model
    assert playlist.map is not None and playlist.map.uri == f"init-{TRACKS}-{TOKEN}.mp4", playlist.map
    assert [seg.uri for seg in playlist.segments] == [f"seg-{n}-{TRACKS}-{TOKEN}.m4s" for n in (1, 2, 3)]
    joined = media.segment_file(
        tmp_path / "joined.mp4", rendition.init.body, [seg.body for seg in rendition.segments], with_init=True
    )
    media.ffmpeg_decode(joined, copy=False)
    info = media.analyse(joined)
    assert [stream.codec_name for stream in info.streams] == ["h264", "aac"], info


# ---------------------------------------------------------------------------
# Q2 -- malformed tokens
# ---------------------------------------------------------------------------

MALFORMED = (
    "qh0480r1000",  # leading zero in the height
    "qh480r01000",  # leading zero in the bitrate
    "qh480r1000b0",  # b0 is not canonical
    "qH480r1000",  # codec letter case
    "qz480r1000",  # unknown codec letter
    "qh480",  # no bitrate part
    "qh480r1000b",  # b without a number
    "qh480r1000b01",  # leading zero in the burn track
    "qh99999r1000",  # height above 4320
    "qh481r1000",  # odd height
    "qh100r1000",  # below 144
    "qh480r50",  # bitrate below 100 kbit/s
)


@p0
@pytest.mark.parametrize("token", MALFORMED)
@pytest.mark.parametrize("kind", ("master", "index", "seg"))
@pytest.mark.parametrize("which", ("remux", "transcode"))
def test_q2_malformed_token_is_400(request, grammar, which: str, kind: str, token: str) -> None:
    """A malformed or non-canonical ``-q`` token is a 400 with or without ``-ffmpeg``.

    One spec has exactly one URL, so every other spelling is refused at
    tokenize time. Mutation: accept ``qh0480r1000`` (parse leniently) -- 200
    or 404 instead of 400.
    """
    server = request.getfixturevalue("vod_server" if which == "remux" else "transcode_server")
    g = gram(server, grammar)
    with Client(server.base_url, timeout=60.0) as http:
        response = http.get(turl(g, "avc_aac.mp4", kind, token=token))
    assert response.status == 400, f"{which} {kind} {token}: {response.status} {response.curl()}"


@p0
@pytest.mark.parametrize("kind", ("master", "index", "seg"))
@pytest.mark.parametrize("which", ("remux", "transcode"))
def test_q2_hevc_token_on_hls_ts_is_404(request, grammar, which: str, kind: str) -> None:
    """An HEVC (``x``) token is well formed, but /hls/ (MPEG-TS) does not offer it.

    Mutation: treat the letter as unknown (400), or put the codec in MPEG-TS (200).
    """
    server = request.getfixturevalue("vod_server" if which == "remux" else "transcode_server")
    g = gram(server, grammar)
    with Client(server.base_url, timeout=60.0) as http:
        response = http.get(turl(g, "avc_aac.mp4", kind, token="qx480r1000"))
    assert response.status == 404, f"{which} {kind}: {response.status} {response.curl()}"


# ---------------------------------------------------------------------------
# Q3 -- master contract
# ---------------------------------------------------------------------------


def check_master_contract(tclient, tgrammar) -> None:
    url = turl(tgrammar, "avc_aac.mp4", "master")
    response = tclient.get(url)
    assert response.status == 200, response.curl()
    text = response.body.decode()
    master = m3u8.parse(text, url)
    assert isinstance(master, m3u8.MasterPlaylist)
    assert len(master.variants) == 1 and not master.renditions, text
    variant = master.variants[0]
    assert variant.bandwidth == EXPECT_BANDWIDTH, text
    assert variant.resolution == (640, 360), text
    assert variant.frame_rate == pytest.approx(30.0), text
    assert "FRAME-RATE=30.000" in text, text
    assert variant.codecs == EXPECT_CODECS, text
    assert f'CODECS="{",".join(EXPECT_CODECS)}"' in text, text
    uris = master.resolved_uris()
    assert uris == [urljoin(url, f"index-{TRACKS}-{TOKEN}.m3u8")], (uris, text)


@p0
def test_q3_master_contract(tclient, tgrammar) -> None:
    """One variant with the exact advertised bandwidth, size, frame rate and codecs.

    avc_aac.mp4 is 640x360 at 30 fps; ``qh480`` never upscales, so the output
    is 640x360 and the bandwidth is the 1000 kbit/s cap plus 160 kbit/s audio
    plus the 116 kbit/s mux allowance (1,276,000).

    Mutation: advertise the cap height (854x480) or drop the audio codec.
    """
    check_master_contract(tclient, tgrammar)


@p0
def test_q3_child_uris_keep_r0(tclient, tgrammar) -> None:
    """``r0`` (default bitrate) stays ``r0`` in every child URI; nothing is rewritten."""
    token = "qh480r0"
    master_url = turl(tgrammar, "avc_aac.mp4", "master", token=token)
    response = tclient.get(master_url)
    assert response.status == 200, response.curl()
    master = m3u8.parse(response.body.decode(), master_url)
    assert master.variants and all(token in u and "r0" in u for u in master.resolved_uris()), response.body
    index_url = master.resolved_uris()[0]
    index = tclient.get(index_url)
    assert index.status == 200, index.curl()
    playlist = m3u8.parse(index.body.decode(), index_url)
    assert playlist.segments
    assert all(f"-{token}." in s.uri for s in playlist.segments), index.body.decode()


@p0
def test_q3_index_playlist_shape(tclient, tgrammar) -> None:
    """The media playlist is a VOD list of .ts segments carrying the token."""
    url = turl(tgrammar, "avc_aac.mp4", "index")
    response = tclient.get(url)
    assert response.status == 200, response.curl()
    playlist = m3u8.parse(response.body.decode(), url)
    assert isinstance(playlist, m3u8.MediaPlaylist)
    assert playlist.endlist and not playlist.validate(), playlist.validate()
    assert [s.uri for s in playlist.segments] == [
        art("seg", n=i) for i in (1, 2, 3)
    ], response.body.decode()


# ---------------------------------------------------------------------------
# Q4 -- advertised geometry and codecs match the segments
# ---------------------------------------------------------------------------


def _h264_codec_string(profile: str, level: int) -> str:
    profile_idc = {"Baseline": 0x42, "Main": 0x4D, "High": 0x64}[profile]
    return f"avc1.{profile_idc:02x}00{level:02x}"


def _expected_size(src_w: int, src_h: int, max_h: int) -> tuple[int, int]:
    """The plan's rule: never upscale, width = 2*round(srcW*H/srcH/2)."""
    height = min(max_h, src_h) if max_h else src_h
    width = 2 * round(src_w * height / src_h / 2)
    return width, height


def _check_variant_against_segment(client, grammar, corpus, fixture, token, max_h, tmp_path) -> None:
    variant = master_variant(client, turl(grammar, fixture, "master", token=token))
    _, seg = fetch_ts(client, turl(grammar, fixture, "seg", token=token), tmp_path, "seg1.ts")
    info = transcode.profile_level(seg)
    audio = transcode.audio_info(seg)
    src = source_info(corpus, fixture)
    want_size = _expected_size(src["width"], src["height"], max_h)
    assert variant.resolution == want_size, f"{fixture}@{token}: master {variant.resolution}, rule {want_size}"
    assert (info["width"], info["height"]) == variant.resolution, f"{fixture}@{token}: segment {info} vs master {variant.resolution}"
    assert info["codec_name"] == "h264" and info["profile"] == "High", info
    assert info["level"] == 41 and info["pix_fmt"] == "yuv420p", info
    assert audio["codec_name"] == "aac" and audio["profile"] == "LC", audio
    assert audio["channels"] == 2, audio
    want_codecs = [_h264_codec_string(info["profile"], info["level"]), "mp4a.40.2"]
    assert variant.codecs == want_codecs, f"{fixture}@{token}: master {variant.codecs}, segment says {want_codecs}"


@p0
@pytest.mark.parametrize("fixture", FIXTURES)
def test_q4_master_matches_segment_1(tclient, tgrammar, corpus, tmp_path, fixture: str) -> None:
    """RESOLUTION and CODECS equal what ffprobe finds in segment 1 (qh480).

    Mutation: advertise a codec string that differs from the encoded level, or a
    rounded width that differs from ffmpeg's ``scale=-2``.
    """
    _check_variant_against_segment(tclient, tgrammar, corpus, fixture, TOKEN, 480, tmp_path)


@p0
def test_q4_downscale_to_240(tclient, tgrammar, corpus, tmp_path) -> None:
    """``qh240`` on 640x360 gives 426x240 (the width is rounded to even)."""
    _check_variant_against_segment(tclient, tgrammar, corpus, "avc_aac.mp4", "qh240r1000", 240, tmp_path)
    assert master_variant(tclient, turl(tgrammar, "avc_aac.mp4", "master", token="qh240r1000")).resolution == (426, 240)


@p0
def test_q4_pgs_fixture_downscales_1080p_to_480(tclient, tgrammar, corpus, tmp_path) -> None:
    """``avc_aac_pgs.mkv`` is 1920x1080; ``qh480r0`` gives 854x480 with no burn-in."""
    _check_variant_against_segment(tclient, tgrammar, corpus, "avc_aac_pgs.mkv", "qh480r0", 480, tmp_path)
    assert master_variant(tclient, turl(tgrammar, "avc_aac_pgs.mkv", "master", token="qh480r0")).resolution == (854, 480)


# ---------------------------------------------------------------------------
# Q5 -- media validity
# ---------------------------------------------------------------------------


def check_valid_media(tclient, tgrammar, corpus, tmp_path, fixture: str) -> None:
    crawled, rendition = transcoded_segments(tclient, turl(tgrammar, fixture, "master"))
    playlist = rendition.model
    durations = [s.duration for s in playlist.segments]
    assert all(d == pytest.approx(4.0, abs=1e-6) for d in durations[:-1]), durations
    assert 0 < durations[-1] <= 4.0 + 1e-6, durations
    for resource in rendition.segments:
        assert resource.content_type and resource.content_type.lower() == "video/mp2t", resource.content_type
        media.check_ts_framing(resource.body, label=resource.url)

    joined = media.concat([r.body for r in rendition.segments], tmp_path / "joined.ts")
    media.ffmpeg_decode(joined, copy=False)

    src = source_info(corpus, fixture)
    out = media.analyse(joined)
    assert out.duration == pytest.approx(src["duration"], abs=0.1), (out.duration, src["duration"])
    assert out.first("video").packets.count == src["frames"], (out.first("video").packets.count, src["frames"])
    assert sum(durations) == pytest.approx(src["duration"], abs=0.1), (sum(durations), src["duration"])

    first = transcode.first_pts(joined, "v:0")
    assert first == pytest.approx(transcode.BASE_OFFSET, abs=0.001), first
    assert transcode.keyframe_flags(joined)[0], "the first frame is not a keyframe"
    first_seg = rendition.segments[0].body
    seg1 = tmp_path / "seg1.ts"
    seg1.write_bytes(first_seg)
    assert transcode.keyframe_flags(seg1)[0]


@p0
@pytest.mark.parametrize("fixture", FIXTURES)
def test_q5_transcoded_stream_is_valid_media(tclient, tgrammar, corpus, tmp_path, fixture: str) -> None:
    """Crawl, join, decode clean; same duration and frame count as the source.

    The grid is exact: every EXTINF is 4.000 except the last, the first video
    PTS is 10.000 s and the first frame is a keyframe.

    Mutation: encode with a different frame rate (frame count), a late
    first keyframe, or a wrong ``-output_ts_offset``.
    """
    check_valid_media(tclient, tgrammar, corpus, tmp_path, fixture)


# ---------------------------------------------------------------------------
# Q6 -- remux unchanged
# ---------------------------------------------------------------------------


@p0
@pytest.mark.parametrize("fixture", ("avc_aac.mp4", "hevc_aac.mp4"))
def test_q6_remux_is_byte_identical_with_ffmpeg_on(vod_server, transcode_server, grammar, fixture: str) -> None:
    """Turning transcoding on changes no remux byte (master and segment 1).

    Mutation: let the transcode path rewrite the plain ``v1-a1`` playlist
    (extra tag, token, different segment) -- the bytes diverge.
    """
    plain = gram(vod_server, grammar)
    on = gram(transcode_server, grammar)
    for name in ("master-v1-a1.m3u8", "seg-1-v1-a1.ts", "index-v1-a1.m3u8"):
        with Client(vod_server.base_url, timeout=60.0) as a, Client(transcode_server.base_url, timeout=60.0) as b:
            ra = a.get(plain.url("hls", fixture, name))
            rb = b.get(on.url("hls", fixture, name))
        assert ra.status == rb.status == 200, f"{name}: {ra.status} vs {rb.status}"
        assert hashlib.sha256(ra.body).hexdigest() == hashlib.sha256(rb.body).hexdigest(), (
            f"{fixture}/{name}: remux bytes differ with -ffmpeg on: {ra.curl()} vs {rb.curl()}"
        )
        assert ra.header("content-type") == rb.header("content-type"), name


# ---------------------------------------------------------------------------
# servers that need their own flags / a recording ffmpeg
# ---------------------------------------------------------------------------


def start(spawn_transcode, tmp_path, ffmpeg_path, grammar, *flags, root=None, fail=False, **kw):
    """Start a vod whose ffmpeg is the logging wrapper; return (server, wrapper, grammar, client)."""
    wrapper = transcode.Wrapper(tmp_path / "wrap", ffmpeg_path, fail=fail)
    server = spawn_transcode(tmp_path, "-ffmpeg", str(wrapper.path), *flags, root=root, **kw)
    return server, wrapper, gram(server, grammar), Client(server.base_url, timeout=120.0)


def wait_for(predicate, timeout: float, interval: float = 0.25):
    """Poll until ``predicate()`` is truthy; return its value or the last falsy one."""
    deadline = time.monotonic() + timeout
    value = predicate()
    while not value and time.monotonic() < deadline:
        time.sleep(interval)
        value = predicate()
    return value


# ---------------------------------------------------------------------------
# Q7 -- cold seek
# ---------------------------------------------------------------------------


@p1
def test_q7_cold_seek_starts_a_run_at_the_segment(spawn_transcode, ffmpeg_path, grammar, corpus, tmp_path) -> None:
    """Requesting segment 3 first starts a run at 8 s and the segment is a clean cut.

    First video PTS is 10 + 2*4 = 18.000 s (+-1 ms), the segment starts on a
    keyframe, and its first frame matches ``ffmpeg -ss 8`` of the source
    (PSNR >= 35 dB). The run's argv carries ``-ss 8.000`` and
    ``-start_number 2``.

    Mutation: ignore the start segment (encode from 0 and cut) or forget the
    ``-output_ts_offset`` -- PTS and PSNR assertions fire.
    """
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar)
    with http:
        _, seg = fetch_ts(http, turl(g, "avc_aac.mp4", "seg", n=3), tmp_path, "seg3.ts")
    assert transcode.first_pts(seg, "v:0") == pytest.approx(18.0, abs=0.001)
    assert transcode.keyframe_flags(seg)[0], "segment 3 does not start on a keyframe"
    got = transcode.extract_frame(seg, tmp_path / "got.png", after=0.0)
    want = transcode.extract_frame(corpus["avc_aac.mp4"], tmp_path / "want.png", seek=8.0)
    score = transcode.psnr(got, want)
    assert score >= 35.0, f"first frame of a cold seg-3 differs from the source at 8 s: PSNR {score:.1f} dB"
    runs = encodes(wrapper)
    assert len(runs) == 1, [r.argv for r in runs]
    assert runs[0].value("-ss") == "8.000" and runs[0].value("-start_number") == "2", runs[0].argv


# ---------------------------------------------------------------------------
# Q8 -- WebVTT renditions
# ---------------------------------------------------------------------------


@p1
def test_q8_webvtt_rendition_is_shifted_by_the_ts_offset(tclient, tgrammar, grammar, vod_server) -> None:
    """The subtitle rendition of a transcode carries ``MPEGTS:900000`` and the remux cues.

    The video starts at 10 s, so the WebVTT needs ``X-TIMESTAMP-MAP=MPEGTS:900000``
    (10 s * 90 kHz); the cues themselves are the remux's cues.

    Mutation: omit the map (subtitles 10 s early) or shift the cue times too.
    """
    fixture = "avc_aac_subs.mkv"
    master_url = tgrammar.url("hls", fixture, f"master-v1-a1-t1-{TOKEN}.m3u8")
    response = tclient.get(master_url)
    assert response.status == 200, response.curl()
    master = m3u8.parse(response.body.decode(), master_url)
    subs = [r for r in master.renditions if r.type == "SUBTITLES"]
    assert len(subs) == 1 and subs[0].uri, response.body.decode()
    index_url = urljoin(master_url, subs[0].uri)
    index = tclient.get(index_url)
    assert index.status == 200, index.curl()
    playlist = m3u8.parse(index.body.decode(), index_url)
    assert playlist.segments and all(s.uri.endswith(".vtt") and TOKEN in s.uri for s in playlist.segments), index.body.decode()

    plain = gram(vod_server, grammar)
    with Client(vod_server.base_url, timeout=60.0) as remux:
        remux_master_url = plain.url("hls", fixture, "master-v1-a1-t1.m3u8")
        remux_master = m3u8.parse(remux.get(remux_master_url).body.decode(), remux_master_url)
        remux_index_url = urljoin(remux_master_url, [r for r in remux_master.renditions if r.type == "SUBTITLES"][0].uri)
        remux_index = m3u8.parse(remux.get(remux_index_url).body.decode(), remux_index_url)
        for number, segment in enumerate(playlist.segments):
            got = tclient.get(urljoin(index_url, segment.uri))
            want = remux.get(urljoin(remux_index_url, remux_index.segments[number].uri))
            assert got.status == want.status == 200, (got.curl(), want.curl())
            assert got.header("content-type", "").startswith("text/vtt"), got.header("content-type")
            text = got.body.decode()
            assert media.vtt_timestamp_map(text) == "MPEGTS:900000,LOCAL:00:00:00.000", text
            assert media.vtt_cues(text) == media.vtt_cues(want.body.decode()), (text, want.body.decode())


# ---------------------------------------------------------------------------
# Q9 -- PGS burn-in
# ---------------------------------------------------------------------------

#: The PGS caption on the 1920x1080 canvas (pgsgen): box (760, 900) 400x80, shown 2.5-5.0 s.
PGS_BOX_1080 = (760, 900, 400, 80)


def _scaled_box(width: int, height: int) -> tuple[int, int, int, int]:
    x, y, w, h = PGS_BOX_1080
    k = height / 1080
    return round(x * k), round(y * k), round(w * k), round(h * k)


@p1
def test_q9_pgs_is_burned_into_the_video(tclient, tgrammar, corpus, tmp_path) -> None:
    """With ``b1`` the PGS caption is part of the picture at 3.5 s.

    The frame is compared with an ffmpeg overlay reference scaled the same way:
    PSNR >= 30 dB over the frame and >= 25 dB inside the caption box (so a
    missing caption fails although most of the frame matches). Without ``b1``
    the box differs from the reference by far more than that, which shows the
    measurement can see the caption.

    Mutation: ignore ``b1`` (no overlay) -- the box PSNR collapses.
    """
    src = corpus["avc_aac_pgs.mkv"]
    box = _scaled_box(854, 480)
    reference = transcode.extract_frame(
        src,
        tmp_path / "ref.png",
        filter_complex="[0:v][0:s:0]overlay=eof_action=pass[ov];[ov]scale=w=-2:h=480:flags=bicubic,format=yuv420p",
        output_seek=3.5,
    )
    _, burned = fetch_ts(tclient, turl(tgrammar, "avc_aac_pgs.mkv", "seg", token="qh480r0b1"), tmp_path, "burned.ts")
    _, plain = fetch_ts(tclient, turl(tgrammar, "avc_aac_pgs.mkv", "seg", token="qh480r0"), tmp_path, "plain.ts")
    got = transcode.extract_frame(burned, tmp_path / "burned.png", after=3.5)
    whole = transcode.psnr(got, reference)
    inside = transcode.psnr(got, reference, crop=box)
    assert whole >= 30.0 and inside >= 25.0, f"burn-in differs from the overlay reference: whole {whole:.1f} dB, box {inside:.1f} dB"
    nothing = transcode.extract_frame(plain, tmp_path / "plain.png", after=3.5)
    assert transcode.psnr(nothing, reference, crop=box) < 25.0, "the caption box matches the reference without b1"


@p1
def test_q9_no_pgs_rendition_and_bad_burn_tracks(tclient, tgrammar) -> None:
    """PGS is never an HLS rendition; ``b1`` on a text-subtitle file and ``b9`` are 404."""
    for token in ("qh480r0", "qh480r0b1"):
        response = tclient.get(turl(tgrammar, "avc_aac_pgs.mkv", "master", token=token))
        assert response.status == 200, response.curl()
        assert "SUBTITLES" not in response.body.decode(), response.body.decode()
    for fixture, token in (
        ("avc_aac_subs.mkv", "qh480r0b1"),  # burn track is text, not pgs/vobsub
        ("avc_aac_pgs.mkv", "qh480r0b9"),  # no such track
        ("avc_aac_subs.mkv", "qh480r0b9"),
    ):
        for kind in ("master", "index"):
            response = tclient.get(turl(tgrammar, fixture, kind, token=token))
            assert response.status == 404, f"{fixture} {kind} {token}: {response.status} {response.curl()}"


# ---------------------------------------------------------------------------
# Q10 -- HTTP contract
# ---------------------------------------------------------------------------


def encodes(wrapper: transcode.Wrapper) -> list[transcode.Run]:
    """The wrapper's encodes of a source, without vod's background probes."""
    return [r for r in wrapper.runs() if r.is_encode]


@p1
def test_q10_headers_head_range_and_past_the_end(spawn_transcode, ffmpeg_path, grammar, tmp_path) -> None:
    """Content types, HEAD == GET length, Range, and a past-the-end segment.

    Observed on vod main: a transcoded segment is ``video/mp2t`` (the remux
    says ``video/MP2T``; media types are case-insensitive, compared lower-cased),
    playlists are ``application/vnd.apple.mpegurl``, a Range request is answered
    206 with a matching Content-Range (pinned), and segment 4 of the 12 s
    fixture is 404 and starts no run.

    Mutation: HEAD without the segment's Content-Length, a Range request that
    returns 200, or a past-the-end segment that spins up an encode.
    """
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar)
    with http:
        master = http.get(turl(g, "avc_aac.mp4", "master"))
        index = http.get(turl(g, "avc_aac.mp4", "index"))
        for name, response in (("master", master), ("index", index)):
            assert response.status == 200, response.curl()
            assert response.header("content-type", "").lower() == "application/vnd.apple.mpegurl", (name, response.header("content-type"))
            assert response.header("access-control-allow-origin") == "*", (name, response.headers_raw)
        assert encodes(wrapper) == [], "a playlist request started an encode"

        url = turl(g, "avc_aac.mp4", "seg", n=1)
        got = http.get(url)
        assert got.status == 200, got.curl()
        assert got.header("content-type", "").lower() == "video/mp2t", got.header("content-type")
        head = http.head(url)
        assert head.status == 200 and head.header("content-length") == str(len(got.body)) == got.header("content-length"), (
            head.headers_raw, len(got.body), got.curl()
        )
        assert head.header("content-type") == got.header("content-type")
        assert got.header("accept-ranges") == "bytes"
        ranged = http.get(url, headers={"Range": "bytes=0-99"})
        assert ranged.status == 206, f"Range: {ranged.status} {ranged.curl()}"
        assert ranged.header("content-range") == f"bytes 0-99/{len(got.body)}", ranged.headers_raw
        assert ranged.body == got.body[:100]
        before = len(encodes(wrapper))

        past = turl(g, "avc_aac.mp4", "seg", n=4)
        for method in ("GET", "HEAD"):
            response = http.request(method, past)
            assert response.status == 404, f"{method} {past}: {response.status}"
        farther = http.get(turl(g, "avc_aac.mp4", "seg", n=400))
        assert farther.status == 404, farther.curl()
    assert len(encodes(wrapper)) == before == 1, [r.argv for r in encodes(wrapper)]


@p1
def test_q10_transcoded_segment_is_cors_open(tclient, tgrammar) -> None:
    """A transcoded segment is readable cross-origin like every other artifact.

    Repro: ``curl -si -H 'Origin: http://x.test' <vod>/hls/avc_aac.mp4/seg-1-v1-a1-qh480r1000.ts``
    must carry ``Access-Control-Allow-Origin``, like the remux segment. Fixed in
    vod 1c7ba0b (handleTranscodeSegment now goes through the CORS path); this was
    a strict xfail until then.
    """
    response = tclient.get(turl(tgrammar, "avc_aac.mp4", "seg"), headers={"Origin": "http://x.test"})
    assert response.status == 200, response.curl()
    assert response.header("access-control-allow-origin") == "*", response.headers_raw


# ---------------------------------------------------------------------------
# Q11 -- shared runs and seeks
# ---------------------------------------------------------------------------


@p1
def test_q11_concurrent_viewers_share_one_run_and_a_far_seek_starts_another(
    spawn_transcode, ffmpeg_path, grammar, long_root
) -> None:
    """Two viewers of segment 1 get identical bytes from one encode; a far seek adds a run.

    Segment 40 is 156 s in: its run starts with ``-ss 156.000 -start_number 39``.

    Mutation: one encode per request (two runs for the simultaneous GETs), or
    serving the far segment from the first run (no new run, or a timeout).
    """
    tmp_path = long_root / "q11"
    tmp_path.mkdir(exist_ok=True)
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar, root=long_root)
    url = turl(g, LONG, "seg", n=1, token="qh480r1000")

    def fetch(_):
        with Client(server.base_url, timeout=120.0) as c:
            return c.get(url)

    with http:
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            first, second = list(pool.map(fetch, range(2)))
        assert first.status == second.status == 200, (first.status, second.status, first.curl())
        assert first.body == second.body and len(first.body) > 10_000
        runs = encodes(wrapper)
        assert len(runs) == 1, [r.argv for r in runs]
        assert runs[0].value("-ss") is None, runs[0].argv

        far = http.get(turl(g, LONG, "seg", n=40, token="qh480r1000"))
        assert far.status == 200, far.curl()
    new = encodes(wrapper)[1:]
    assert new, "a seek 39 segments ahead did not start a second run"
    assert any(r.value("-ss") == "156.000" and r.value("-start_number") == "39" for r in new), [r.argv for r in new]


# ---------------------------------------------------------------------------
# Q12 -- concurrency cap
# ---------------------------------------------------------------------------


@p1
def test_q12_transcode_max_rejects_a_second_source_with_503(spawn_transcode, ffmpeg_path, grammar, long_root) -> None:
    """With ``-transcode-max 1`` a second source is refused 503 + ``Retry-After: 5``.

    The long source's run is alive (it keeps encoding ahead of its viewer), so a
    segment of another file within seconds finds no slot; no encode starts for it.

    Mutation: ignore the cap (the second request is 200) or drop Retry-After.
    """
    tmp_path = long_root / "q12"
    tmp_path.mkdir(exist_ok=True)
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar, "-transcode-max", "1", root=long_root)
    with http:
        first = http.get(turl(g, LONG, "seg", n=1))
        assert first.status == 200, first.curl()
        started = time.monotonic()
        second = http.get(turl(g, "avc_aac.mp4", "seg"))
        assert time.monotonic() - started < 30
        assert second.status == 503, f"{second.status} {second.curl()} {second.body[:200]!r}"
        assert second.header("retry-after") == "5", second.headers_raw
        assert len(encodes(wrapper)) == 1, [r.argv for r in encodes(wrapper)]
        again = http.get(turl(g, LONG, "seg", n=2))
        assert again.status == 200, "the first source stopped working after the rejection"


# ---------------------------------------------------------------------------
# Q13 -- failure memo
# ---------------------------------------------------------------------------


@p1
def test_q13_failed_encode_is_502_and_memoised_for_ten_seconds(spawn_transcode, ffmpeg_path, grammar) -> None:
    """A failing encoder gives 502; a retry inside 10 s is 502 without a new run.

    After 11 s the segment is tried again (a new run, 502 again).

    Mutation: no memo (every retry spawns ffmpeg) or a permanent memo (never
    retried).
    """
    import tempfile

    tmp_path = Path(tempfile.mkdtemp(prefix="q13-"))
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar, fail=True)
    url = turl(g, "avc_aac.mp4", "seg")
    with http:
        failed_at = time.monotonic()
        first = http.get(url)
        assert first.status == 502, f"{first.status} {first.curl()} {first.body[:200]!r}"
        runs = encodes(wrapper)
        assert len(runs) >= 1
        time.sleep(1.0)
        retry = http.get(url)
        assert retry.status == 502, retry.curl()
        assert time.monotonic() - failed_at < 10.0, "the test was too slow to check the memo window"
        assert len(encodes(wrapper)) == len(runs), "a retry inside the memo window started a new run"
        wait = 11.0 - (time.monotonic() - failed_at)
        if wait > 0:
            time.sleep(wait)
        later = http.get(url)
        assert later.status == 502, later.curl()
        assert len(encodes(wrapper)) > len(runs), "no new run after the memo expired"


# ---------------------------------------------------------------------------
# Q16 -- the run token never reaches the log
# ---------------------------------------------------------------------------


@p1
def test_q16_run_token_is_scrubbed_from_stderr(spawn_transcode, ffmpeg_path, grammar, tmp_path) -> None:
    """ffmpeg's argv carries a per-run secret URL; a failing run must not log it.

    The failing wrapper echoes its argv (including ``/in/<token>``) as the first
    stderr line, which vod folds into the error it logs and returns.

    Mutation: pass the raw ffmpeg stderr through -- the token shows up in vod's
    stderr or in the 502 body.
    """
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar, fail=True)
    with http:
        response = http.get(turl(g, "avc_aac.mp4", "seg"))
        assert response.status == 502, response.curl()
    runs = encodes(wrapper)
    assert runs, "no encode was started"
    tokens = {m for r in runs for arg in r.argv for m in re.findall(r"/(?:in|out)/([0-9a-f]{32})", arg)}
    assert tokens, [r.argv for r in runs]
    time.sleep(0.5)
    log = server.stderr_text()
    for token in tokens:
        assert token not in log, f"run token leaked to stderr:\n{log[-1500:]}"
        assert token not in response.body.decode("utf-8", "replace"), response.body[:300]
    assert "wrapper failure" in log and "<token>" in log, (
        "the failure cause never reached the log with the token replaced, so the scrub check proves nothing:\n"
        + log[-1000:]
    )


# ---------------------------------------------------------------------------
# Q14 -- auth is checked before any run starts
# ---------------------------------------------------------------------------


@p1
def test_q14_auth_is_enforced_before_a_run_starts(spawn_transcode, ffmpeg_path, grammar, tmp_path) -> None:
    """401 without a token, 403 with a wrong one, and no encode for either.

    Mutation: authorize after starting the run (the wrapper log shows an
    encode for the refused request) or skip the check on ``-q`` URLs.
    """
    good = {"Authorization": "Bearer s3cret"}
    server, wrapper, g, http = start(
        spawn_transcode, tmp_path, ffmpeg_path, grammar, "-auth-token", "s3cret", ready_headers=good
    )
    with http:
        for kind in ("master", "index", "seg"):
            url = turl(g, "avc_aac.mp4", kind)
            assert http.get(url).status == 401, f"{kind} without a token"
            assert http.get(url, headers={"Authorization": "Bearer nope"}).status == 403, f"{kind} with a wrong token"
        assert encodes(wrapper) == [], "an unauthorised request started an encode"
        ok = http.get(turl(g, "avc_aac.mp4", "seg"), headers=good)
        assert ok.status == 200 and len(ok.body) > 10_000, ok.curl()
        assert http.get(turl(g, "avc_aac.mp4", "master"), headers=good).status == 200
    assert len(encodes(wrapper)) == 1


# ---------------------------------------------------------------------------
# Q15 -- startup and storage
# ---------------------------------------------------------------------------

MARKER = ".vod-transcode"


def _run_vod(vod_server, tmp_path, *flags, timeout: float = 20.0):
    port = contract.free_port()
    done = contract.run_process(
        vod_server.binary_path,
        ["-root", str(vod_server.root), "-listen", f"127.0.0.1:{port}", *flags],
        timeout=timeout,
    )
    return done, port


@p1
def test_q15_missing_ffmpeg_binary_exits_non_zero(vod_server, tmp_path) -> None:
    """``-ffmpeg /nonexistent`` is a startup error, not a silent remux-only server."""
    done, port = _run_vod(vod_server, tmp_path, "-ffmpeg", "/nonexistent/ffmpeg", "-transcode-dir", str(tmp_path / "t"))
    assert done.returncode != 0, f"exit 0, stderr={done.stderr!r}"
    assert "ffmpeg" in done.stderr, done.stderr
    assert not contract.port_accepts("127.0.0.1", port)


@p1
def test_q15_bad_storage_exits_non_zero(vod_server, ffmpeg_path, tmp_path) -> None:
    """An unknown ``-transcode-storage`` value is refused at startup."""
    done, port = _run_vod(
        vod_server, tmp_path, "-ffmpeg", ffmpeg_path, "-transcode-storage", "tape", "-transcode-dir", str(tmp_path / "t")
    )
    assert done.returncode != 0, f"exit 0, stderr={done.stderr!r}"
    assert done.stderr.strip(), "no reason printed"
    assert not contract.port_accepts("127.0.0.1", port)


@p1
def test_q15_foreign_non_empty_dir_is_refused(vod_server, ffmpeg_path, tmp_path) -> None:
    """vod wipes its work dir on exit, so it refuses a non-empty dir it did not create.

    The dir is recognised by the ``.vod-transcode`` marker; a directory with
    somebody's files and no marker must survive untouched.
    """
    foreign = tmp_path / "precious"
    foreign.mkdir()
    keep = foreign / "photos.txt"
    keep.write_text("do not delete")
    done, port = _run_vod(vod_server, tmp_path, "-ffmpeg", ffmpeg_path, "-transcode-dir", str(foreign))
    assert done.returncode != 0, f"exit 0, stderr={done.stderr!r}"
    assert keep.read_text() == "do not delete" and not (foreign / MARKER).exists(), list(foreign.iterdir())
    assert not contract.port_accepts("127.0.0.1", port)


@p1
def test_q15_marker_created_and_dir_wiped_on_sigterm(spawn_transcode, ffmpeg_path, grammar, tmp_path) -> None:
    """The work dir gets a marker, fills while serving, and is emptied (marker kept) by SIGTERM.

    A directory that already carries the marker may hold stale files.

    Mutation: leave segments behind on shutdown, or delete the marker.
    """
    tdir = tmp_path / "tdir"
    tdir.mkdir()
    (tdir / MARKER).write_text("vod transcode work dir\n")
    stale = tdir / "stale-run"
    stale.mkdir()
    (stale / "seg-0.ts").write_bytes(b"x")
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar)
    assert (tdir / MARKER).is_file()
    with http:
        assert http.get(turl(g, "avc_aac.mp4", "seg")).status == 200
    assert any(p.name != MARKER for p in tdir.rglob("*")), "segments were not stored under -transcode-dir"
    code = server.stop()
    assert code == 0, f"SIGTERM exit {code}\n{server.stderr_text()[-500:]}"
    assert [p.name for p in tdir.iterdir()] == [MARKER], list(tdir.rglob("*"))


@p1
def test_q15_fresh_dir_gets_a_marker(spawn_transcode, ffmpeg_path, grammar, tmp_path) -> None:
    """A dir that did not exist is created with the marker inside."""
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar)
    http.close()
    assert (tmp_path / "tdir" / MARKER).is_file()


@p1
def test_q15_memory_storage_serves_the_same_master_and_media(spawn_transcode, ffmpeg_path, grammar, corpus, tmp_path) -> None:
    """Q3 and Q5 again with ``-transcode-storage memory``; nothing lands on disk."""
    server = spawn_transcode(tmp_path, "-transcode-storage", "memory")
    g = gram(server, grammar)
    with Client(server.base_url, timeout=120.0) as http:
        check_master_contract(http, g)
        check_valid_media(http, g, corpus, tmp_path, "avc_aac.mp4")
    tdir = tmp_path / "tdir"
    on_disk = [p for p in tdir.rglob("*") if p.is_file() and p.name != MARKER] if tdir.exists() else []
    assert not on_disk, on_disk


# ---------------------------------------------------------------------------
# Q17 / Q18 -- long-running behaviour (slow)
# ---------------------------------------------------------------------------


def _ffmpeg_pid(wrapper: transcode.Wrapper) -> int:
    runs = encodes(wrapper)
    assert len(runs) == 1, [r.argv for r in runs]
    return runs[0].pid


@p1
@pytest.mark.slow
@pytest.mark.timeout(300)
def test_q17_idle_run_is_reaped(spawn_transcode, ffmpeg_path, grammar, long_root) -> None:
    """With no viewer, the ffmpeg child is alive at 20 s and gone by ~70 s (idle timeout 60 s).

    Mutation: never reap (the child is still there at 90 s) or reap at once
    (gone at 20 s).
    """
    tmp_path = long_root / "q17"
    tmp_path.mkdir(exist_ok=True)
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar, root=long_root)
    with http:
        for n in (1, 2):
            assert http.get(turl(g, LONG, "seg", n=n)).status == 200
    last_request = time.monotonic()
    pid = _ffmpeg_pid(wrapper)
    assert transcode.alive(pid), "the run died right after serving"
    time.sleep(max(0.0, 20.0 - (time.monotonic() - last_request)))
    assert transcode.alive(pid), "the idle run was reaped within 20 s (idle timeout is 60 s)"
    assert pid in [p for p, _ in server.children()], server.children()
    gone = wait_for(lambda: not transcode.alive(pid), 90.0 - (time.monotonic() - last_request), interval=1.0)
    elapsed = time.monotonic() - last_request
    assert gone, f"the ffmpeg child was still alive {elapsed:.0f} s after the last request"
    assert elapsed < 80.0, f"reaped only after {elapsed:.0f} s"
    assert pid not in [p for p, _ in server.children()]


@p1
@pytest.mark.slow
@pytest.mark.timeout(300)
def test_q18_far_ahead_run_pauses_and_resumes_without_restarting(spawn_transcode, ffmpeg_path, grammar, long_root) -> None:
    """A run far ahead of its viewer stops using CPU; the viewer resumes it.

    After segment 1 the encoder races ahead and then pauses (CPU time flat over
    5 s). After 50 s of that, segments 2-6 are served in order, by the same
    process (still one run). vod reaps a run that no request has used for 60 s,
    so the viewer reloads its playlist once the pause is seen: the 50 s then
    count from that request, however long the encoder took to get ahead.

    Mutation: a run that never throttles (CPU keeps growing) or one that is
    killed and restarted on resume (a second encode).
    """
    tmp_path = long_root / "q18"
    tmp_path.mkdir(exist_ok=True)
    server, wrapper, g, http = start(spawn_transcode, tmp_path, ffmpeg_path, grammar, root=long_root)
    with http:
        assert http.get(turl(g, LONG, "seg", n=1)).status == 200
        pid = _ffmpeg_pid(wrapper)

        def flat() -> bool:
            before = transcode.cpu_seconds(pid)
            time.sleep(5.0)
            after = transcode.cpu_seconds(pid)
            return before is not None and before == after

        assert wait_for(flat, 60.0, interval=0.0), (
            f"CPU time of the run kept growing for 60 s after segment 1 (pid {pid}); it never paused"
        )
        assert http.get(turl(g, LONG, "index")).status == 200
        paused_at = time.monotonic()
        assert transcode.alive(pid)
        time.sleep(max(0.0, 50.0 - (time.monotonic() - paused_at)))
        assert transcode.alive(pid), "the paused run was stopped within 50 s of a request (idle timeout is 60 s)"
        for n in range(2, 7):
            response = http.get(turl(g, LONG, "seg", n=n))
            assert response.status == 200 and len(response.body) > 10_000, f"seg-{n}: {response.status} {response.curl()}"
    runs = encodes(wrapper)
    assert len(runs) == 1 and runs[0].pid == pid, "resuming restarted the encoder: " + str([r.argv for r in runs])
