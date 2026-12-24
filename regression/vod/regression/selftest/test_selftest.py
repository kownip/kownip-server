"""RW7: prove the regression suite goes red for every injectable fault.

For each fault in :mod:`regression.selftest.proxy` this module runs a named,
existing suite test through the proxy and requires pytest to exit 1 (tests
failed).  A transparent proxy runs the same tests first and must exit 0, so a
red run is attributable to the fault and not to the proxy itself.

The named tests are ordinary suite tests, run in a subprocess with
``--base-url <proxy> --no-spawn``; this module never imports server internals
beyond the spawn helper the rest of the suite already uses.
"""

from __future__ import annotations

import os
import subprocess
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

import pytest

from regression.harness import contract
from regression.harness.browser_host import BrowserHost
from regression.harness.client import Client
from regression.harness.grammar import Grammar
from regression.harness.server import VodServer
from regression.selftest.proxy import FAULTS, FaultProxy

pytestmark = [pytest.mark.regression, pytest.mark.p1]

REPO_ROOT = Path(__file__).resolve().parents[2]

#: The fault list from plan §6 plus the seven prototype faults.  Pinned here so
#: a registry that silently loses an entry fails this module.
EXPECTED_FAULTS = frozenset(
    {
        # plan §6
        "drop_content_length",
        "truncate_body",
        "shift_content_range",
        "status_200_for_416",
        "swap_segments",
        "flip_ts_payload",
        "rewrite_manifest_url",
        "delay_then_drop",
        "hybrid_body",
        # prototypes
        "drop_last_segment",
        "mpd_duration",
        "strip_codecs",
        "no_endlist",
        "corrupt_ts",
        "truncate_segment",
        "swap_init",
        "drop_audio_rendition",
    }
)

#: fault -> the suite tests that must catch it.  Every assertion in these nodes
#: is an existing assertion in an existing test; nothing was added or relaxed.
TARGETS: dict[str, tuple[str, ...]] = {
    "drop_content_length": (
        "regression/test_a_contract.py::test_a5_content_length_matches_bytes[hls-master]",
    ),
    "truncate_body": (
        "regression/test_a_contract.py::test_a5_content_length_matches_bytes[hls-master]",
    ),
    "shift_content_range": (
        "regression/test_a_contract.py::test_a3_range[hls-master]",
    ),
    "status_200_for_416": (
        "regression/test_a_contract.py::test_a3_range[hls-master]",
    ),
    "swap_segments": (
        "regression/test_c_media.py::test_c4_segment_timeline[avc_aac.mp4-hls]",
    ),
    "flip_ts_payload": (
        "regression/test_c_media.py::test_c2_whole_stream_decode[avc_aac.mp4-hls]",
    ),
    "rewrite_manifest_url": (
        "regression/test_b_manifests.py::test_b4_crawl_every_url[avc_aac.mp4-hls]",
    ),
    "delay_then_drop": (
        "regression/test_a_contract.py::test_a5_content_length_matches_bytes[hls-ts-segment]",
    ),
    "hybrid_body": (
        "regression/test_c_media.py::test_c4_segment_timeline[avc_aac.mp4-hls]",
    ),
    "drop_last_segment": (
        "regression/test_c_media.py::test_c4_packet_counts[avc_aac.mp4-hls]",
    ),
    "mpd_duration": (
        "regression/test_b_manifests.py::test_b3_dash_mpd[avc_aac.mp4-dash]",
    ),
    "strip_codecs": (
        "regression/test_b_manifests.py::test_b1_hls_master[avc_aac.mp4-hls]",
    ),
    "no_endlist": (
        "regression/test_b_manifests.py::test_b2_hls_media_playlist[avc_aac.mp4-hls]",
    ),
    "corrupt_ts": (
        "regression/test_c_media.py::test_c2_whole_stream_decode[avc_aac.mp4-hls]",
    ),
    "truncate_segment": (
        "regression/test_c_media.py::test_c4_packet_counts[avc_aac.mp4-hls]",
    ),
    "swap_init": (
        "regression/test_c_media.py::test_c1_segments_parse[avc_aac.mp4-hlsfmp4]",
    ),
    "drop_audio_rendition": (
        "regression/test_c_media.py::test_c4_packet_counts[avc_aac.mp4-dash]",
    ),
}

#: Extra transparency checks: HEAD parity, Range/conditional framing and the
#: pinned header set, all of which the proxy must not perturb.
TRANSPARENCY_ONLY = (
    "regression/test_a_contract.py::test_a2_head_matches_get[hls-master]",
    "regression/test_a_contract.py::test_a3_range[hls-ts-segment]",
    "regression/test_a_contract.py::test_a5_content_length_matches_bytes[hls-ts-segment]",
    "regression/test_a_contract.py::test_a10_headers_pinned",
)

ALL_TARGETS: tuple[str, ...] = tuple(
    dict.fromkeys([*TRANSPARENCY_ONLY, *(node for nodes in TARGETS.values() for node in nodes)])
)


# ---------------------------------------------------------------------------
# Registry checks
# ---------------------------------------------------------------------------


def test_registry_covers_the_plan_and_the_prototype() -> None:
    assert set(FAULTS) == EXPECTED_FAULTS, (
        f"registry mismatch: missing {sorted(EXPECTED_FAULTS - set(FAULTS))}, "
        f"unexpected {sorted(set(FAULTS) - EXPECTED_FAULTS)}"
    )


def test_every_fault_has_a_named_existing_test() -> None:
    assert set(TARGETS) == set(FAULTS)
    for name, nodes in TARGETS.items():
        assert nodes, f"fault {name!r} has no target test"
        for node in nodes:
            path, _, test_id = node.partition("::")
            assert (REPO_ROOT / path).is_file(), f"{name}: {path} does not exist"
            assert test_id, f"{name}: {node!r} is not a test node id"


# ---------------------------------------------------------------------------
# Running the child suite
# ---------------------------------------------------------------------------


def _child_environment() -> dict[str, str]:
    """Inherit the environment but detach the child from this pytest run."""
    env = dict(os.environ)
    for name in ("PYTEST_ADDOPTS", "PYTEST_CURRENT_TEST", "PYTEST_PLUGINS", "PYTEST_XDIST_WORKER"):
        env.pop(name, None)
    return env


def _run_through_proxy(
    proxy: FaultProxy,
    node_ids: tuple[str, ...],
    *,
    corpus_dir: Path,
    grammar: str,
) -> subprocess.CompletedProcess[str]:
    command = [
        sys.executable,
        "-m",
        "pytest",
        *node_ids,
        "--base-url",
        proxy.base_url,
        "--no-spawn",
        "--corpus",
        str(corpus_dir),
        "--grammar",
        grammar,
        "-q",
        "-p",
        "no:cacheprovider",
        "--timeout=180",
    ]
    return subprocess.run(
        command,
        cwd=REPO_ROOT,
        env=_child_environment(),
        capture_output=True,
        text=True,
        timeout=300,
    )


def _tail(completed: subprocess.CompletedProcess[str], limit: int = 5000) -> str:
    combined = f"{completed.stdout}\n{completed.stderr}".strip()
    return combined[-limit:] if len(combined) > limit else combined


# ---------------------------------------------------------------------------
# Transparent proxy
# ---------------------------------------------------------------------------


@pytest.mark.needs_spawn
@pytest.mark.needs_ffmpeg
def test_transparent_proxy_passes_the_named_tests(vod_server: VodServer, request: pytest.FixtureRequest) -> None:
    """No fault: every test used by this module must still pass through the proxy."""
    grammar = request.config.getoption("--grammar")
    with FaultProxy(vod_server.base_url) as proxy:
        completed = _run_through_proxy(
            proxy, ALL_TARGETS, corpus_dir=vod_server.root, grammar=grammar
        )
    assert completed.returncode == 0, (
        "the transparent proxy changed the outcome; "
        f"pytest exited {completed.returncode}\n{_tail(completed)}"
    )


@pytest.mark.needs_spawn
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fault", sorted(TARGETS), ids=sorted(TARGETS))
def test_fault_turns_a_named_test_red(
    fault: str, vod_server: VodServer, request: pytest.FixtureRequest
) -> None:
    """Each injected fault must be caught by its named test(s)."""
    grammar = request.config.getoption("--grammar")
    with FaultProxy(vod_server.base_url, fault) as proxy:
        completed = _run_through_proxy(
            proxy, TARGETS[fault], corpus_dir=vod_server.root, grammar=grammar
        )
    assert completed.returncode == 1, (
        f"fault {fault!r} was NOT caught by {TARGETS[fault]}: "
        f"pytest exited {completed.returncode}\n{_tail(completed)}"
    )
    assert "no tests ran" not in completed.stdout, (
        f"fault {fault!r}: the named test never ran\n{_tail(completed)}"
    )
    assert "failed" in completed.stdout or "error" in completed.stdout, (
        f"fault {fault!r}: pytest exit 1 but no failing test was reported\n{_tail(completed)}"
    )


# ---------------------------------------------------------------------------
# Proxy mechanics, independent of vod (HEAD/Range/unknown headers/streaming)
# ---------------------------------------------------------------------------


class _EchoHandler(BaseHTTPRequestHandler):
    """A tiny upstream that echoes an unknown header and honours Range/HEAD."""

    protocol_version = "HTTP/1.1"

    def log_message(self, format: str, *args) -> None:
        pass

    def do_GET(self) -> None:
        self._serve("GET")

    def do_HEAD(self) -> None:
        self._serve("HEAD")

    def _serve(self, method: str) -> None:
        body = b"0123456789abcdefghij" * 32
        seen = self.headers.get("X-Selftest-Request")
        if seen is not None:
            self.server.seen.append(seen)
        status = 200
        extra: list[tuple[str, str]] = []
        ranged = self.headers.get("Range")
        if ranged and ranged.startswith("bytes="):
            total = len(body)
            first, _, last = ranged[len("bytes=") :].partition("-")
            start = int(first)
            end = int(last) if last else total - 1
            body = body[start : end + 1]
            status = 206
            extra.append(("Content-Range", f"bytes {start}-{end}/{total}"))
        self.send_response(status)
        self.send_header("Content-Type", "application/octet-stream")
        self.send_header("X-Upstream-Header", "kept")
        for name, value in extra:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if method != "HEAD":
            self.wfile.write(body)


class _EchoServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self) -> None:
        self.seen: list[str] = []
        super().__init__(("127.0.0.1", 0), _EchoHandler)


def test_proxy_passes_head_range_and_unknown_headers() -> None:
    """Transparent mode: HEAD, Range and headers in both directions survive."""
    upstream = _EchoServer()
    thread = threading.Thread(target=upstream.serve_forever, daemon=True)
    thread.start()
    try:
        upstream_url = f"http://127.0.0.1:{upstream.server_address[1]}"
        with FaultProxy(upstream_url) as proxy, Client(proxy.base_url) as client:
            ranged = client.get(
                "/file.bin",
                headers={"Range": "bytes=10-19", "X-Selftest-Request": "token-1"},
            )
            assert ranged.status == 206, ranged.curl()
            assert ranged.header("x-upstream-header") == "kept", ranged.curl()
            assert ranged.header("content-range") == "bytes 10-19/640", ranged.curl()
            assert ranged.body == b"abcdefghij", ranged.curl()

            full = client.get("/file.bin")
            assert full.status == 200 and len(full.body) == 640, full.curl()

            head = client.head("/file.bin")
            assert head.status == 200, head.curl()
            assert head.body == b"", "HEAD returned a body through the proxy"
            assert head.header("content-length") == str(len(full.body)), head.curl()
        assert upstream.seen == ["token-1"], (
            f"the proxy did not forward the unknown request header: {upstream.seen}"
        )
    finally:
        upstream.shutdown()
        upstream.server_close()
        thread.join(timeout=5)


# ---------------------------------------------------------------------------
# Group H (real-client playback): prove H1 turns red on bad bytes and bad auth
# ---------------------------------------------------------------------------
#
# These three checks are the group-H analogue of the named-test runs above:
# a real browser must notice a fault that a parser or an exit code would wave
# through.  Each one costs well under 30 s, so they live here rather than in
# the report:
#
# * corrupt_ts  -- flips bytes in a TS packet's PES header of every segment;
# * swap_init   -- rewrites avc1 -> hvc1 in the fMP4 init, so the init and the
#                  media disagree;
# * auth        -- a same-origin page (the harness is fulfilled by the browser
#                  under vod's own origin) sends a wrong bearer token, and a
#                  valid token is the positive control.


@pytest.fixture(scope="module")
def browser_host() -> BrowserHost:
    """A page origin for H1 checks (a different port than any vod)."""
    host = BrowserHost().start()
    try:
        yield host
    finally:
        host.close()


@pytest.fixture(scope="module")
def browser(browser_host: BrowserHost):
    """One headless Chrome page; skip the H1 checks without it."""
    from regression.browser.driver import BrowserUnavailable, PlayerDriver

    try:
        driver = PlayerDriver(browser_host.page_url)
    except BrowserUnavailable as exc:
        pytest.skip(f"real-client playback unavailable: {exc}")
    try:
        yield driver
    finally:
        driver.close()


def _playback_detail(result: dict) -> str:
    fatal = [entry.get("details") for entry in result.get("fatal") or []]
    return (
        f"played={result.get('played')} advance={result.get('advance', 0):.2f}s "
        f"readyState={result.get('readyState')} buffered={result.get('buffered')} "
        f"fatal={fatal} error={result.get('error')} "
        f"startError={result.get('startError')!r} attempts={result.get('attempt_log')}"
    )


def _grammar_for(base_url: str, request: pytest.FixtureRequest) -> Grammar:
    return Grammar(request.config.getoption("--grammar"), base_url)


def _spawn_with_token(
    binary: Path | None, root: Path, token: str, *, timeout: float = 20.0
) -> contract.VodProcess:
    """Spawn vod in token mode and wait until an authenticated request answers 200."""
    assert binary is not None, "spawn mode needs a built binary"
    proc = contract.VodProcess(binary, root, ready_path=None, extra_args=("-auth-token", token))
    deadline = time.monotonic() + timeout
    try:
        while time.monotonic() < deadline:
            if proc.proc.poll() is not None:
                raise AssertionError(
                    f"vod exited with {proc.proc.returncode} before becoming ready\n"
                    f"stderr:\n{proc.stderr_text()}"
                )
            try:
                with Client(
                    proc.base_url, timeout=2.0,
                    headers={"Authorization": f"Bearer {token}"},
                ) as http:
                    if http.get("/hls/avc_aac.mp4/master.m3u8").status == 200:
                        return proc
            except Exception:
                pass
            time.sleep(0.05)
        raise AssertionError(
            f"vod did not serve an authenticated manifest within {timeout:g}s\n"
            f"stderr:\n{proc.stderr_text()}"
        )
    except BaseException:
        proc.close()
        raise


@pytest.mark.needs_browser
def test_h1_plays_through_the_transparent_proxy(
    browser, vod_server: VodServer, request: pytest.FixtureRequest
) -> None:
    """Control for the two fault checks: the same player, the same URLs, no fault.

    A red fault run only proves something if the transparent run is green.
    """
    with FaultProxy(vod_server.base_url) as proxy:
        grammar = _grammar_for(proxy.base_url, request)
        result = browser.play_hls(
            grammar.manifest("hls", "avc_aac.mp4"), min_advance=3.0, timeout=20.0
        )
    assert result["played"], f"H1 does not play through a transparent proxy: {_playback_detail(result)}"


@pytest.mark.needs_browser
def test_h1_turns_red_on_a_corrupt_ts_segment(
    browser, vod_server: VodServer, request: pytest.FixtureRequest
) -> None:
    """``corrupt_ts`` must stop H1: Chrome decodes the damaged PES headers as an error.

    Measured behaviour: hls.js reports ``bufferAppendingError`` followed by
    fatal ``mediaSourceRequiresReset``; the element carries
    ``MEDIA_ERR_DECODE`` and the clock never leaves 0.
    """
    with FaultProxy(vod_server.base_url, "corrupt_ts") as proxy:
        grammar = _grammar_for(proxy.base_url, request)
        result = browser.play_hls(
            grammar.manifest("hls", "avc_aac.mp4"), min_advance=5.0, timeout=15.0
        )
    assert not result["played"], (
        f"H1 did not notice the corrupt TS segment: {_playback_detail(result)}"
    )


@pytest.mark.needs_browser
def test_h1_turns_red_on_a_swapped_init_segment(
    browser, vod_server: VodServer, request: pytest.FixtureRequest
) -> None:
    """``swap_init`` must stop H1: an HEVC init cannot describe AVC fragments.

    Measured behaviour: hls.js fails with ``bufferAddCodecError`` (the MSE
    source buffer rejects the declared codec) and ``bufferAppendError``; the
    clock never advances.
    """
    with FaultProxy(vod_server.base_url, "swap_init") as proxy:
        grammar = _grammar_for(proxy.base_url, request)
        result = browser.play_hls(
            grammar.manifest("hlsfmp4", "avc_aac.mp4"), min_advance=5.0, timeout=15.0
        )
    assert not result["played"], (
        f"H1 did not notice the swapped init segment: {_playback_detail(result)}"
    )


@pytest.mark.needs_browser
@pytest.mark.parametrize(
    ("proto", "fixture"),
    [("hls", "avc_aac_2audio.mp4"), ("dash", "avc_aac.mp4")],
)
def test_h1_h2_notice_a_dropped_audio_rendition(
    browser, vod_server: VodServer, request: pytest.FixtureRequest, proto: str, fixture: str
) -> None:
    """``drop_audio_rendition`` leaves a stream that plays but is silent.

    The clock advances and nothing is fatal, so only the decoded-audio counter
    separates it from a good play: the measured state must be ``video-only``
    under the fault and ``plays`` without it (the control).
    """
    from regression.test_h_playback import _measured_state

    def run(fault: str | None) -> dict:
        with FaultProxy(vod_server.base_url, fault) as proxy:
            grammar = _grammar_for(proxy.base_url, request)
            url = grammar.manifest(proto, fixture)
            play = browser.play_hls if proto == "hls" else browser.play_dash
            return play(url, min_advance=4.0, timeout=25.0)

    control = run(None)
    assert _measured_state(control, True) == "plays", (
        f"control run did not play with audio: {_playback_detail(control)} "
        f"audio={control.get('audioDecodedBytes')}"
    )
    faulty = run("drop_audio_rendition")
    assert _measured_state(faulty, True) == "video-only", (
        f"the dropped audio went unnoticed: {_playback_detail(faulty)} "
        f"audio={faulty.get('audioDecodedBytes')}"
    )


@pytest.mark.needs_spawn
@pytest.mark.needs_browser
def test_h1_turns_red_on_wrong_authorization(
    browser_host: BrowserHost, vod_server: VodServer, request: pytest.FixtureRequest
) -> None:
    """A wrong bearer token must stop H1, and a valid one must play.

    The page is fulfilled by the browser *under vod's origin* (``same_origin_base``)
    on purpose: a cross-origin player cannot send ``Authorization`` at all
    (the header forces a CORS preflight, and vod answers OPTIONS 405), so a
    cross-origin failure would say nothing about the authorizer.  Same-origin,
    the only difference between the green and red runs is the token value.

    Measured behaviour: hls.js hits fatal ``networkError/manifestLoadError``
    for both 401 (no header) and 403 (wrong token) and never starts.
    """
    token = "s3cret"
    proc = _spawn_with_token(vod_server.binary_path, vod_server.root, token)
    try:
        from regression.browser.driver import PlayerDriver

        with PlayerDriver(browser_host.page_url, same_origin_base=proc.base_url) as player:
            url = f"{proc.base_url}/hls/avc_aac.mp4/master.m3u8"
            player.set_extra_http_headers({"Authorization": f"Bearer {token}"})
            good = player.play_hls(url, min_advance=2.0, timeout=20.0)
            assert good["played"], (
                "the positive control (valid token, same origin) did not play, so a red "
                f"run cannot be attributed to the authorizer: {_playback_detail(good)}"
            )

            player.set_extra_http_headers({"Authorization": "Bearer wrong-token"})
            bad = player.play_hls(url, min_advance=2.0, timeout=10.0)
            assert not bad["played"], (
                f"H1 played with a wrong Authorization header: {_playback_detail(bad)}"
            )
    finally:
        proc.close()
