"""Group R -- Chrome and Safari report the same position for the same frame (Lounge L2).

Members of a synchronized room may use different browsers. If Chrome (hls.js)
and Safari (native HLS) place one frame at different player times, they sit at
a fixed offset. ``browser/timeline.html`` seeks to a few targets and records,
for ~25 consecutive presented frames each, the ``requestVideoFrameCallback``
``mediaTime`` (``currentTime`` where rVFC is missing; the row says so) and the
frame index read from the pixels (the code ``harness.timeline`` paints).

vod starts every presentation at the first video frame, so the server-side
player time of a frame is its PTS minus the first video PTS of segment 0
(``test_r_timeline``). Per fixture and rendition (remux, ``qh720r4000``):

* Safari (native HLS) maps a frame to ``PTS - first video PTS``: its raw
  ``mediaTime`` equals the server time within 40 ms;
* hls.js maps a frame to ``PTS - min(first audio PTS, first video DTS)``, which
  is the server time plus how far the video's first PTS is after that point:
  the first video packet's PTS-DTS delay on B-frame video (a remux), the AAC
  priming frame (1024/48000 s) before the video in a transcode. The page reads
  that offset the way kow does (``apps/app/src/player/timelineOffset.ts``): the
  playlist start of a fragment minus the time hls.js gave its first video
  frame. Chrome's ``mediaTime`` plus it equals the server time within 40 ms,
  and on a remux it must equal minus the PTS-DTS delay (ffprobe, segment 0);
* a transcode has no B-frames, so that delay is 0 (checked);
* for every frame index both engines saw, the corrected Chrome time and
  Safari's differ by at most 40 ms, transcodes included.

Chrome is the installed Chrome driven by Playwright with the vendored hls.js.
The Safari half is off unless ``--safari`` is given: it takes over the Safari of
the machine. It is driven through ``safaridriver`` over the W3C WebDriver
protocol (plain httpx, no extra dependency) and needs ``safaridriver --enable``
once; if Safari cannot be automated that half skips with the reason.
"""

from __future__ import annotations

import json
import shutil
import statistics
import sys
import time

import httpx
import pytest

from regression.browser.driver import LAUNCH_ARGS, BrowserUnavailable, _acquire_playwright, _release_playwright
from regression.harness import timeline
from regression.harness.browser_host import BrowserHost
from regression.harness.client import Client
from regression.harness.grammar import Grammar
from regression.test_r_timeline import _origin_and_frames, _rel

pytestmark = [pytest.mark.regression, pytest.mark.needs_spawn, pytest.mark.needs_ffmpeg, pytest.mark.needs_browser,
              pytest.mark.browser, pytest.mark.slow, pytest.mark.timeout(900)]

TOLERANCE = 0.040
FIXTURES = ("zero_start.mp4", "bframes.mp4", "nonzero_start.mp4", "editlist.mp4")
RENDITIONS = (("remux", None), ("qh720r4000", "qh720r4000"))
TARGETS = [1.0, 3.5, 5.2]
SKIP, COUNT = 3, 25
PAGE_PATH = "/timeline.html"


@pytest.fixture(scope="module")
def timeline_root(tmp_path_factory, corpus):
    root = tmp_path_factory.mktemp("timeline-browsers-root")
    shutil.copyfile(corpus["avc_aac.mp4"], root / "avc_aac.mp4")
    timeline.make_timeline_fixtures(root)
    return root


@pytest.fixture(scope="module")
def host():
    h = BrowserHost().start()
    try:
        yield h
    finally:
        h.close()


class ChromeEngine:
    name = "chrome (hls.js)"
    mode = "hls"

    def __init__(self, page_url: str):
        self._pw = _acquire_playwright()
        try:
            self._browser = self._pw.chromium.launch(channel="chrome", headless=True, args=list(LAUNCH_ARGS))
        except Exception as exc:
            _release_playwright()
            raise BrowserUnavailable(f"cannot launch Chrome via Playwright: {str(exc).splitlines()[0]}") from exc
        self._page = self._browser.new_page()
        self._page.goto(page_url, wait_until="load")
        self.version = self._browser.version

    def run(self, opts: dict) -> dict:
        return self._page.evaluate("(o) => window.tlRun(o)", opts)

    def close(self) -> None:
        try:
            self._browser.close()
        finally:
            _release_playwright()


class SafariEngine:
    name = "safari (native)"
    mode = "native"

    def __init__(self, page_url: str):
        import subprocess
        import socket

        if sys.platform != "darwin":
            raise BrowserUnavailable("Safari is macOS only")
        exe = shutil.which("safaridriver")
        if exe is None:
            raise BrowserUnavailable("safaridriver is not on PATH")
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        self._proc = subprocess.Popen([exe, "-p", str(port)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self._http = httpx.Client(base_url=f"http://127.0.0.1:{port}", timeout=300.0)
        try:
            for _ in range(50):
                try:
                    self._http.get("/status")
                    break
                except httpx.TransportError:
                    time.sleep(0.1)
            r = self._http.post("/session", json={"capabilities": {"alwaysMatch": {"browserName": "safari"}}})
            value = r.json().get("value", {})
            if r.status_code != 200 or "sessionId" not in value:
                raise BrowserUnavailable(
                    "safaridriver cannot start a Safari session (run `safaridriver --enable` once; Safari > Develop > "
                    f"Allow Remote Automation): {value.get('message', r.text)[:200]}"
                )
            self._sid = value["sessionId"]
            self.version = value.get("capabilities", {}).get("browserVersion", "?")
            self._cmd("timeouts", {"script": 600_000, "pageLoad": 60_000})
            self._cmd("url", {"url": page_url})
            self._front()
        except BaseException:
            self.close()
            raise

    def _front(self) -> None:
        """Bring Safari's automation window to the front: a hidden window presents no frames (rVFC goes quiet)."""
        import subprocess

        try:
            self._cmd("window/maximize", {})
        except AssertionError:
            pass
        subprocess.run(["osascript", "-e", 'tell application "Safari" to activate'], capture_output=True, timeout=15)
        time.sleep(1.0)

    def _cmd(self, path: str, body: dict) -> object:
        r = self._http.post(f"/session/{self._sid}/{path}", json=body)
        assert r.status_code == 200, f"safaridriver {path}: {r.text[:300]}"
        return r.json()["value"]

    def run(self, opts: dict) -> dict:
        script = ("var cb = arguments[arguments.length - 1]; window.tlRun(arguments[0]).then(cb, function (e) "
                  "{ cb({error: String(e)}); });")
        return self._cmd("execute/async", {"script": script, "args": [opts]})

    def close(self) -> None:
        try:
            sid = getattr(self, "_sid", None)
            if sid:
                self._http.delete(f"/session/{sid}")
        except Exception:
            pass
        self._http.close()
        self._proc.terminate()
        try:
            self._proc.wait(10)
        except Exception:
            self._proc.kill()


@pytest.fixture(scope="module")
def engines(host, request):
    """name -> engine, or name -> skip reason when it cannot start."""
    page_url = host.base_url + PAGE_PATH
    made, out = [], {}
    classes = [ChromeEngine]
    if request.config.getoption("--safari"):
        classes.append(SafariEngine)
    else:
        out[SafariEngine.name] = "off (pass --safari)"
    for cls in classes:
        try:
            e = cls(page_url)
            made.append(e)
            out[cls.name] = e
        except BrowserUnavailable as exc:
            out[cls.name] = str(exc)
    try:
        yield out
    finally:
        for e in made:
            e.close()


def _times(result: dict) -> tuple[dict[int, float], bool]:
    """frame index -> time (mediaTime, else currentTime) from the first run that saw it; and 'used rVFC'.

    A frame shown twice in a row is paired on its last copy."""
    out: dict[int, float] = {}
    rvfc = bool(result.get("hasRvfc"))
    for run in result["runs"]:
        seen: dict[int, float] = {}
        previous = None
        for f in run["frames"]:
            t = (f["mediaTime"] if f["mediaTime"] is not None else f["currentTime"]) + run.get("hlsOffset", 0.0)
            if f["idx"] == previous or f["idx"] not in seen:
                seen[f["idx"]] = t
            previous = f["idx"]
        for idx, t in seen.items():
            out.setdefault(idx, t)
    return out, rvfc


@pytest.mark.parametrize("fixture", FIXTURES)
def test_r2_chrome_and_safari_agree_on_frame_time(fixture, spawn_transcode, grammar, timeline_root, host, engines,
                                                   tmp_path) -> None:
    """A frame has one player time in Chrome (hls.js), Safari (native) and the server timeline, within 40 ms."""
    chrome = engines[ChromeEngine.name]
    if isinstance(chrome, str):
        pytest.skip(f"Chrome unavailable: {chrome}")
    safari = engines[SafariEngine.name]
    server = spawn_transcode(tmp_path, root=timeline_root)
    g = Grammar(grammar.kind, server.base_url)

    rows, failures, notes, errors = [], [], [], []
    with Client(server.base_url, timeout=300.0) as http:
        for label, token in RENDITIONS:
            url = g.manifest("hls", fixture) if token is None else g.url("hls", fixture, f"master-v1-a1-{token}.m3u8")
            _, origin, fr, _, _, delay = _origin_and_frames(http, url, tmp_path)
            if token is not None and abs(delay) > 0.001:
                failures.append(f"{label}: a transcode has a decode delay of {delay:.3f} s (B-frames)")
            expected = _rel(fr, origin)
            per_engine: dict[str, dict[int, float]] = {}
            for name, eng in (("chrome", chrome), ("safari", safari)):
                if isinstance(eng, str):
                    continue
                res = eng.run({"mode": eng.mode, "url": url, "targets": TARGETS, "skip": SKIP, "count": COUNT})
                if "error" in res:
                    errors.append(f"{label} {name}: " + json.dumps({k: v for k, v in res.items() if k != "runs"}))
                    failures.append(f"{label} {name} did not play")
                    continue
                times, rvfc = _times(res)
                if not rvfc:
                    notes.append(f"{name}: no requestVideoFrameCallback, used currentTime")
                if len(times) < COUNT:  # frames a browser skips are not seen; 25 distinct ones are enough
                    failures.append(f"{label} {name}: only {len(times)} distinct frames")
                    continue
                per_engine[name] = times
                bad_idx = [i for i in times if i not in expected]
                if bad_idx:
                    failures.append(f"{label} {name}: frame indices {bad_idx[:5]} are not in the stream")
                    continue
                d = [times[i] - expected[i] for i in times]
                offset = res["runs"][0].get("hlsOffset", 0.0)
                if name == "chrome" and token is None and abs(offset + delay) > 0.001:
                    failures.append(f"{label}: hls.js offset {offset:.4f} s is not minus the PTS-DTS delay {delay:.4f} s")
                rows.append([fixture, label, name, len(times), res["base"] + offset, d, None, offset])
                if max(abs(x) for x in d) > TOLERANCE:
                    failures.append(f"{label} {name} vs server timeline")
            if "chrome" in per_engine and "safari" in per_engine:
                c, s = per_engine["chrome"], per_engine["safari"]
                common = sorted(set(c) & set(s))
                if len(common) < 10:
                    failures.append(f"{label}: only {len(common)} frames seen by both engines")
                    continue
                dd = [c[i] - s[i] for i in common]
                for r in rows[-2:]:
                    r[6] = (len(common), dd)
                if max(abs(x) for x in dd) > TOLERANCE:
                    failures.append(f"{label} chrome vs safari")

    head = (f"{'fixture':<19}{'rendition':<12}{'engine':<8}{'frames':>7}{'base':>8}{'vs other: n':>12}"
            f"{'median':>9}{'max':>8}{'vs server median':>18}{'max':>8}{'offset':>8}")
    lines = [f"\n== {fixture}: chrome {getattr(chrome, 'version', '?')} hls.js 1.7.3 vs "
             f"{'safari ' + safari.version if not isinstance(safari, str) else 'safari SKIPPED'} ==", head]
    for fx, label, name, n, base, d, other, dl in rows:
        if other:
            oc, od = other
            o = f"{oc:>12}{statistics.median(od) * (1 if name == 'chrome' else -1):>9.4f}{max(abs(x) for x in od):>8.4f}"
        else:
            o = f"{'-':>12}{'-':>9}{'-':>8}"
        lines.append(f"{fx:<19}{label:<12}{name:<8}{n:>7}{base:>8.3f}{o}{statistics.median(d):>18.4f}"
                     f"{max(abs(x) for x in d):>8.4f}{dl:>8.3f}")
    if isinstance(safari, str):
        lines.append(f"Safari skipped: {safari}")
    lines += notes + [f"ERROR {e}" for e in errors]
    print("\n".join(lines))
    assert not failures, f"{fixture}: position differs beyond {TOLERANCE * 1000:.0f} ms for {failures}"
