"""Wire-level and process helpers for the contract (A) and lifecycle (F) tests.

The high-level :class:`regression.harness.client.Client` is the right tool for
ordinary requests. These helpers cover what it cannot express:

* :class:`HttpConnection` sends an exact request-target on one HTTP/1.1
  connection, so tests can pin duplicate slashes, percent-encoded NUL and
  traversal forms, and can prove that twenty requests really reused one
  connection. Responses are read by ``Content-Length`` (or chunked framing),
  so a truncated body is an error, never a short success.
* :class:`VodProcess` starts the shipped binary on a free port, captures its
  stdout/stderr in files, and exposes pid/port so lifecycle tests can inspect
  listeners and send signals. ``close`` never leaves a process behind.
* :func:`listening_ports` reads the process's own listening TCP sockets with
  ``lsof``; that is how "no second listener" is checked without guessing a port.
"""

from __future__ import annotations

import shutil
import signal
import socket
import subprocess
import tempfile
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable, Sequence
from urllib.parse import urlsplit

DEFAULT_TIMEOUT = 30.0


class ProtocolError(RuntimeError):
    """The peer sent a response this helper cannot parse."""


class ProcessStartError(RuntimeError):
    """A spawned vod exited or never became ready."""


@dataclass
class RawResponse:
    """One response read from a raw HTTP/1.1 connection."""

    method: str
    url: str
    status: int
    reason: str
    headers: list[tuple[str, str]]
    body: bytes
    version: str = "HTTP/1.1"
    elapsed: float = 0.0

    def header(self, name: str, default: str | None = None) -> str | None:
        wanted = name.lower()
        for key, value in self.headers:
            if key.lower() == wanted:
                return value
        return default

    def header_values(self, name: str) -> list[str]:
        wanted = name.lower()
        return [value for key, value in self.headers if key.lower() == wanted]

    def curl(self) -> str:
        """Return a reproducible curl line for this request."""
        import shlex

        if self.method.upper() == "HEAD":
            return f"curl -i -I {shlex.quote(self.url)}"
        if self.method.upper() == "GET":
            return f"curl -i {shlex.quote(self.url)}"
        return f"curl -i -X {self.method.upper()} {shlex.quote(self.url)}"

    def describe(self) -> str:
        """One-line summary used in assertion messages."""
        return (
            f"{self.method} {self.url} -> {self.status} {self.reason} "
            f"len={len(self.body)} content-type={self.header('content-type')!r}"
        )


def _read_exact(reader, size: int) -> bytes:
    data = reader.read(size)
    if data is None or len(data) != size:
        got = 0 if data is None else len(data)
        raise ProtocolError(f"short body: expected {size} bytes, got {got}")
    return data


def _read_chunked(reader) -> bytes:
    chunks: list[bytes] = []
    while True:
        line = reader.readline()
        if not line:
            raise ProtocolError("chunked body ended before the last chunk")
        size_text = line.split(b";", 1)[0].strip()
        try:
            size = int(size_text, 16)
        except ValueError as exc:
            raise ProtocolError(f"bad chunk size {size_text!r}") from exc
        if size == 0:
            while True:  # trailers, terminated by an empty line
                trailer = reader.readline()
                if not trailer or trailer in (b"\r\n", b"\n"):
                    return b"".join(chunks)
        chunks.append(_read_exact(reader, size))
        if _read_exact(reader, 2) != b"\r\n":
            raise ProtocolError("chunk did not end with CRLF")


def read_response(reader, method: str, url: str = "") -> RawResponse:
    """Read one framed HTTP/1.1 response from ``reader`` (a binary file)."""
    started = time.perf_counter()
    status_line = reader.readline()
    if not status_line:
        raise ProtocolError("connection closed before a status line")
    parts = status_line.decode("latin-1").rstrip("\r\n").split(" ", 2)
    if len(parts) < 2:
        raise ProtocolError(f"malformed status line {status_line!r}")
    version = parts[0]
    try:
        status = int(parts[1])
    except ValueError as exc:
        raise ProtocolError(f"malformed status line {status_line!r}") from exc
    reason = parts[2] if len(parts) > 2 else ""

    headers: list[tuple[str, str]] = []
    while True:
        line = reader.readline()
        if not line:
            raise ProtocolError("connection closed inside the headers")
        if line in (b"\r\n", b"\n"):
            break
        if b":" not in line:
            raise ProtocolError(f"malformed header line {line!r}")
        name, _, value = line.decode("latin-1").partition(":")
        headers.append((name, value.strip()))

    folded = {name.lower(): value for name, value in headers}
    body = b""
    if method.upper() != "HEAD" and status not in (204, 304):
        if "chunked" in folded.get("transfer-encoding", "").lower():
            body = _read_chunked(reader)
        elif "content-length" in folded:
            body = _read_exact(reader, int(folded["content-length"]))
        else:
            body = reader.read()

    return RawResponse(
        method=method.upper(),
        url=url,
        status=status,
        reason=reason,
        headers=headers,
        body=body,
        version=version,
        elapsed=time.perf_counter() - started,
    )


class HttpConnection:
    """One persistent HTTP/1.1 connection, sending exact request-targets.

    Guarantees: every request is written verbatim; every response is read by
    its declared framing, so a truncated body raises instead of looking short.
    """

    def __init__(
        self,
        host: str,
        port: int,
        *,
        timeout: float = DEFAULT_TIMEOUT,
        connect: bool = True,
    ):
        self.host = host
        self.port = port
        self.timeout = timeout
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.settimeout(timeout)
        if connect:
            self.sock.connect((host, port))
        self._reader = self.sock.makefile("rb")

    def send(self, method: str, path: str, headers: dict[str, str] | None = None) -> None:
        method = method.upper()
        if not path.startswith("/"):
            raise ValueError(f"request-target must start with '/': {path!r}")
        lines = [f"{method} {path} HTTP/1.1", f"Host: {self.host}:{self.port}"]
        for name, value in (headers or {}).items():
            lines.append(f"{name}: {value}")
        self.sock.sendall(("\r\n".join(lines) + "\r\n\r\n").encode("latin-1"))

    def request(self, method: str, path: str, headers: dict[str, str] | None = None) -> RawResponse:
        self.send(method, path, headers)
        url = f"http://{self.host}:{self.port}{path}"
        return read_response(self._reader, method, url)

    def close(self) -> None:
        try:
            self._reader.close()
        finally:
            self.sock.close()

    def __enter__(self) -> "HttpConnection":
        return self

    def __exit__(self, *exc_info) -> None:
        self.close()


def connection_for(base_url: str, **kwargs) -> HttpConnection:
    """Open an :class:`HttpConnection` to an absolute http base URL."""
    parts = urlsplit(base_url)
    if parts.scheme != "http" or not parts.hostname:
        raise ValueError(f"not an http base URL: {base_url!r}")
    return HttpConnection(parts.hostname, parts.port or 80, **kwargs)


def free_port(host: str = "127.0.0.1") -> int:
    """Return a port that was free a moment ago."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.bind((host, 0))
        return sock.getsockname()[1]
    finally:
        sock.close()


def port_accepts(host: str, port: int, *, timeout: float = 0.25) -> bool:
    """True when a TCP connection to ``host:port`` completes."""
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def run_process(
    binary: str | Path,
    args: Sequence[str],
    *,
    timeout: float = 15.0,
) -> subprocess.CompletedProcess:
    """Run the vod binary to completion with captured text output."""
    return subprocess.run(
        [str(binary), *args],
        capture_output=True,
        text=True,
        timeout=timeout,
        stdin=subprocess.DEVNULL,
    )


def listening_ports(pid: int, *, timeout: float = 10.0) -> set[int]:
    """Return the TCP ports ``pid`` listens on, read from lsof.

    Raises ``RuntimeError`` with lsof's stderr when nothing can be read, so a
    missing lsof is a visible failure rather than an empty (passing) set.
    """
    completed = subprocess.run(
        ["lsof", "-nP", "-a", "-p", str(pid), "-iTCP", "-sTCP:LISTEN", "-F", "n"],
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    ports: set[int] = set()
    for line in completed.stdout.splitlines():
        if not line.startswith("n"):
            continue
        address = line[1:]
        _, _, port = address.rpartition(":")
        if port.isdigit():
            ports.add(int(port))
    if not ports and completed.returncode != 0:
        raise RuntimeError(
            f"lsof could not list listeners for pid {pid}: {completed.stderr.strip()}"
        )
    return ports


class VodProcess:
    """A vod binary started by a test, on a port the test knows.

    Guarantees: ``wait_ready`` returns only after the configured readiness
    request answers 200 (or raises with the captured stderr); ``stop`` sends
    SIGTERM, waits, then SIGKILLs, and returns the exit code; ``close`` removes
    the log directory and never leaves the process running.
    """

    def __init__(
        self,
        binary: str | Path,
        root: str | Path,
        *,
        port: int | None = None,
        extra_args: Sequence[str] = (),
        ready_path: str | None = None,
        ready_timeout: float = 15.0,
    ):
        self.binary = Path(binary)
        self.root = Path(root)
        self.port = port if port is not None else free_port()
        self.ready_path = ready_path
        self.ready_timeout = ready_timeout
        self._workdir = Path(tempfile.mkdtemp(prefix="vod-contract-"))
        self._stdout_path = self._workdir / "stdout.log"
        self._stderr_path = self._workdir / "stderr.log"
        self._stdout_file = self._stdout_path.open("wb", buffering=0)
        self._stderr_file = self._stderr_path.open("wb", buffering=0)
        try:
            self.proc = subprocess.Popen(
                [
                    str(self.binary),
                    "-root",
                    str(self.root),
                    "-listen",
                    f"127.0.0.1:{self.port}",
                    *extra_args,
                ],
                stdin=subprocess.DEVNULL,
                stdout=self._stdout_file,
                stderr=self._stderr_file,
            )
        except BaseException:
            self._stdout_file.close()
            self._stderr_file.close()
            shutil.rmtree(self._workdir, ignore_errors=True)
            raise
        # The child holds its own descriptors; closing ours cannot affect it.
        self._stdout_file.close()
        self._stderr_file.close()

    @property
    def pid(self) -> int:
        return self.proc.pid

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}"

    def stderr_text(self) -> str:
        return self._stderr_path.read_text(encoding="utf-8", errors="replace")

    def stdout_text(self) -> str:
        return self._stdout_path.read_text(encoding="utf-8", errors="replace")

    def wait_ready(self) -> None:
        """Wait until the readiness request answers 200, or raise."""
        if not self.ready_path:
            raise ValueError("wait_ready needs ready_path")
        deadline = time.monotonic() + self.ready_timeout
        while time.monotonic() < deadline:
            code = self.proc.poll()
            if code is not None:
                raise ProcessStartError(
                    f"vod exited with code {code} before becoming ready\n"
                    f"stderr:\n{self.stderr_text()}"
                )
            if port_accepts("127.0.0.1", self.port, timeout=0.1):
                try:
                    with connection_for(self.base_url, timeout=2.0) as conn:
                        if conn.request("GET", self.ready_path).status == 200:
                            return
                except (OSError, ProtocolError):
                    pass
            time.sleep(0.02)
        raise ProcessStartError(
            f"vod did not answer {self.ready_path} within {self.ready_timeout:g}s\n"
            f"stderr:\n{self.stderr_text()}"
        )

    def terminate(self) -> None:
        """Send SIGTERM without waiting."""
        self.proc.send_signal(signal.SIGTERM)

    def wait(self, timeout: float = 20.0) -> int:
        return self.proc.wait(timeout=timeout)

    def stop(self) -> int | None:
        """SIGTERM, wait, then SIGKILL; return the exit code (None if never started)."""
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
                self.proc.wait()
        return self.proc.returncode

    def close(self) -> None:
        try:
            self.stop()
        finally:
            shutil.rmtree(self._workdir, ignore_errors=True)

    def __enter__(self) -> "VodProcess":
        self.wait_ready()
        return self

    def __exit__(self, *exc_info) -> None:
        self.close()


def reject_markers() -> tuple[bytes, ...]:
    """Strings that must never appear in an error body.

    ``root:`` is the diagnostic form the media parsers use; the rest are magic
    bytes of corpus content. Seeing any of them in a 4xx body means the server
    answered with file content instead of an error.
    """
    return (b"root:", b"#EXTM3U", b"ftyp", b"WEBVTT")


def has_marker(body: bytes, markers: Iterable[bytes] | None = None) -> bytes | None:
    """Return the first forbidden marker found in ``body`` (or None)."""
    for marker in markers if markers is not None else reject_markers():
        if marker in body:
            return marker
    return None
