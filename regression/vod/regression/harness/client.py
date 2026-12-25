"""Thin synchronous HTTP client over httpx for black-box checks.

No redirects, no environment proxies, HTTP/1.1, an explicit timeout. Every
request returns a ``Resp`` carrying the raw header list and the body, plus a
copy-pasteable curl line for failure messages.
"""

from __future__ import annotations

import shlex
import time
from dataclasses import dataclass
from urllib.parse import urljoin

import httpx


@dataclass
class Resp:
    """One completed HTTP exchange."""

    method: str
    url: str
    status: int
    headers: dict[str, str]
    headers_raw: list[tuple[str, str]]
    body: bytes
    elapsed: float

    def header(self, name: str, default: str | None = None) -> str | None:
        """Return a header value by case-insensitive name."""
        return self.headers.get(name.lower(), default)

    def curl(self) -> str:
        """Return a reproducible curl command for this request."""
        quoted = shlex.quote(self.url)
        method = self.method.upper()
        if method == "HEAD":
            return f"curl -i -I {quoted}"
        if method == "GET":
            return f"curl -i {quoted}"
        return f"curl -i -X {method} {quoted}"


def _make_resp(response: httpx.Response, elapsed: float) -> Resp:
    raw = [(k.decode("latin-1"), v.decode("latin-1")) for k, v in response.headers.raw]
    headers: dict[str, str] = {}
    for name, value in raw:
        headers[name.lower()] = value
    return Resp(
        method=response.request.method,
        url=str(response.request.url),
        status=response.status_code,
        headers=headers,
        headers_raw=raw,
        body=response.content,
        elapsed=elapsed,
    )


class Client:
    """Synchronous client for one vod base URL.

    Guarantees: redirects are never followed and no proxy configuration is
    read, so every ``Resp`` describes the server that actually answered.
    """

    def __init__(self, base_url: str = "", timeout: float = 30.0, headers: dict[str, str] | None = None):
        self.base_url = base_url.rstrip("/")
        self.timeout = timeout
        self._client = httpx.Client(
            follow_redirects=False,
            http2=False,
            trust_env=False,
            timeout=httpx.Timeout(timeout),
            headers=headers,
        )

    def absolute(self, url: str) -> str:
        """Resolve ``url`` against the client's base URL when it is relative."""
        if "://" in url:
            return url
        return urljoin(self.base_url + "/", url)

    def request(self, method: str, url: str, headers: dict[str, str] | None = None) -> Resp:
        """Send one request and return the full response."""
        target = self.absolute(url)
        started = time.perf_counter()
        with self._client.stream(method, target, headers=headers) as response:
            body = response.read()
            elapsed = time.perf_counter() - started
            return _make_resp(response, elapsed)

    def get(self, url: str, headers: dict[str, str] | None = None) -> Resp:
        return self.request("GET", url, headers=headers)

    def head(self, url: str, headers: dict[str, str] | None = None) -> Resp:
        return self.request("HEAD", url, headers=headers)

    def close(self) -> None:
        self._client.close()

    def __enter__(self) -> "Client":
        return self

    def __exit__(self, *exc_info) -> None:
        self.close()
