"""A tiny static host for the real-client test page (group H).

The playback tests need the page and the pinned player libraries (hls.js,
dash.js) on a *different origin* than vod: that is what makes every player
fetch cross-origin and proves vod's CORS headers, instead of hiding the check
by same-origin loading.

The server is deliberately minimal: read-only ``GET``/``HEAD`` for regular
files under :data:`PAGE_ROOT`, no directory listings, no traversal, no
logging.  It binds 127.0.0.1 on an ephemeral port, so tests can run in
parallel with a spawned vod.

Threaded and daemonised: one Chrome fetch of the page plus two vendor
libraries is all the traffic, but a slow client must never block the rest.
"""

from __future__ import annotations

import mimetypes
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlsplit

PAGE_ROOT = Path(__file__).resolve().parents[1] / "browser"

_EXTRA_TYPES = {
    ".html": "text/html; charset=utf-8",
    ".js": "text/javascript; charset=utf-8",
    ".json": "application/json",
    ".mjs": "text/javascript; charset=utf-8",
}


def _content_type(path: Path) -> str:
    if path.suffix in _EXTRA_TYPES:
        return _EXTRA_TYPES[path.suffix]
    guessed, _ = mimetypes.guess_type(path.name)
    return guessed or "application/octet-stream"


class _PageHandler(BaseHTTPRequestHandler):
    """Serve one file below :data:`PAGE_ROOT`; everything else is a 404."""

    protocol_version = "HTTP/1.1"
    server_version = "vod-browser-host"
    sys_version = ""

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002 - stdlib name
        """Silence the host: it is not the system under test."""

    def do_GET(self) -> None:
        self._serve("GET")

    def do_HEAD(self) -> None:
        self._serve("HEAD")

    def _serve(self, method: str) -> None:
        path = unquote(urlsplit(self.path).path)
        if path == "/":
            path = "/page.html"
        relative = path.lstrip("/")
        if not relative or ".." in Path(relative).parts:
            self._plain(404)
            return
        candidate = (self.server.root / relative).resolve()  # type: ignore[attr-defined]
        if not candidate.is_relative_to(self.server.root) or not candidate.is_file():  # type: ignore[attr-defined]
            self._plain(404)
            return
        try:
            body = candidate.read_bytes()
        except OSError:
            self._plain(500)
            return
        self.send_response(200)
        self.send_header("Content-Type", _content_type(candidate))
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        if method != "HEAD":
            self.wfile.write(body)

    def _plain(self, status: int, body: bytes = b"browser host: not found\n") -> None:
        self.send_response(status)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)


class _PageServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, root: Path):
        self.root = root.resolve()
        super().__init__(("127.0.0.1", 0), _PageHandler)


class BrowserHost:
    """The static origin that serves :mod:`regression.browser.page`.

    Guarantees: :meth:`start` returns only once the listener thread is
    running; :meth:`close` stops the listener and joins the thread, so no
    socket survives the fixture.
    """

    def __init__(self, root: str | Path | None = None):
        self._root = Path(root).resolve() if root else PAGE_ROOT
        self._server: _PageServer | None = None
        self._thread: threading.Thread | None = None

    def start(self) -> "BrowserHost":
        if self._server is not None:
            raise RuntimeError("browser host is already running")
        server = _PageServer(self._root)
        self._server = server
        self._thread = threading.Thread(
            target=server.serve_forever, name="vod-browser-host", daemon=True
        )
        self._thread.start()
        return self

    @property
    def port(self) -> int:
        if self._server is None:
            raise RuntimeError("browser host has not been started")
        return int(self._server.server_address[1])

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    @property
    def page_url(self) -> str:
        return f"{self.base_url}/page.html"

    def close(self) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
            self._server = None
        if self._thread is not None:
            self._thread.join(timeout=10.0)
            self._thread = None

    def __enter__(self) -> "BrowserHost":
        return self.start()

    def __exit__(self, *exc_info: object) -> None:
        self.close()
