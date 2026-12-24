"""Group H -- real-client playback in Chrome (plan §3, RW10).

ffmpeg proves the bytes decode; only a player enforces the MSE rules, the
segment timeline, codec strings, CORS and byte ranges.  These tests drive
installed Chrome (Playwright ``channel="chrome"``: bundled Chromium has no
H.264/AAC) against the pinned local hls.js 1.7.3 / dash.js 5.2.1 from
:mod:`regression.browser`, with the harness page served from its own origin so
every player fetch is cross-origin.

What is asserted where:

* H1/H2: for each fixture the expectation table lists, the media clock advances
  5 s (or to ``duration - 0.5 s`` for the 3 s fixture), no *fatal* player error
  occurred, ``readyState >= 3`` and the buffered ranges are contiguous from 0.
  For a fixture the table lists as ``refuses`` the same run must not play.
* H3: seeking to 50 % and 90 % resumes playback, and the seek target lies
  inside a buffered range (no gap at the target).
* H4: Safari/WebKit native HLS; skipped with the measured reason when the
  Playwright WebKit build or safaridriver is unavailable.
* H5: the second audio rendition of ``avc_aac_2audio.mp4`` becomes the enabled
  track (hls.js ``audioTracks``) and playback continues without a stall.
* H6: the server's only subtitle artifact that a player can use -- the WebVTT
  sidecar ``dash/subs_en.vtt/sub-.vtt`` (HLS refuses the file, DASH wraps the
  same sidecar in an MPD with no media) -- parses in the browser's
  ``TextTrack`` at the expected cue times and shows a cue while playing.
* H7: VLC (when on PATH) opens, demuxes and exits cleanly for an HLS master and
  a DASH MPD.
* HT1-HT6 (slow, needs ``-ffmpeg``): hls.js plays the on-the-fly transcode
  ``master-v1-a1-qh480r1000`` of four fixtures (``avc_ac3.mp4`` is refused as a
  remux but plays transcoded because the audio becomes AAC), a generated long
  720p source at ``qh720r0``, and keeps playing after a seek to 50 %. Their
  cells live under ``hls.js+transcode`` in the table, keyed ``<fixture>@<token>``.
* H8: no CORS error from this page's origin for master, media playlist, init,
  media segment, and a Range request.

The expectation table ``regression/browser/expectations.json`` is a *measurement*
of this Chrome build: a cell that starts disagreeing is a failure, and changing
the table is a decision (record the browser version in the commit).

Skipping: without Playwright or an installed Chrome the session fixture skips
every test with the import/launch reason; the default run (and the P0 gate) is
unchanged because nothing here is marked ``p0``.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import time
from pathlib import Path
from urllib.parse import urlsplit

import pytest

from regression.browser.driver import BrowserUnavailable, PlayerDriver
from regression.harness.browser_host import BrowserHost
from regression.harness.client import Client
from regression.harness.crawl import crawl
from regression.harness.grammar import Grammar
from regression.harness.server import VodServer
from regression.test_b_manifests import MATRIX

pytestmark = [
    pytest.mark.regression,
    pytest.mark.p1,
    pytest.mark.browser,
    pytest.mark.needs_browser,
]

EXPECTATIONS_PATH = Path(__file__).resolve().parent / "browser" / "expectations.json"
EXPECTATIONS = json.loads(EXPECTATIONS_PATH.read_text(encoding="utf-8"))

#: Fixtures whose DASH MPD carries no audio/video (the subtitle sidecar only).
NOT_PLAYABLE = frozenset({"subs_en.vtt"})

HLS_CELLS = [
    pytest.param(fixture, outcome, id=fixture)
    for fixture, outcome in EXPECTATIONS["hls.js"].items()
]
#: B6 transcode cells: "<fixture>@<token>" -> outcome (not part of the served-corpus coverage test).
TRANSCODE_CELLS = {
    key: outcome for key, outcome in EXPECTATIONS["hls.js+transcode"].items()
}
TRANSCODE_CORPUS_CELLS = [
    pytest.param(key, outcome, id=f"HT{number}-{key}")
    for number, (key, outcome) in enumerate(TRANSCODE_CELLS.items(), 1)
    if not key.startswith("long_720p.mp4")
]
LONG_FIXTURE = "long_720p.mp4"
LONG_TOKEN = "qh720r0"
#: A cold transcode run needs time to start x264; no prewarm, generous start.
TRANSCODE_START_TIMEOUT = 60.0
TRANSCODE_TIMEOUT = 90.0

DASH_CELLS = [
    pytest.param(fixture, outcome, id=fixture)
    for fixture, outcome in EXPECTATIONS["dash.js"].items()
]

#: One cell per container/player path for H3 (TS, fMP4, DASH).
SEEK_CELLS = (
    pytest.param("hls", "hls", id="hls-ts"),
    pytest.param("hlsfmp4", "hls", id="hls-fmp4"),
    pytest.param("dash", "dash", id="dash-fmp4"),
)

#: The five-second bar from H1/H2, and the tolerance for "one frame" at 24 fps.
ADVANCE_SECONDS = 5.0
FRAME_TOLERANCE = 0.05


# ---------------------------------------------------------------------------
# Fixtures
# ---------------------------------------------------------------------------


@pytest.fixture(scope="session")
def browser_host() -> BrowserHost:
    """The harness page's own origin (a different port than vod)."""
    host = BrowserHost().start()
    try:
        yield host
    finally:
        host.close()


@pytest.fixture(scope="session")
def chrome(browser_host: BrowserHost) -> PlayerDriver:
    """One installed-Chrome page for the whole session, or a clean skip."""
    try:
        driver = PlayerDriver(browser_host.page_url)
    except BrowserUnavailable as exc:
        pytest.skip(f"real-client playback unavailable: {exc}")
    try:
        yield driver
    finally:
        driver.close()


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _detail(result: dict) -> str:
    """A compact, printable summary of one playback run."""
    fatal = [entry.get("details") for entry in result.get("fatal") or []]
    errors = [entry.get("details") for entry in result.get("errorEvents") or []]
    return (
        f"played={result.get('played')} advance={result.get('advance', 0):.2f}s "
        f"target={result.get('target', 0):.2f}s duration={result.get('duration')} "
        f"readyState={result.get('readyState')} buffered={result.get('buffered')} "
        f"fatal={fatal} errors={errors} startError={result.get('startError')!r} "
        f"attempts={result.get('attempt_log')} "
        f"url={result.get('url')}"
    )


def _source_has_audio(corpus, fixture: str) -> bool:
    """True when the SOURCE file carries an audio stream (ffprobe, the oracle)."""
    from regression.harness import ffprobe

    streams = ffprobe.probe(corpus[fixture]).get("streams", [])
    return any(stream.get("codec_type") == "audio" for stream in streams)


def _measured_state(result: dict, source_has_audio: bool) -> str:
    """plays | video-only | refuses, as the browser's decode counters saw it.

    ``video-only`` means the clock advanced but the source
    has audio and no audio byte was ever handed to the decoder: the stream the
    server delivered silently lost its audio (backlog G1/G2).
    """
    if not result["played"] or result["fatal"] or result["readyState"] < 3:
        return "refuses"
    # webkitVideoDecodedByteCount stays 0 for VP9 in this Chrome build although
    # frames render (measured on vp9_opus.*), so only the audio counter, which
    # is reliable for AAC, AC-3, FLAC and Opus, separates plays from video-only.
    audio = result.get("audioDecodedBytes")
    if source_has_audio and audio is not None and audio <= 0:
        return "video-only"
    return "plays"


def _assert_state(result: dict, label: str, expected: str, source_has_audio: bool) -> None:
    """The measured state must equal the table's, in either direction."""
    actual = _measured_state(result, source_has_audio)
    detail = (
        f"{_detail(result)} audioDecodedBytes={result.get('audioDecodedBytes')} "
        f"videoDecodedBytes={result.get('videoDecodedBytes')} source_has_audio={source_has_audio}"
    )
    assert actual == expected, (
        f"{label}: the table says {expected!r} but the client measured {actual!r}: {detail}"
    )
    if expected == "plays":
        _assert_plays(result, label)
    elif expected == "refuses":
        _assert_refuses(result, label)


def _assert_plays(result: dict, label: str) -> None:
    """H1/H2: advanced, no fatal error, future data available, buffer contiguous."""
    detail = _detail(result)
    assert result["played"], f"{label}: expected playback, got {detail}"
    assert not result["fatal"], f"{label}: fatal player error during playback: {detail}"
    assert result["readyState"] >= 3, f"{label}: readyState < 3 (HAVE_FUTURE_DATA): {detail}"
    assert result["coveredFromZero"], f"{label}: buffered ranges do not start at 0: {detail}"
    assert result["contiguous"], (
        f"{label}: buffered ranges are not contiguous (gap {result['maxGap']:.3f}s): {detail}"
    )


def _assert_refuses(result: dict, label: str) -> None:
    """The table says this client refuses this fixture; a play is a failure."""
    detail = _detail(result)
    assert not result["played"], f"{label}: the table says 'refuses' but the client played: {detail}"
    evidence = (
        result.get("startError")
        or result.get("fatal")
        or result.get("error")
        or result.get("advance", 0.0) < (result.get("target") or ADVANCE_SECONDS)
    )
    assert evidence, f"{label}: 'refuses' without any observable failure: {detail}"


def _buffered_covers(buffered: list[list[float]], target: float) -> bool:
    return any(start <= target <= end for start, end in buffered)


def _wait_for_active_cue(chrome: PlayerDriver, expected: str, timeout: float = 10.0) -> list[str]:
    deadline = time.monotonic() + timeout
    seen: list[str] = []
    while time.monotonic() < deadline:
        seen = chrome.active_cue_text()
        if any(expected in text for text in seen):
            return seen
        time.sleep(0.1)
    return seen


# ---------------------------------------------------------------------------
# The table itself
# ---------------------------------------------------------------------------


def test_expectation_table_covers_the_served_corpus() -> None:
    """The table is exactly the served fixtures per client, valued plays/refuses.

    Mutation: drop a corpus file from the table (a regression it would have
    caught silently disappears) or add an unserved one (the module would try to
    play a 400/404) -- the set assertion fires.
    """
    hls_served = {fixture for fixture, row in MATRIX.items() if row["hls"] == 200}
    dash_served = {fixture for fixture, row in MATRIX.items() if row["dash"] == 200}
    dash_playable = dash_served - NOT_PLAYABLE

    assert set(EXPECTATIONS["hls.js"]) == hls_served, (
        f"hls.js table covers {sorted(EXPECTATIONS['hls.js'])} but the corpus serves "
        f"{sorted(hls_served)}"
    )
    assert set(EXPECTATIONS["dash.js"]) == dash_playable, (
        f"dash.js table covers {sorted(EXPECTATIONS['dash.js'])} but the corpus serves "
        f"{sorted(dash_playable)} (excluding the subtitle-only {sorted(NOT_PLAYABLE)})"
    )
    for client in ("hls.js", "dash.js"):
        for fixture, outcome in EXPECTATIONS[client].items():
            assert outcome in ("plays", "video-only", "refuses"), f"{client}/{fixture}: {outcome!r}"
    assert "--grammar" not in EXPECTATIONS, "recorded_with must not carry pytest state"
    # The transcode cells are keyed "<fixture>@<token>" and are deliberately not
    # compared with the served-corpus set above (the long source is generated).
    for key, outcome in EXPECTATIONS["hls.js+transcode"].items():
        assert "@" in key and outcome in ("plays", "video-only", "refuses"), f"hls.js+transcode/{key}: {outcome!r}"


def test_expectation_table_records_the_browser_it_was_measured_on(
    chrome: PlayerDriver,
) -> None:
    """The table names the browser build; a different Chrome is a decision, not noise.

    Mutation: record a different Chrome version in the JSON -- this fires while
    every playback assertion would still pass, so the table cannot silently go
    stale after a browser upgrade.
    """
    recorded = EXPECTATIONS["recorded_with"]["browser"]
    assert chrome.browser_version in recorded, (
        f"expectations were recorded on {recorded!r}; this is Chrome "
        f"{chrome.browser_version}. Re-measure and update the table deliberately."
    )
    environment = chrome.environment()
    assert environment["hlsVersion"] == EXPECTATIONS["recorded_with"]["players"]["hls.js"]
    assert environment["dashVersion"] == EXPECTATIONS["recorded_with"]["players"]["dash.js"]


# ---------------------------------------------------------------------------
# H1 / H2 -- playback per client
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(("fixture", "outcome"), HLS_CELLS)
def test_h1_hls_hlsjs(
    chrome: PlayerDriver, grammar: Grammar, corpus, fixture: str, outcome: str
) -> None:
    """Chrome + hls.js plays (or, per the table, refuses) each HLS fixture.

    The 5 s advance is the plan's bar; ``tiny_3s.mp4`` is shorter than that, so
    the driver lowers the target to ``duration - 0.5 s`` and the same
    classification applies (see ``clamp_to_duration``).

    Mutation: serve a corrupt TS segment (``selftest.proxy`` fault
    ``corrupt_ts``) -- Chrome raises PIPELINE_ERROR_DECODE / hls.js reports
    ``mediaSourceRequiresReset``, the clock stays at 0 and the ``plays``
    assertion fires.  For an fMP4 fixture the ``swap_init`` fault
    (``avc1`` -> ``hvc1``) fails the same way with ``bufferAddCodecError``.
    """
    label = f"hls.js {fixture}"
    result = chrome.play_hls(
        grammar.manifest("hls", fixture),
        min_advance=ADVANCE_SECONDS,
        timeout=25.0,
    )
    _assert_state(result, label, outcome, _source_has_audio(corpus, fixture))


@pytest.mark.parametrize(("fixture", "outcome"), DASH_CELLS)
def test_h2_dash_dashjs(
    chrome: PlayerDriver, grammar: Grammar, corpus, fixture: str, outcome: str
) -> None:
    """Chrome + dash.js plays (or, per the table, refuses) each DASH fixture.

    Covers fMP4 and the WebM representations (``vp9_opus.*``).

    Mutation: point the MPD's ``media`` template at a non-existent fragment
    (or truncate it) -- dash.js reports a stream/download error and the clock
    stays at 0, so a ``plays`` cell fails.
    """
    label = f"dash.js {fixture}"
    result = chrome.play_dash(
        grammar.manifest("dash", fixture),
        min_advance=ADVANCE_SECONDS,
        timeout=25.0,
    )
    _assert_state(result, label, outcome, _source_has_audio(corpus, fixture))


# ---------------------------------------------------------------------------
# H3 -- seek
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(("proto", "kind"), SEEK_CELLS)
def test_h3_seek_to_half_and_ninety_percent(
    chrome: PlayerDriver, grammar: Grammar, proto: str, kind: str
) -> None:
    """Seeking to 50 % and 90 % resumes playback with no gap at the target.

    A real player resolves the seek against its buffered ranges and the segment
    timeline; a wrong ``EXTINF``/``SFT`` or a hole in the segments stalls here
    even though the crawler and ffmpeg are happy.

    Mutation: drop the last segment from the media playlist (``selftest.proxy``
    fault ``drop_last_segment``) -- the 90 % seek has no data, the clock never
    advances and this assertion fires.
    """
    result = (
        chrome.play_hls(grammar.manifest("hls", "avc_aac.mp4"), min_advance=1.0, timeout=25.0)
        if kind == "hls"
        else chrome.play_dash(grammar.manifest("dash", "avc_aac.mp4"), min_advance=1.0, timeout=25.0)
    )
    assert result["played"], f"{proto}: playback did not start: {_detail(result)}"
    duration = result["duration"]
    assert duration and duration > 8.0, f"{proto}: unexpected duration {duration!r}"
    assert _buffered_covers(result["buffered"], 0.0), (
        f"{proto}: buffered ranges do not cover the start: {_detail(result)}"
    )

    for fraction in (0.5, 0.9):
        target = duration * fraction
        chrome.seek(target)
        after = chrome.observe(min_advance=0.8, timeout=15.0)
        label = f"{proto} seek to {fraction:.0%} ({target:.2f}s)"
        assert after["currentTime"] >= target - 0.1, (
            f"{label}: the seek did not land: {_detail(after)}"
        )
        assert after["played"], f"{label}: playback did not resume: {_detail(after)}"
        assert not after["fatal"], f"{label}: fatal player error after seeking: {_detail(after)}"
        assert after["readyState"] >= 3, f"{label}: readyState < 3: {_detail(after)}"
        assert _buffered_covers(after["buffered"], target), (
            f"{label}: the seek target is not inside a buffered range: {_detail(after)}"
        )
        assert after["maxGap"] <= FRAME_TOLERANCE, (
            f"{label}: buffer gap {after['maxGap']:.3f}s exceeds one frame: {_detail(after)}"
        )


# ---------------------------------------------------------------------------
# H4 -- Safari / WebKit native HLS
# ---------------------------------------------------------------------------


@pytest.mark.p2
def test_h4_safari_native_hls(browser_host: BrowserHost, grammar: Grammar) -> None:
    """Native ``<video src=master.m3u8>`` in WebKit, or a skip that names why.

    Playwright's WebKit is not Safari: it uses its own media stack, and on this
    machine the Playwright WebKit build is not installed (``p.webkit`` is only
    a parity check, not a Safari substitute).  When it *is* usable the test
    reports how it differs by running the same native playback H4 asks for.
    """
    try:
        webkit = PlayerDriver(browser_host.page_url, engine="webkit")
    except BrowserUnavailable as exc:
        pytest.skip(f"needs safaridriver/WebKit parity check: {exc}")
    try:
        result = webkit.play_native(
            grammar.manifest("hls", "avc_aac.mp4"), min_advance=2.0, timeout=20.0
        )
        assert result["played"], (
            "Playwright WebKit is installed but does not play native HLS; record how it "
            f"differs from Safari: {_detail(result)}"
        )
        assert not result["fatal"], _detail(result)
    finally:
        webkit.close()


# ---------------------------------------------------------------------------
# H5 -- audio track switching
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("proto", ("hls", "hlsfmp4"), ids=("hls-ts", "hls-fmp4"))
def test_h5_switch_to_the_second_audio_track(
    chrome: PlayerDriver, grammar: Grammar, proto: str
) -> None:
    """The second audio rendition becomes enabled and playback keeps going.

    The master lists both EXT-X-MEDIA renditions; hls.js exposes them as
    ``audioTracks``.  A switch that leaves the element stalled (or fails to
    change the enabled track) is a real-client regression that the manifest
    tests cannot see.

    Mutation: have ``setAudioTrack`` leave the old rendition enabled -- the
    enabled-flag assertion fires while playback still advances, so the test
    fails for the right reason.
    """
    label = f"{proto} avc_aac_2audio.mp4"
    result = chrome.play_hls(
        grammar.manifest(proto, "avc_aac_2audio.mp4"), min_advance=1.5, timeout=25.0
    )
    assert result["played"], f"{label}: playback did not start: {_detail(result)}"
    tracks = result["audioTracks"]
    assert len(tracks) == 2, f"{label}: expected two audio renditions, got {tracks}"
    assert tracks[0]["enabled"], f"{label}: the first rendition is not the initial default: {tracks}"
    assert not tracks[1]["enabled"], f"{label}: the second rendition starts enabled: {tracks}"
    assert tracks[0]["lang"] != tracks[1]["lang"], (
        f"{label}: the two renditions are indistinguishable: {tracks}"
    )

    switched = chrome.set_audio_track(1)
    assert switched["tracks"], f"{label}: no audio tracks after the switch: {switched}"
    assert switched["tracks"][1]["enabled"], f"{label}: track 2 is not enabled: {switched}"
    assert not switched["tracks"][0]["enabled"], f"{label}: track 1 is still enabled: {switched}"

    after = chrome.observe(min_advance=2.0, timeout=15.0)
    assert after["played"], f"{label}: playback stalled after switching audio: {_detail(after)}"
    assert not after["fatal"], f"{label}: fatal error after switching audio: {_detail(after)}"
    assert after["audioTracks"][1]["enabled"], (
        f"{label}: the switch did not stick: {_detail(after)}"
    )


# ---------------------------------------------------------------------------
# H6 -- subtitles
# ---------------------------------------------------------------------------


def test_h6_sidecar_subtitles_parse_and_show(
    chrome: PlayerDriver, grammar: Grammar
) -> None:
    """The WebVTT sidecar becomes a TextTrack with cues at the served times.

    ``subs_en.vtt`` is refused over HLS (400, no audio/video streams) and the
    DASH MPD wraps the same sidecar as a text Representation; the artifact a
    player can actually use is ``dash/subs_en.vtt/sub-.vtt`` (``text/vtt``,
    CORS-open).  It is attached as an HTML ``<track>`` while a real HLS
    session plays, which is exactly how a page consumes a sidecar.

    Mutation: strip the cue times (or serve the VTT with a non-VTT content
    type) -- ``cues`` stays empty and this test fails; the browser refuses a
    cross-origin track without ``crossorigin`` on the element, which is why the
    page sets it.
    """
    started = chrome.play_hls(
        grammar.manifest("hls", "avc_aac.mp4"), min_advance=1.0, timeout=25.0
    )
    assert started["played"], f"subtitle fixture: playback did not start: {_detail(started)}"

    subtitle_url = grammar.url("dash", "subs_en.vtt", "sub-.vtt")
    loaded = chrome.load_subtitle(subtitle_url)
    track = loaded["cues"]
    assert track["kind"] == "subtitles" and track["mode"] == "showing", (
        f"subtitle track is not showing: {track}"
    )
    cues = track["cues"]
    assert cues is not None, f"subtitle cues never loaded from {subtitle_url}"
    assert [(round(cue["start"], 3), round(cue["end"], 3)) for cue in cues] == [
        (0.0, 2.5),
        (3.0, 5.75),
        (9.0, 11.0),
    ], f"served cue times changed: {cues}"
    assert [cue["text"] for cue in cues] == [
        "first subtitle line",
        "second subtitle line\nspanning a segment boundary",
        "third subtitle line",
    ], f"served cue text changed: {cues}"

    chrome.seek(1.0)
    seen = _wait_for_active_cue(chrome, "first subtitle line")
    assert any("first subtitle line" in text for text in seen), (
        f"no active cue at ~1 s (active cues: {seen})"
    )


# ---------------------------------------------------------------------------
# H7 -- VLC
# ---------------------------------------------------------------------------


@pytest.mark.p2
def test_h7_vlc_demuxes_the_manifests(grammar: Grammar) -> None:
    """VLC opens, demuxes and exits cleanly for an HLS master and a DASH MPD.

    A second, independent demuxer (libavformat inside VLC) on the same bytes:
    it fetches the playlist/MPD and every init/fragment itself.

    Mutation: corrupt a segment through the selftest proxy -- VLC reports
    decode errors (it still exits 0, so this test asserts the demux path, not
    frame fidelity; group C owns decode validity).
    """
    vlc = shutil.which("vlc")
    if vlc is None:
        pytest.skip("vlc is not on PATH")

    for proto in ("hls", "dash"):
        url = grammar.manifest(proto, "avc_aac.mp4")
        completed = subprocess.run(
            [
                vlc,
                "--intf", "dummy",
                "--play-and-exit",
                "--vout=dummy",
                "--aout=dummy",
                "--run-time=3",
                "-vv",
                url,
            ],
            capture_output=True,
            text=True,
            timeout=90,
            stdin=subprocess.DEVNULL,
        )
        output = f"{completed.stdout}\n{completed.stderr}"
        assert completed.returncode == 0, (
            f"VLC exited {completed.returncode} for {url}\n{output[-2000:]}"
        )
        assert "using demux module \"adaptive\"" in output, (
            f"VLC did not use its adaptive demuxer for {url}\n{output[-2000:]}"
        )
        assert "successfully opened" in output, (
            f"VLC never opened {url}\n{output[-2000:]}"
        )


# ---------------------------------------------------------------------------
# H8 -- CORS from a foreign origin
# ---------------------------------------------------------------------------


def test_h8_cross_origin_cors_for_every_artifact(
    chrome: PlayerDriver, browser_host: BrowserHost, vod_server: VodServer, grammar: Grammar
) -> None:
    """Manifest, playlist, init, segment and Range all work from the page origin.

    ``fetch()`` runs in the page, so the browser enforces CORS exactly as it
    does for the players: a missing ``Access-Control-Allow-Origin`` is a
    TypeError, not a status code.  The page origin is asserted to differ from
    vod's before anything is fetched.

    Mutation: drop ``Access-Control-Allow-Origin`` on segments (or answer 401
    without it) -- the media-segment probe returns a ``corsError`` while the
    manifest probe may still pass.
    """
    page_origin = urlsplit(browser_host.base_url)
    media_origin = urlsplit(vod_server.base_url)
    assert (page_origin.scheme, page_origin.hostname, page_origin.port) != (
        media_origin.scheme, media_origin.hostname, media_origin.port
    ), "the harness page must be served from a different origin than vod"

    with Client(vod_server.base_url, timeout=30.0) as client:
        hls = crawl(client, grammar.manifest("hls", "avc_aac.mp4"))
        fmp4 = crawl(client, grammar.manifest("hlsfmp4", "avc_aac.mp4"))
        dash = crawl(client, grammar.manifest("dash", "avc_aac.mp4"))

        ts_playlist = hls.renditions[0].playlist
        ts_segment = hls.renditions[0].segments[0]
        fmp4_init = fmp4.renditions[0].init
        fmp4_segment = fmp4.renditions[0].segments[0]
        dash_init = dash.renditions[0].init
        dash_segment = dash.renditions[0].segments[0]
        assert ts_playlist and fmp4_init and fmp4_segment and dash_init and dash_segment

        probes = {
            "hls master": grammar.manifest("hls", "avc_aac.mp4"),
            "hls media playlist": ts_playlist.url,
            "hls ts segment": ts_segment.url,
            "hlsfmp4 master": grammar.manifest("hlsfmp4", "avc_aac.mp4"),
            "hlsfmp4 init": fmp4_init.url,
            "hlsfmp4 fragment": fmp4_segment.url,
            "dash manifest": grammar.manifest("dash", "avc_aac.mp4"),
            "dash init": dash_init.url,
            "dash fragment": dash_segment.url,
        }
        for label, url in probes.items():
            # The browser only hands JS a response after a successful CORS
            # check; a missing ACAO would surface as a TypeError (corsError)
            # and ``ok`` would be False.  ACAO and Content-Range are not
            # CORS-safelisted response headers, so they are not readable here:
            # assert them with the HTTP client below instead.
            probe = chrome.fetch_probe(url)
            assert probe.get("ok"), f"{label}: CORS/network failure from {browser_host.base_url}: {probe}"
            assert probe["status"] == 200, f"{label}: status {probe['status']}: {probe}"
            assert probe["bytes"] > 0, f"{label}: empty body: {probe}"

            served = client.get(url)
            assert served.header("access-control-allow-origin") == "*", (
                f"{label}: the wire response lacks Access-Control-Allow-Origin: {served.curl()}"
            )

        full = chrome.fetch_probe(ts_segment.url)
        ranged = chrome.fetch_probe(ts_segment.url, {"Range": "bytes=0-99"})
        assert ranged.get("ok"), f"Range probe failed from the page origin: {ranged}"
        assert ranged["status"] == 206, f"Range probe status {ranged['status']}: {ranged}"
        assert ranged["bytes"] == 100, f"Range probe returned {ranged['bytes']} bytes: {ranged}"
        wire_range = client.get(ts_segment.url, headers={"Range": "bytes=0-99"})
        assert wire_range.header("content-range") == f"bytes 0-99/{full['bytes']}", (
            f"Range Content-Range {wire_range.header('content-range')!r} "
            f"!= bytes 0-99/{full['bytes']}"
        )
        assert wire_range.header("access-control-allow-origin") == "*", (
            f"Range response is not CORS-open: {wire_range.curl()}"
        )


# ---------------------------------------------------------------------------
# HT1-HT6 -- hls.js plays the on-the-fly transcode (B6)
# ---------------------------------------------------------------------------

def _transcode_master(grammar: Grammar, fixture: str, token: str) -> str:
    return grammar.url("hls", fixture, f"master-v1-a1-{token}.m3u8")


@pytest.mark.parametrize(("cell", "outcome"), TRANSCODE_CORPUS_CELLS)
@pytest.mark.slow
@pytest.mark.timeout(300)
@pytest.mark.needs_spawn
@pytest.mark.needs_ffmpeg
def test_ht1_to_ht4_hlsjs_plays_the_transcode(
    chrome: PlayerDriver, transcode_server: VodServer, grammar: Grammar, corpus, cell: str, outcome: str
) -> None:
    """hls.js plays ``master-v1-a1-qh480r1000`` for each fixture, audio included.

    ``avc_ac3.mp4`` is refused by hls.js as a remux (no AC-3 for MSE); transcoded,
    its audio is AAC and the same file plays. The driver's definition of
    "played" applies (clock +5 s, readyState >= 3, no fatal error), and the
    audio counter must show audio bytes were decoded.

    Mutation: a transcode that keeps the source codecs (AC-3 audio, HEVC video)
    or advertises CODECS the segments do not match -- the player refuses.
    """
    fixture, token = cell.split("@")
    served = Grammar(grammar.kind, transcode_server.base_url)
    result = chrome.play_hls(
        _transcode_master(served, fixture, token),
        min_advance=ADVANCE_SECONDS,
        timeout=TRANSCODE_TIMEOUT,
        start_timeout=TRANSCODE_START_TIMEOUT,
    )
    _assert_state(result, f"hls.js+transcode {cell}", outcome, _source_has_audio(corpus, fixture))


@pytest.mark.slow
@pytest.mark.timeout(300)
@pytest.mark.needs_spawn
@pytest.mark.needs_ffmpeg
def test_ht7_hlsjs_plays_the_fmp4_transcode(
    chrome: PlayerDriver, transcode_server: VodServer, grammar: Grammar, corpus
) -> None:
    """hls.js plays the fMP4 form of the transcode (``/hlsfmp4/`` master, B6c).

    Added for B8 HG4, which asks for MPEG-TS and fMP4 with a hardware backend
    forced (``--hwaccel``); without the flag it is the software fMP4 case.
    """
    served = Grammar(grammar.kind, transcode_server.base_url)
    result = chrome.play_hls(
        served.url("hlsfmp4", "avc_aac.mp4", "master-v1-a1-qh480r1000.m3u8"),
        min_advance=ADVANCE_SECONDS,
        timeout=TRANSCODE_TIMEOUT,
        start_timeout=TRANSCODE_START_TIMEOUT,
    )
    _assert_state(result, "hls.js+transcode fmp4 avc_aac.mp4", "plays", _source_has_audio(corpus, "avc_aac.mp4"))


@pytest.fixture
def long_server(spawn_transcode, long_root, tmp_path, grammar) -> tuple[VodServer, Grammar]:
    server = spawn_transcode(tmp_path, root=long_root)
    return server, Grammar(grammar.kind, server.base_url)


@pytest.mark.slow
@pytest.mark.timeout(300)
@pytest.mark.needs_spawn
@pytest.mark.needs_ffmpeg
def test_ht5_hlsjs_plays_long_720p(chrome: PlayerDriver, long_server) -> None:
    """hls.js plays the 300 s 720p source at ``qh720r0`` (stand-in for real_world_1min.mkv)."""
    server, served = long_server
    outcome = TRANSCODE_CELLS[f"{LONG_FIXTURE}@{LONG_TOKEN}"]
    result = chrome.play_hls(
        _transcode_master(served, LONG_FIXTURE, LONG_TOKEN),
        min_advance=ADVANCE_SECONDS,
        timeout=TRANSCODE_TIMEOUT,
        start_timeout=TRANSCODE_START_TIMEOUT,
    )
    _assert_state(result, f"hls.js+transcode {LONG_FIXTURE}@{LONG_TOKEN}", outcome, True)
    assert result["duration"] and abs(result["duration"] - 300.0) < 1.0, _detail(result)


@pytest.mark.slow
@pytest.mark.timeout(300)
@pytest.mark.needs_spawn
@pytest.mark.needs_ffmpeg
def test_ht6_hlsjs_seeks_to_half_of_the_transcode(chrome: PlayerDriver, long_server) -> None:
    """Seeking a transcoded stream to 50 % (a cold run at segment ~38) resumes playback.

    Mutation: a seek that restarts the encode from 0 and never reaches the
    target, or segments whose timestamps do not line up (a gap at the target).
    """
    server, served = long_server
    result = chrome.play_hls(
        _transcode_master(served, LONG_FIXTURE, LONG_TOKEN),
        min_advance=1.0,
        timeout=TRANSCODE_TIMEOUT,
        start_timeout=TRANSCODE_START_TIMEOUT,
    )
    assert result["played"], f"playback did not start: {_detail(result)}"
    duration = result["duration"]
    assert duration and duration > 250.0, f"unexpected duration {duration!r}"
    target = duration * 0.5
    chrome.seek(target)
    after = chrome.observe(min_advance=1.0, timeout=TRANSCODE_TIMEOUT)
    label = f"transcode seek to 50% ({target:.1f}s)"
    assert after["currentTime"] >= target - 0.1, f"{label}: the seek did not land: {_detail(after)}"
    assert after["played"], f"{label}: playback did not resume: {_detail(after)}"
    assert not after["fatal"], f"{label}: fatal player error: {_detail(after)}"
    assert after["readyState"] >= 3, f"{label}: readyState < 3: {_detail(after)}"
    assert _buffered_covers(after["buffered"], target), f"{label}: target not buffered: {_detail(after)}"
    assert after["maxGap"] <= FRAME_TOLERANCE, f"{label}: buffer gap {after['maxGap']:.3f}s: {_detail(after)}"
