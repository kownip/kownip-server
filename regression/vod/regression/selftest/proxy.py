"""Fault-injecting reverse proxy used to prove the regression suite can fail.

The proxy sits between a client and a real vod process.  With no fault it is
transparent: status, every end-to-end header (including ones it does not know),
``HEAD``, ``Range`` and streamed bodies pass through unchanged, and only
hop-by-hop headers are consumed.

A fault is a small transformation in :data:`FAULTS`.  Each name maps to one
entry of the suite self-test plan (``docs/plans/regression-test-plan.md`` §6)
or to one of the prototype faults kept from the throwaway proxy; the selftest
runs named suite tests through the proxy and requires them to go red.

Run it by hand to reproduce a failure::

    python -m regression.selftest.proxy --upstream http://127.0.0.1:8080 \
        --fault corrupt_ts --listen 127.0.0.1:8090
"""

from __future__ import annotations

import argparse
import re
import socket
import sys
import threading
import time
from dataclasses import dataclass
from http.client import HTTPConnection, HTTPException
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Iterable, Sequence
from urllib.parse import urlsplit

#: One MPEG-TS packet; prototypes corrupt and truncate on this boundary.
TS_PACKET = 188

#: Headers that describe one hop, never the resource, so they are not copied.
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

_HEADER = tuple[str, str]


# ---------------------------------------------------------------------------
# Small header helpers (headers stay ordered lists so unknown ones survive)
# ---------------------------------------------------------------------------


def header(headers: Iterable[_HEADER], name: str) -> str | None:
    """Return the first case-insensitive match, or None."""
    wanted = name.lower()
    for key, value in headers:
        if key.lower() == wanted:
            return value
    return None


def replace_header(headers: Sequence[_HEADER], name: str, value: str) -> list[_HEADER]:
    """Replace the first match (or append) without reordering the rest."""
    wanted = name.lower()
    out: list[_HEADER] = []
    replaced = False
    for key, current in headers:
        if key.lower() == wanted:
            if not replaced:
                out.append((key, value))
                replaced = True
            continue
        out.append((key, current))
    if not replaced:
        out.append((name, value))
    return out


def drop_header(headers: Sequence[_HEADER], name: str) -> list[_HEADER]:
    """Return ``headers`` without every occurrence of ``name``."""
    wanted = name.lower()
    return [(key, value) for key, value in headers if key.lower() != wanted]


def _basename(path: str) -> str:
    return urlsplit(path).path.rsplit("/", 1)[-1]


def _ts_packet(body: bytes, index: int = 20) -> int | None:
    """Offset of TS packet ``index`` when it starts with a sync byte."""
    offset = index * TS_PACKET
    if offset + TS_PACKET <= len(body) and body[offset] == 0x47:
        return offset
    return None


def _corrupt_ts_payload(body: bytes, flips: int) -> bytes | None:
    """Flip bytes at the start of a media packet's payload (its PES header).

    A flip deeper in a video payload is silently concealed by ffmpeg's error
    recovery; damaging the PES header makes the decoder log an error, which is
    what the media-validity tests treat as a failure.
    """
    offset = _ts_packet(body)
    if offset is None:
        return None
    damaged = bytearray(body)
    for delta in range(flips):
        damaged[offset + 4 + delta] ^= 0xFF
    return bytes(damaged)


def _is_hls_playlist(path: str) -> bool:
    return _basename(path).endswith(".m3u8")


# ---------------------------------------------------------------------------
# Fault protocol
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class Reply:
    """A complete response produced by a fault.

    ``length`` chooses how framing is sent: ``auto`` recomputes Content-Length
    from the body, ``omit`` removes the header (and the proxy closes the
    connection), ``original`` leaves the upstream framing untouched so the
    client observes a truncated body.
    """

    status: int
    headers: list[_HEADER]
    body: bytes
    length: str = "auto"
    close: bool = False


@dataclass(frozen=True)
class Drop:
    """Close the connection in the client's face, optionally after a delay."""

    delay: float = 0.0


@dataclass
class Exchange:
    """Everything a fault may inspect, plus a way to fetch another artifact."""

    method: str
    path: str
    request_headers: dict[str, str]
    status: int
    headers: list[_HEADER]
    body: bytes | None
    proxy: "FaultProxy"

    def header(self, name: str) -> str | None:
        return header(self.headers, name)

    def fetch(self, path: str) -> tuple[int, list[_HEADER], bytes]:
        """GET ``path`` from the upstream without going through this proxy."""
        return self.proxy.upstream_fetch("GET", path)


class Fault:
    """Base class; subclasses set ``name``/``description`` and override hooks.

    ``buffers`` says whether the proxy must read the whole upstream body before
    calling :meth:`intercept`.  Header-only faults and drops leave it False.
    """

    name = ""
    description = ""
    buffers = False

    def request_path(self, method: str, path: str, headers: dict[str, str]) -> str:
        """Return the upstream path to fetch (default: the client's path)."""
        return path

    def intercept(self, exchange: Exchange) -> Reply | Drop | None:
        """Return a replacement, a drop, or None to pass the upstream through."""
        return None


def _segment_index(name: str) -> re.Match[str] | None:
    return re.match(r"^(seg|fragment)-([0-9]+)(?=[-.])", name)


def _twin_index(index: int) -> int:
    if index == 1:
        return 2
    if index == 2:
        return 1
    return 2


def _twin_segment(path: str) -> str | None:
    directory, slash, name = path.rpartition("/")
    match = _segment_index(name)
    if match is None:
        return None
    twin = f"{match.group(1)}-{_twin_index(int(match.group(2)))}{name[match.end():]}"
    return f"{directory}{slash}{twin}"


# ---------------------------------------------------------------------------
# Provisions
# ---------------------------------------------------------------------------


class DropContentLength(Fault):
    name = "drop_content_length"
    description = "§6: omit Content-Length and close so the body is unframed"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        return Reply(
            exchange.status,
            drop_header(exchange.headers, "content-length"),
            exchange.body or b"",
            length="omit",
            close=True,
        )


class TruncateBody(Fault):
    name = "truncate_body"
    description = "§6: send one byte less than the declared Content-Length"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 200 or not exchange.body:
            return None
        return Reply(
            exchange.status,
            exchange.headers,
            exchange.body[:-1],
            length="original",
            close=True,
        )


class ShiftContentRange(Fault):
    name = "shift_content_range"
    description = "§6: shift both ends of a 206 Content-Range by one"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        value = exchange.header("content-range")
        if exchange.status != 206 or value is None:
            return None
        match = re.fullmatch(r"bytes (\d+)-(\d+)/(\d+|\*)", value)
        if match is None:
            return None
        start, end, total = match.groups()
        shifted = f"bytes {int(start) + 1}-{int(end) + 1}/{total}"
        return Reply(
            exchange.status,
            replace_header(exchange.headers, "Content-Range", shifted),
            exchange.body or b"",
        )


class Status200For416(Fault):
    name = "status_200_for_416"
    description = "§6: answer an unsatisfiable range with 200"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 416:
            return None
        return Reply(200, exchange.headers, exchange.body or b"")


class SwapSegments(Fault):
    name = "swap_segments"
    description = "§6: serve the bytes of a neighbouring segment"
    buffers = False

    def request_path(self, method: str, path: str, headers: dict[str, str]) -> str:
        return _twin_segment(path) or path


class FlipTsPayload(Fault):
    name = "flip_ts_payload"
    description = "§6: flip one byte inside a TS media payload"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if not 200 <= exchange.status < 300 or not _basename(exchange.path).endswith(".ts"):
            return None
        damaged = _corrupt_ts_payload(exchange.body or b"", flips=1)
        if damaged is None:
            return None
        return Reply(exchange.status, exchange.headers, damaged)


class RewriteManifestUrl(Fault):
    name = "rewrite_manifest_url"
    description = "§6: point the first playlist URI at a path that does not exist"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 200 or not _is_hls_playlist(exchange.path):
            return None
        lines = (exchange.body or b"").split(b"\n")
        for index, line in enumerate(lines):
            stripped = line.strip()
            if stripped and not stripped.startswith(b"#"):
                lines[index] = b"/selftest/dead-manifest.m3u8"
                return Reply(200, exchange.headers, b"\n".join(lines))
        return None


class DelayThenDrop(Fault):
    name = "delay_then_drop"
    description = "§6: wait, then close the connection without a response"
    buffers = False
    delay = 0.25

    def intercept(self, exchange: Exchange) -> Drop | None:
        name = _basename(exchange.path)
        if name.endswith((".ts", ".m4s", ".webm", ".vtt")):
            return Drop(delay=self.delay)
        return None


class HybridBody(Fault):
    name = "hybrid_body"
    description = "§6: first half of one segment, second half of its neighbour"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if not 200 <= exchange.status < 300 or not _basename(exchange.path).endswith(".ts"):
            return None
        twin = _twin_segment(exchange.path)
        if twin is None:
            return None
        status, _headers, other = exchange.fetch(twin)
        if status != 200 or not other:
            return None
        body = exchange.body or b""
        half = min(len(body), len(other)) // 2 // TS_PACKET * TS_PACKET
        if half == 0:
            return None
        second = other[len(other) // 2 // TS_PACKET * TS_PACKET :]
        hybrid = body[:half] + second
        return Reply(exchange.status, exchange.headers, hybrid)


# ---------------------------------------------------------------------------
# Prototype faults (kept from the throwaway /tmp/fp/proxy.py)
# ---------------------------------------------------------------------------


class DropLastSegment(Fault):
    name = "drop_last_segment"
    description = "prototype: remove the last EXTINF+URI from a VOD playlist"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 200 or not _is_hls_playlist(exchange.path):
            return None
        body = exchange.body or b""
        if b"#EXTINF" not in body or b"#EXT-X-ENDLIST" not in body:
            return None
        lines = body.split(b"\n")
        extinf = [index for index, line in enumerate(lines) if line.strip().startswith(b"#EXTINF")]
        if not extinf:
            return None
        index = extinf[-1]
        del lines[index]
        cursor = index
        while cursor < len(lines) and not lines[cursor].strip():
            cursor += 1
        if cursor < len(lines) and not lines[cursor].strip().startswith(b"#"):
            del lines[cursor]
        return Reply(200, exchange.headers, b"\n".join(lines))


class MpdDuration(Fault):
    name = "mpd_duration"
    description = "prototype: declare a 42 s MPD duration"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 200 or not _basename(exchange.path).endswith(".mpd"):
            return None
        body = exchange.body or b""
        changed = re.sub(
            rb'mediaPresentationDuration="PT[0-9.]+S"',
            b'mediaPresentationDuration="PT42.000S"',
            body,
        )
        if changed == body:
            return None
        return Reply(200, exchange.headers, changed)


class StripCodecs(Fault):
    name = "strip_codecs"
    description = "prototype: remove every CODECS attribute from HLS manifests"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 200 or not _is_hls_playlist(exchange.path):
            return None
        body = exchange.body or b""
        changed = re.sub(rb',?CODECS="[^"]*"', b"", body)
        if changed == body:
            return None
        return Reply(200, exchange.headers, changed)


class DropAudioRendition(Fault):
    name = "drop_audio_rendition"
    description = (
        "remove the audio from the manifests: HLS masters lose their EXT-X-MEDIA TYPE=AUDIO "
        "renditions and AUDIO= attributes, MPDs lose their audio AdaptationSets (a stream "
        "that plays but is silent; the browser group must notice)"
    )
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 200:
            return None
        body = exchange.body or b""
        if _is_hls_playlist(exchange.path):
            changed = re.sub(rb'(?m)^#EXT-X-MEDIA:TYPE=AUDIO[^\n]*\n', b"", body)
            changed = re.sub(rb',AUDIO="[^"]*"', b"", changed)
        elif exchange.path.split("?")[0].endswith(".mpd"):
            changed = re.sub(
                rb"<AdaptationSet(?:(?!</AdaptationSet>).)*?audio/(?:(?!</AdaptationSet>).)*</AdaptationSet>\s*",
                b"",
                body,
                flags=re.S,
            )
        else:
            return None
        if changed == body:
            return None
        return Reply(200, exchange.headers, changed)


class NoEndlist(Fault):
    name = "no_endlist"
    description = "prototype: remove #EXT-X-ENDLIST from media playlists"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if exchange.status != 200 or not _is_hls_playlist(exchange.path):
            return None
        body = exchange.body or b""
        changed = (
            body.replace(b"#EXT-X-ENDLIST\r\n", b"")
            .replace(b"#EXT-X-ENDLIST\n", b"")
            .replace(b"#EXT-X-ENDLIST", b"")
        )
        if changed == body:
            return None
        return Reply(200, exchange.headers, changed)


class CorruptTs(Fault):
    name = "corrupt_ts"
    description = "prototype: flip two bytes of a TS payload"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        if not 200 <= exchange.status < 300 or not _basename(exchange.path).endswith(".ts"):
            return None
        damaged = _corrupt_ts_payload(exchange.body or b"", flips=2)
        if damaged is None:
            return None
        return Reply(exchange.status, exchange.headers, damaged)


class TruncateSegment(Fault):
    name = "truncate_segment"
    description = "prototype: cut the tail off segment 2"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        name = _basename(exchange.path)
        if not 200 <= exchange.status < 300 or not name.endswith((".ts", ".m4s")):
            return None
        if "seg-2" not in name and "fragment-2" not in name:
            return None
        body = exchange.body or b""
        if len(body) <= TS_PACKET:
            return None
        if name.endswith(".ts"):
            # A single trailing packet is often padding, which demuxers drop;
            # cut a tenth of the segment so media packets are actually lost.
            keep = len(body) * 9 // 10 // TS_PACKET * TS_PACKET
            if keep < TS_PACKET:
                return None
            return Reply(exchange.status, exchange.headers, body[:keep])
        return Reply(exchange.status, exchange.headers, body[:-TS_PACKET])


class SwapInit(Fault):
    name = "swap_init"
    description = "prototype: claim the AVC init segment is HEVC"
    buffers = True

    def intercept(self, exchange: Exchange) -> Reply | None:
        name = _basename(exchange.path)
        if not 200 <= exchange.status < 300 or "init-" not in name or not name.endswith(".mp4"):
            return None
        body = exchange.body or b""
        if b"avc1" not in body:
            return None
        # Every occurrence: the brand list and the stsd sample entry both say
        # avc1; rewriting only the first leaves the decodable sample entry.
        return Reply(exchange.status, exchange.headers, body.replace(b"avc1", b"hvc1"))


#: Every fault the self-test exercises, by name.
FAULT_CLASSES: tuple[type[Fault], ...] = (
    DropContentLength,
    TruncateBody,
    ShiftContentRange,
    Status200For416,
    SwapSegments,
    FlipTsPayload,
    RewriteManifestUrl,
    DelayThenDrop,
    HybridBody,
    DropLastSegment,
    MpdDuration,
    StripCodecs,
    NoEndlist,
    CorruptTs,
    TruncateSegment,
    SwapInit,
    DropAudioRendition,
)

FAULTS: dict[str, type[Fault]] = {fault.name: fault for fault in FAULT_CLASSES}


def create_fault(name: str | None) -> Fault | None:
    """Instantiate a registered fault, or None for a transparent proxy."""
    if name is None:
        return None
    try:
        return FAULTS[name]()
    except KeyError:
        raise ValueError(f"unknown fault {name!r}; expected one of {sorted(FAULTS)}") from None


# ---------------------------------------------------------------------------
# Proxy server
# ---------------------------------------------------------------------------


class _ProxyServer(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address: tuple[str, int], proxy: "FaultProxy"):
        self.proxy = proxy
        super().__init__(address, _ProxyHandler)

    def handle_error(self, request, client_address) -> None:
        # A fault that drops the connection is expected to make the client
        # reset it; do not print a traceback for that.
        if isinstance(sys.exc_info()[1], (ConnectionResetError, BrokenPipeError)):
            return
        super().handle_error(request, client_address)


class _ProxyHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "vod-selftest-proxy"
    sys_version = ""

    def log_message(self, format: str, *args) -> None:
        pass

    def do_GET(self) -> None:
        self._serve("GET")

    def do_HEAD(self) -> None:
        self._serve("HEAD")

    def do_POST(self) -> None:
        self._serve("POST")

    def do_PUT(self) -> None:
        self._serve("PUT")

    def do_DELETE(self) -> None:
        self._serve("DELETE")

    def do_PATCH(self) -> None:
        self._serve("PATCH")

    def do_OPTIONS(self) -> None:
        self._serve("OPTIONS")

    # -- request ------------------------------------------------------------

    def _serve(self, method: str) -> None:
        proxy = self.server.proxy
        fault = proxy.fault
        length = int(self.headers.get("Content-Length") or 0)
        payload = self.rfile.read(length) if length else None
        request_headers = {name: value for name, value in self.headers.items()}
        upstream_path = (
            fault.request_path(method, self.path, request_headers) if fault else self.path
        )
        try:
            connection, response, status, headers = proxy.open_upstream(
                method, upstream_path, request_headers, payload
            )
        except (OSError, HTTPException) as exc:
            self._bad_gateway(exc, method)
            return

        # HEAD is always transparent: its body is empty, so applying a body
        # fault would rewrite the Content-Length of a body that never existed.
        if fault is None or method == "HEAD":
            self._forward(method, status, headers, response, connection)
            return

        if fault.buffers:
            body = response.read()
            connection.close()
            exchange = Exchange(
                method=method,
                path=self.path,
                request_headers=request_headers,
                status=status,
                headers=headers,
                body=body,
                proxy=proxy,
            )
            result = fault.intercept(exchange)
        else:
            exchange = Exchange(
                method=method,
                path=self.path,
                request_headers=request_headers,
                status=status,
                headers=headers,
                body=None,
                proxy=proxy,
            )
            result = fault.intercept(exchange)
            if not isinstance(result, (Reply, Drop)):
                self._forward(method, status, headers, response, connection)
                return
            connection.close()

        if isinstance(result, Drop):
            if result.delay:
                time.sleep(result.delay)
            self.close_connection = True
            try:
                self.connection.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            return

        if result is None:
            result = Reply(status, headers, exchange.body or b"")
        self._send_reply(method, result)

    # -- responses ----------------------------------------------------------

    def _forward(self, method, status, headers, response, connection) -> None:
        """Stream the upstream response through untouched (except hop-by-hop)."""
        try:
            has_length = header(headers, "content-length") is not None
            has_body = method != "HEAD" and status not in (204, 304)
            if has_body and not has_length:
                # Chunked (or close-delimited) upstream: buffer so the proxy can
                # send its own Content-Length instead of re-chunking.
                body = response.read()
                self._write(method, status, headers, body)
                return
            self.send_response_only(status)
            for name, value in headers:
                self.send_header(name, value)
            self.end_headers()
            if has_body:
                while True:
                    chunk = response.read(65536)
                    if not chunk:
                        break
                    self.wfile.write(chunk)
                self.wfile.flush()
        finally:
            connection.close()

    def _send_reply(self, method: str, reply: Reply) -> None:
        headers = list(reply.headers)
        if reply.length == "auto":
            headers = drop_header(headers, "content-length")
            if reply.status not in (204, 304):
                headers.append(("Content-Length", str(len(reply.body))))
        elif reply.length == "omit":
            headers = drop_header(headers, "content-length")
        if reply.close:
            headers = drop_header(headers, "connection") + [("Connection", "close")]
            self.close_connection = True
        self._write(method, reply.status, headers, reply.body)

    def _write(self, method: str, status: int, headers: Sequence[_HEADER], body: bytes) -> None:
        self.send_response_only(status)
        for name, value in headers:
            self.send_header(name, value)
        self.end_headers()
        if method != "HEAD" and body:
            self.wfile.write(body)
            self.wfile.flush()

    def _bad_gateway(self, exc: Exception, method: str = "GET") -> None:
        body = f"selftest proxy: upstream error: {exc}\n".encode()
        self._write(
            method,
            502,
            [("Content-Type", "text/plain"), ("Content-Length", str(len(body)))],
            body,
        )


class FaultProxy:
    """A threaded reverse proxy in front of one upstream base URL.

    ``fault`` is a registered name or None.  Start it with :meth:`start` (or
    the context manager), read :attr:`base_url`, and point the suite at that
    URL with ``--base-url ... --no-spawn``.
    """

    def __init__(
        self,
        upstream: str,
        fault: str | Fault | None = None,
        *,
        host: str = "127.0.0.1",
        port: int = 0,
        upstream_timeout: float = 30.0,
    ):
        parts = urlsplit(upstream)
        if parts.scheme != "http" or not parts.hostname:
            raise ValueError(f"upstream must be an absolute http URL, got {upstream!r}")
        self.upstream_host = parts.hostname
        self.upstream_port = parts.port or 80
        self.upstream_timeout = upstream_timeout
        self.fault = fault if isinstance(fault, Fault) else create_fault(fault)
        self._server = _ProxyServer((host, port), self)
        self._thread: threading.Thread | None = None

    @property
    def port(self) -> int:
        return int(self._server.server_address[1])

    @property
    def base_url(self) -> str:
        return f"http://{self._server.server_address[0]}:{self.port}"

    def start(self) -> None:
        if self._thread is not None:
            raise RuntimeError("proxy is already running")
        self._thread = threading.Thread(
            target=self._server.serve_forever,
            name=f"selftest-proxy-{self.fault.name if self.fault else 'transparent'}",
            daemon=True,
        )
        self._thread.start()

    def stop(self) -> None:
        if self._thread is None:
            self._server.server_close()
            return
        self._server.shutdown()
        self._server.server_close()
        self._thread.join(timeout=5)
        self._thread = None

    def __enter__(self) -> "FaultProxy":
        self.start()
        return self

    def __exit__(self, *exc_info) -> None:
        self.stop()

    # -- upstream -----------------------------------------------------------

    def open_upstream(
        self,
        method: str,
        path: str,
        headers: dict[str, str],
        body: bytes | None = None,
    ):
        """Open an upstream exchange and return ``(conn, response, status, headers)``.

        Hop-by-hop headers are stripped; the client's Host is preserved (falling
        back to the upstream authority); every other header (known or not) is
        forwarded verbatim.
        """
        connection = HTTPConnection(
            self.upstream_host, self.upstream_port, timeout=self.upstream_timeout
        )
        # Preserve the client's Host: vod builds manifest URLs from it, and a
        # rewritten Host would make every later manifest URL bypass this proxy.
        client_host = next(
            (value for name, value in headers.items() if name.lower() == "host"), None
        )
        try:
            connection.putrequest(method, path, skip_host=True, skip_accept_encoding=True)
            connection.putheader(
                "Host", client_host or f"{self.upstream_host}:{self.upstream_port}"
            )
            for name, value in headers.items():
                if name.lower() in HOP_BY_HOP or name.lower() == "host":
                    continue
                connection.putheader(name, value)
            connection.endheaders(body)
            response = connection.getresponse()
        except OSError:
            connection.close()
            raise
        forwarded = [
            (name, value) for name, value in response.getheaders() if name.lower() not in HOP_BY_HOP
        ]
        return connection, response, response.status, forwarded

    def upstream_fetch(
        self, method: str, path: str, headers: dict[str, str] | None = None
    ) -> tuple[int, list[_HEADER], bytes]:
        connection, response, status, forwarded = self.open_upstream(
            method, path, headers or {}, None
        )
        try:
            body = response.read()
        finally:
            connection.close()
        return status, forwarded, body


# ---------------------------------------------------------------------------
# Command line
# ---------------------------------------------------------------------------


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="fault-injecting reverse proxy for vod")
    parser.add_argument("--upstream", required=True, help="base URL of the real vod, e.g. http://127.0.0.1:8080")
    parser.add_argument("--fault", choices=sorted(FAULTS), default=None, help="fault to inject (default: transparent)")
    parser.add_argument("--listen", default="127.0.0.1:0", help="host:port to listen on (default: a free port)")
    parser.add_argument("--list", action="store_true", help="list the registered faults and exit")
    args = parser.parse_args(argv)

    if args.list:
        for name, fault in FAULTS.items():
            print(f"{name}: {fault.description}")
        return 0

    host, _, port = args.listen.rpartition(":")
    if not host:
        host, port = "127.0.0.1", args.listen
    proxy = FaultProxy(args.upstream, args.fault, host=host, port=int(port))
    proxy.start()
    print(proxy.base_url, flush=True)
    try:
        while proxy._thread is not None and proxy._thread.is_alive():
            proxy._thread.join(0.5)
    except KeyboardInterrupt:
        pass
    finally:
        proxy.stop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
