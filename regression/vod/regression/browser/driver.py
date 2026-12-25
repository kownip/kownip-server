"""Playwright driver for the group-H real-client playback tests.

Chrome (the installed one, ``channel="chrome"``: Playwright's bundled Chromium
has no H.264/AAC) loads :mod:`regression.browser.page` from
:class:`regression.harness.browser_host.BrowserHost` -- a different origin than
vod -- and this module turns the page's ``window.vodTest`` API into ordinary
Python calls that return plain dicts.

Two layers are deliberate:

* the page owns the players (hls.js, dash.js, the native ``<video>`` element)
  and records every player error event with its details;
* the driver owns waiting, sampling and classification, so a test asserts on a
  dict instead of sleeping on the browser.

A result dict is always JSON-shaped (no browser handles), so a failure message
can print it.  ``play_*`` classifies a run as *played* when the media clock
advanced by the requested amount, no fatal player error occurred and the
element reached ``HAVE_FUTURE_DATA`` (readyState >= 3) -- the group-H
definition of "this client plays this fixture".
"""

from __future__ import annotations

import threading
import time
from typing import Any
from urllib.parse import urlsplit

from regression.harness.browser_host import PAGE_ROOT

SAMPLE_INTERVAL = 0.2

#: Path prefix under which the same-origin mode mounts the harness page.
HARNESS_PREFIX = "/__browser_harness/"

#: Chrome flags that keep headless playback honest: muted autoplay needs no
#: gesture, and a timer-throttled background renderer would fake a stall.
LAUNCH_ARGS = (
    "--autoplay-policy=no-user-gesture-required",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
    "--mute-audio",
)


class BrowserUnavailable(RuntimeError):
    """No usable Playwright/Chrome on this machine (tests skip, never fail)."""


class PlayerError(RuntimeError):
    """The page could not start or answer a player call."""


def _sync_playwright():
    try:
        from playwright.sync_api import sync_playwright
    except ImportError as exc:  # pragma: no cover - environment dependent
        raise BrowserUnavailable(
            "playwright is not installed; run `uv sync --extra browser` "
            f"({exc})"
        ) from exc
    return sync_playwright


def _first_line(exc: BaseException) -> str:
    text = str(exc).strip().splitlines()
    return text[0] if text else type(exc).__name__


# One Playwright connection per process, ref-counted.  The sync API refuses a
# second ``sync_playwright().start()`` while the first driver is still alive
# (Playwright is a greenlet-based loop), and the suite legitimately runs
# Chrome and WebKit drivers side by side; sharing the connection is the
# supported way to do that.
_PLAYWRIGHT_LOCK = threading.Lock()
_PLAYWRIGHT = None
_PLAYWRIGHT_USERS = 0


def _acquire_playwright():
    global _PLAYWRIGHT, _PLAYWRIGHT_USERS
    with _PLAYWRIGHT_LOCK:
        if _PLAYWRIGHT is None:
            sync_playwright = _sync_playwright()
            try:
                _PLAYWRIGHT = sync_playwright().start()
            except Exception as exc:
                raise BrowserUnavailable(f"cannot start Playwright: {_first_line(exc)}") from exc
        _PLAYWRIGHT_USERS += 1
        return _PLAYWRIGHT


def _release_playwright() -> None:
    global _PLAYWRIGHT, _PLAYWRIGHT_USERS
    with _PLAYWRIGHT_LOCK:
        if _PLAYWRIGHT_USERS > 0:
            _PLAYWRIGHT_USERS -= 1
        if _PLAYWRIGHT_USERS == 0 and _PLAYWRIGHT is not None:
            try:
                _PLAYWRIGHT.stop()
            except Exception:
                pass
            _PLAYWRIGHT = None


class PlayerDriver:
    """One browser page (Chrome or WebKit) that can start a player many times.

    Guarantees: construction either raises :class:`BrowserUnavailable` with a
    readable reason or returns a driver whose page has loaded the harness;
    every ``play_*`` call leaves the page in a defined state (players
    destroyed, media element cleared) before it starts the next player;
    :meth:`close` closes the browser and releases the shared Playwright
    connection (the last driver stops it).
    """

    def __init__(
        self,
        page_url: str,
        *,
        engine: str = "chrome",
        same_origin_base: str | None = None,
        headless: bool = True,
        launch_timeout_ms: int = 60_000,
        page_timeout_ms: int = 30_000,
    ):
        self.page_url = page_url
        self.engine = engine
        self._playwright = None
        self._holds_playwright = False
        self._browser = None
        self._context = None
        self._page = None

        if engine not in ("chrome", "webkit"):
            raise ValueError(f"unknown browser engine {engine!r}; expected 'chrome' or 'webkit'")
        self._playwright = _acquire_playwright()
        self._holds_playwright = True
        try:
            if engine == "chrome":
                self._browser = self._playwright.chromium.launch(
                    channel="chrome", headless=headless, args=list(LAUNCH_ARGS),
                    timeout=launch_timeout_ms,
                )
            else:
                self._browser = self._playwright.webkit.launch(
                    headless=headless, timeout=launch_timeout_ms
                )
        except Exception as exc:  # playwright.Error, OSError, missing browser
            self.close()
            raise BrowserUnavailable(
                f"cannot launch {engine} via Playwright: {_first_line(exc)}"
            ) from exc
        try:
            self._context = self._browser.new_context()
            if same_origin_base is not None:
                # Same-origin mode: the harness is fulfilled by the browser
                # itself under the media server's origin, so no request for it
                # reaches vod and no CORS rule applies to the player's own
                # requests.  Used to test the authorizer, which a cross-origin
                # page cannot reach (Authorization forces a preflight).
                self._context.route(
                    f"**{HARNESS_PREFIX}**", self._fulfil_harness
                )
                self.page_url = same_origin_base.rstrip("/") + HARNESS_PREFIX + "page.html"
            self._page = self._context.new_page()
            self._page.set_default_timeout(page_timeout_ms)
            self._page.goto(self.page_url, wait_until="load", timeout=page_timeout_ms)
            self._page.wait_for_function(
                "() => window.vodTest && window.vodTest.ready === true",
                timeout=page_timeout_ms,
            )
        except Exception as exc:
            self.close()
            raise BrowserUnavailable(
                f"cannot load the player harness from {self.page_url}: {_first_line(exc)}"
            ) from exc

    def _fulfil_harness(self, route, request) -> None:
        """Serve page.html and its vendor scripts from the local browser dir."""
        path = urlsplit(request.url).path
        relative = path.split(HARNESS_PREFIX, 1)[-1]
        candidate = (PAGE_ROOT / relative).resolve()
        if ".." in relative or not candidate.is_relative_to(PAGE_ROOT) or not candidate.is_file():
            route.fulfill(status=404, content_type="text/plain", body=b"harness: not found\n")
            return
        content_type = (
            "text/html; charset=utf-8"
            if candidate.suffix == ".html"
            else "text/javascript; charset=utf-8"
        )
        route.fulfill(status=200, content_type=content_type, body=candidate.read_bytes())

    # -- environment --------------------------------------------------------

    @property
    def browser_version(self) -> str:
        assert self._browser is not None
        return self._browser.version

    def environment(self) -> dict[str, Any]:
        """Page-side environment: UA, MediaSource presence, player versions."""
        return self._evaluate("environment", None)

    def codec_support(self, mime_types: list[str]) -> dict[str, bool]:
        """``MediaSource.isTypeSupported`` for each MIME type, in this Chrome."""
        return self._evaluate("codecSupport", list(mime_types))

    # -- player calls -------------------------------------------------------

    def play_hls(self, url: str, **kwargs: Any) -> dict[str, Any]:
        return self.play("hls", url, **kwargs)

    def play_dash(self, url: str, **kwargs: Any) -> dict[str, Any]:
        return self.play("dash", url, **kwargs)

    def play_native(self, url: str, **kwargs: Any) -> dict[str, Any]:
        return self.play("native", url, **kwargs)

    def play(
        self,
        kind: str,
        url: str,
        *,
        min_advance: float = 5.0,
        timeout: float = 25.0,
        start_timeout: float = 20.0,
        retries: int = 1,
        clamp_to_duration: float = 0.5,
    ) -> dict[str, Any]:
        """Start ``kind`` on ``url`` and watch until it advances ``min_advance``.

        Retries once (a fresh player on a cleared element) on a failed attempt,
        because a browser test is timing-sensitive by nature; the returned dict
        says how many attempts it took and what each observed.

        ``clamp_to_duration`` lowers the target for fixtures shorter than the
        requested advance (``tiny_3s.mp4``), so the same call still classifies
        them: the target is ``min(min_advance, duration - clamp_to_duration)``.
        """
        attempt_log: list[dict[str, Any]] = []
        result: dict[str, Any] = {}
        for attempt in range(retries + 1):
            start_error = None
            try:
                self._page.evaluate(
                    "(arg) => window.vodTest.start(arg.kind, arg.url, arg.opts)",
                    {"kind": kind, "url": url, "opts": {"timeout": int(start_timeout * 1000)}},
                )
            except Exception as exc:  # rejected promise inside the page
                start_error = _first_line(exc)

            if start_error is not None:
                result = self._empty_result(kind, url)
                result["startError"] = start_error
            else:
                result = self._watch(
                    kind, url, min_advance, timeout, clamp_to_duration
                )
                result["startError"] = None

            attempt_log.append(
                {
                    "advance": round(result.get("advance", 0.0), 3),
                    "currentTime": round(result.get("currentTime", 0.0), 3),
                    "readyState": result.get("readyState"),
                    "fatal": len(result.get("fatal", [])),
                    "startError": start_error,
                }
            )
            if result.get("played"):
                break
            if attempt < retries:
                self.reset()
                time.sleep(0.3)

        result["attempts"] = len(attempt_log)
        result["attempt_log"] = attempt_log
        return result

    def observe(self, *, min_advance: float = 1.0, timeout: float = 10.0) -> dict[str, Any]:
        """Watch the running player advance ``min_advance`` seconds from now."""
        return self._watch(None, None, min_advance, timeout)

    def seek(self, seconds: float) -> dict[str, Any]:
        return self._evaluate("seek", float(seconds))

    def set_audio_track(self, index: int) -> dict[str, Any]:
        return self._evaluate("setAudioTrack", int(index))

    def load_subtitle(self, url: str) -> dict[str, Any]:
        return self._evaluate("loadSubtitle", url)

    def active_cue_text(self) -> list[str]:
        return self._evaluate("activeCueText", None)

    def fetch_probe(self, url: str, headers: dict[str, str] | None = None) -> dict[str, Any]:
        """``fetch()`` from the page origin: the CORS check the player sees."""
        return self._evaluate("fetchProbe", {"url": url, "headers": headers or {}})

    def set_extra_http_headers(self, headers: dict[str, str] | None) -> None:
        """Add request headers to every request the page makes (e.g. auth).

        hls.js/dash.js cannot send an Authorization header from a manifest, so
        the only way to exercise vod's authorizer from a real player is to
        inject the header at the browser level.
        """
        self._page.set_extra_http_headers(dict(headers or {}))

    def reset(self) -> None:
        try:
            self._evaluate("reset", None)
        except PlayerError:
            pass

    def sample(self) -> dict[str, Any]:
        return self._evaluate("sample", None)

    # -- internals ----------------------------------------------------------

    def _evaluate(self, method: str, arg: Any) -> Any:
        try:
            return self._page.evaluate(
                f"(arg) => window.vodTest.{method}(arg)", arg
            )
        except Exception as exc:
            raise PlayerError(f"window.vodTest.{method} failed: {_first_line(exc)}") from exc

    def _empty_result(self, kind: str, url: str) -> dict[str, Any]:
        return {
            "kind": kind,
            "url": url,
            "played": False,
            "target": 0.0,
            "advance": 0.0,
            "currentTime": 0.0,
            "duration": None,
            "readyState": 0,
            "paused": True,
            "ended": False,
            "seeking": False,
            "buffered": [],
            "maxGap": 0.0,
            "contiguous": True,
            "coveredFromZero": False,
            "error": None,
            "fatal": [],
            "errorEvents": [],
            "audioTracks": [],
            "textTracks": [],
            "audioDecodedBytes": None,
            "videoDecodedBytes": None,
            "elapsed": 0.0,
            "samples": [],
        }

    def _watch(
        self,
        kind: str | None,
        url: str | None,
        min_advance: float,
        timeout: float,
        clamp_to_duration: float = 0.5,
    ) -> dict[str, Any]:
        """Sample the element until it advances, fails fatally, or times out."""
        started = time.monotonic()
        initial = self.sample()
        base_time = float(initial["currentTime"])
        last = initial
        target = min_advance
        trace: list[list[float]] = []
        while True:
            now = time.monotonic()
            last = self.sample()
            duration = last["duration"]
            if duration:
                target = min(min_advance, max(0.5, float(duration) - clamp_to_duration))
            trace.append(
                [
                    round(now - started, 3),
                    round(float(last["currentTime"]), 3),
                    int(last["readyState"]),
                ]
            )
            advance = float(last["currentTime"]) - base_time
            if last["fatal"]:
                break
            if advance >= target:
                break
            if last["ended"]:
                break
            if now - started >= timeout:
                break
            time.sleep(SAMPLE_INTERVAL)
        elapsed = time.monotonic() - started

        buffered = [[float(a), float(b)] for a, b in last["buffered"]]
        max_gap = 0.0
        for (_, end), (start, _) in zip(buffered, buffered[1:]):
            max_gap = max(max_gap, start - end)
        advance = float(last["currentTime"]) - base_time
        covered_from_zero = bool(buffered) and buffered[0][0] <= 0.5
        played = bool(
            advance >= target - 0.01
            and not last["fatal"]
            and not last["error"]
            and int(last["readyState"]) >= 3
        )
        return {
            "kind": kind,
            "url": url,
            "played": played,
            "target": target,
            "advance": advance,
            "currentTime": float(last["currentTime"]),
            "duration": last["duration"],
            "readyState": int(last["readyState"]),
            "paused": bool(last["paused"]),
            "ended": bool(last["ended"]),
            "seeking": bool(last["seeking"]),
            "buffered": buffered,
            "maxGap": max_gap,
            "contiguous": max_gap <= 0.1,
            "coveredFromZero": covered_from_zero,
            "error": last["error"],
            "fatal": last["fatal"],
            "errorEvents": last["errorEvents"],
            "audioTracks": last["audioTracks"],
            "textTracks": last["textTracks"],
            "audioDecodedBytes": last.get("audioDecodedBytes"),
            "videoDecodedBytes": last.get("videoDecodedBytes"),
            "elapsed": elapsed,
            "samples": trace,
        }

    def close(self) -> None:
        page, context, browser = self._page, self._context, self._browser
        self._page = self._context = self._browser = None
        for handle in (page, context):
            try:
                if handle is not None:
                    handle.close()
            except Exception:
                pass
        try:
            if browser is not None:
                browser.close()
        except Exception:
            pass
        if self._holds_playwright:
            self._holds_playwright = False
            self._playwright = None
            _release_playwright()

    def __enter__(self) -> "PlayerDriver":
        return self

    def __exit__(self, *exc_info: object) -> None:
        self.close()
