"""A tiny reverse proxy that mounts vod under a path prefix.

The G tests must prove that vod's handler can live anywhere: the media server
owns the mount path, and every URL in a manifest is relative to the manifest
that carried it.  :class:`PrefixProxy` is the front proxy those tests put in
front of a real vod:

* it strips one mount prefix (``/video`` by default) from the request path and
  forwards the rest to the upstream vod;
* it streams the upstream body instead of buffering it (a segment is fetched
  chunk by chunk), while keeping ``Content-Length`` exact;
* it relays ``Range``, ``If-None-Match``, ``If-Range`` and every other request
  header verbatim, and relays status, ``Content-Range`` and every other
  response header back, so 206 and 304 behave exactly as without the proxy;
* ``HEAD`` is forwarded as a HEAD and answered with headers only.

Requests whose path is outside the prefix get a plain 404 from the proxy, so a
test can tell "the proxy refused to mount this" from "vod refused the item".

Threaded: every accepted connection is handled in its own daemon thread, so
concurrent crawls keep working.
"""

from __future__ import annotations

import http.client
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlsplit

# RFC 7230 §6.1 hop-by-hop headers: they describe one connection, so a proxy
# must not pass them through (the proxy owns the connection framing itself).
HOP_BY_HOP = frozenset(
    {
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "trailers",
        "transfer-encoding",
        "upgrade",
    }
)

CHUNK = 64 * 1024


class _Handler(BaseHTTPRequestHandler):
    """One proxied request/response pair."""

    protocol_version = "HTTP/1.1"
    server_version = "vod-prefix-proxy"
    sys_version = ""

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002 - stdlib name
        """Keep pytest output clean: the proxy is not the system under test."""

    # -- HTTP methods ------------------------------------------------------

    def do_GET(self) -> None:
        self._proxy("GET")

    def do_HEAD(self) -> None:
        self._proxy("HEAD")

    def do_POST(self) -> None:
        self._proxy("POST")

    def do_PUT(self) -> None:
        self._proxy("PUT")

    def do_DELETE(self) -> None:
        self._proxy("DELETE")

    def do_OPTIONS(self) -> None:
        self._proxy("OPTIONS")

    # -- internals ---------------------------------------------------------

    def _strip_prefix(self) -> str | None:
        """Return the upstream request target, or None outside the mount."""
        path, separator, query = self.path.partition("?")
        prefix = self.server.prefix  # type: ignore[attr-defined]
        if path == prefix:
            path = "/"
        elif path.startswith(prefix + "/"):
            path = path[len(prefix) :]
        else:
            return None
        return path + (separator + query if separator else "")

    def _proxy(self, method: str) -> None:
        target = self._strip_prefix()
        if target is None:
            self._plain(404, b"prefix proxy: request is outside the mount\n")
            return

        body = self._read_request_body()
        headers: dict[str, str] = {}
        for name, value in self.headers.items():
            lowered = name.lower()
            if lowered in HOP_BY_HOP or lowered == "host":
                continue
            headers[name] = value

        upstream = http.client.HTTPConnection(
            self.server.upstream_host,  # type: ignore[attr-defined]
            self.server.upstream_port,  # type: ignore[attr-defined]
            timeout=self.server.upstream_timeout,  # type: ignore[attr-defined]
        )
        try:
            upstream.request(method, target, body=body, headers=headers)
            response = upstream.getresponse()
        except (OSError, http.client.HTTPException) as exc:
            upstream.close()
            self._plain(502, f"prefix proxy: upstream failed: {exc}\n".encode())
            return

        try:
            self._relay(method, response, upstream)
        finally:
            upstream.close()

    def _read_request_body(self) -> bytes | None:
        length = self.headers.get("Content-Length")
        if length is None:
            return None
        try:
            size = int(length)
        except ValueError:
            return None
        return self.rfile.read(size) if size > 0 else b""

    def _relay(
        self, method: str, response: http.client.HTTPResponse, upstream: http.client.HTTPConnection
    ) -> None:
        has_body = method != "HEAD" and response.status not in (204, 304)
        length = response.getheader("Content-Length")
        chunked = "chunked" in (response.getheader("Transfer-Encoding") or "").lower()
        if chunked:
            # http.client decodes the chunks for us; buffer only this rare case
            # (vod always declares Content-Length) so the reply stays framed.
            data = response.read()
            length = str(len(data))
        elif length is None and has_body:
            data = response.read()
            length = str(len(data))
        else:
            data = None

        self.send_response_only(response.status, response.reason)
        for name, value in response.getheaders():
            lowered = name.lower()
            if lowered in HOP_BY_HOP:
                continue
            if chunked and lowered == "content-length":
                continue
            self.send_header(name, value)
        if chunked and length is not None:
            self.send_header("Content-Length", length)
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True

        if not has_body:
            return
        try:
            if data is not None:
                self.wfile.write(data)
                return
            remaining = int(length or 0)
            while remaining > 0:
                block = response.read(min(CHUNK, remaining))
                if not block:
                    raise http.client.IncompleteRead(b"", remaining)
                self.wfile.write(block)
                remaining -= len(block)
        except (BrokenPipeError, ConnectionResetError):
            # The client went away; there is nobody left to tell.
            pass

    def _plain(self, status: int, body: bytes) -> None:
        self.send_response(status)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True
        if self.command != "HEAD":
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass


class PrefixProxy:
    """A threaded reverse proxy serving ``upstream`` under ``prefix``.

    Guarantees: :meth:`start` binds an ephemeral loopback port and returns only
    once the listener thread is running; :meth:`close` stops the listener and
    joins the thread, so no socket survives the context manager.
    """

    def __init__(self, upstream: str, prefix: str = "/video", *, timeout: float = 30.0):
        parts = urlsplit(upstream)
        if parts.scheme != "http" or not parts.hostname:
            raise ValueError(f"upstream must be an absolute http URL, got {upstream!r}")
        if not prefix.strip("/"):
            raise ValueError("prefix must name at least one path segment")
        self.upstream = upstream.rstrip("/")
        self.prefix = "/" + prefix.strip("/")
        self.timeout = timeout
        self._host = parts.hostname
        self._port = parts.port or 80
        self._server: ThreadingHTTPServer | None = None
        self._thread: threading.Thread | None = None

    def start(self) -> "PrefixProxy":
        """Bind a free loopback port and start serving."""
        if self._server is not None:
            raise RuntimeError("proxy is already running")
        server = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
        server.daemon_threads = True
        server.prefix = self.prefix  # type: ignore[attr-defined]
        server.upstream_host = self._host  # type: ignore[attr-defined]
        server.upstream_port = self._port  # type: ignore[attr-defined]
        server.upstream_timeout = self.timeout  # type: ignore[attr-defined]
        self._server = server
        self._thread = threading.Thread(
            target=server.serve_forever, name="vod-prefix-proxy", daemon=True
        )
        self._thread.start()
        return self

    @property
    def port(self) -> int:
        if self._server is None:
            raise RuntimeError("proxy has not been started")
        return int(self._server.server_address[1])

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    @property
    def mount_url(self) -> str:
        """The prefix's URL, usable as a :class:`Grammar` base."""
        return self.base_url + self.prefix

    def close(self) -> None:
        if self._server is not None:
            self._server.shutdown()
            self._server.server_close()
            self._server = None
        if self._thread is not None:
            self._thread.join(timeout=10.0)
            self._thread = None

    def __enter__(self) -> "PrefixProxy":
        return self.start()

    def __exit__(self, *exc_info: object) -> None:
        self.close()
