"""Group A -- HTTP contract, black box over a real socket (plan §3, RW3).

Every expected value below comes from one of two places, named in the table:

* ``observed`` -- measured on vod ``main`` by issuing the request and reading
  the wire response. First measured on c291d1a, then re-verified on the
  stage-2b grammar build c8aef0b (2026-10-21), which landed in ``main`` while
  this module was written; the only value that changed was the duplicate-slash
  case, called out where it is pinned. Both ``--grammar legacy`` and
  ``--grammar v2`` pass against c8aef0b.
* ``reference`` -- the retired nginx-reference semantics recorded in
  ``docs/plans/regression-test-plan.md`` §3 (RW3); re-observed here and
  therefore also true of the current build unless a comment says otherwise.

Nothing is loosened to make a request pass: a value that differs from the
plan is called out in the comment and reported to the work-item owner.
"""

from __future__ import annotations

import socket
import struct
from urllib.parse import urlsplit

import pytest

from regression.harness import contract
from regression.harness.client import Client
from regression.harness.grammar import Grammar

pytestmark = pytest.mark.p0

# ---------------------------------------------------------------------------
# Observed status table
#
#   observed 2026-10-21: GET /local/hls/content/avc_aac.mp4/master.m3u8 -> 200
#   observed: GET the same URL with a satisfiable Range -> 206
#   observed: GET with If-None-Match: <current ETag> -> 304, empty body
#   observed: GET seg-0-v1-a1.ts, foo.bin, index-v9-a9.m3u8 -> 400
#   observed: GET nope.mp4/master.m3u8, ../../etc/passwd -> 404
#   observed: POST/PUT/DELETE/PATCH/OPTIONS the master -> 405
#   observed: GET with Range starting at the body length -> 416
# reference: the same classes the nginx-reference suite pinned.
# ---------------------------------------------------------------------------
OK = 200
PARTIAL_CONTENT = 206
NOT_MODIFIED = 304
BAD_REQUEST = 400
NOT_FOUND = 404
METHOD_NOT_ALLOWED = 405
RANGE_NOT_SATISFIABLE = 416

# observed: every 200/206/304 carries "Access-Control-Allow-Origin: *"
CORS_ORIGIN = "*"
CORS_HEADER = "access-control-allow-origin"

# observed: a 200 carries "Accept-Ranges: bytes"; a 206 does NOT (nginx sends
# it on the full response only, and this server ports that exactly).
ACCEPT_RANGES_HEADER = "accept-ranges"
ACCEPT_RANGES_BYTES = "bytes"

# observed: none of these ever appears on 200/206/304 (reference: the nginx
# module emits no cache headers, so If-Modified-Since is ignored).
FORBIDDEN_CACHE_HEADERS = ("cache-control", "expires", "last-modified")

# observed: ETag is nginx's "-1-<hex body length>" form, quoted, lowercase hex.
# reference: the retired suite pinned the same shape.
ETAG_HEADER = "etag"
ETAG_PREFIX = '"-1-'


def etag_for(body_length: int) -> str:
    return f'{ETAG_PREFIX}{body_length:x}"'


# observed: the 416 error page is exactly 197 bytes (nginx's page length); the
# Go handler pins that number itself in TestRangeNotSatisfiableBodyLen.
RANGE_416_BODY_LEN = 197
CONTENT_TYPE_HTML = "text/html"

# observed: If-Modified-Since is ignored -> 200 (the response has no
# Last-Modified to compare against).
IGNORED_IF_MODIFIED_SINCE = "Wed, 21 Oct 2015 07:28:00 GMT"

# observed 2026-10-21, GET on the current build, body non-empty:
#   hls      master/index/iframes are m3u8; .ts segments are video/MP2T
#   hlsfmp4  force fMP4: video tracks video/mp4, audio tracks audio/mp4
#   dash     MPD application/dash+xml; fMP4 video/mp4; WebM video/audio/webm
#   vtt      text/vtt for both protocols
CONTENT_TYPE_CASES = [
    pytest.param("hls", "avc_aac.mp4", "master.m3u8", "application/vnd.apple.mpegurl", id="hls-master"),
    pytest.param("hls", "avc_aac.mp4", "index-v1-a1.m3u8", "application/vnd.apple.mpegurl", id="hls-index"),
    pytest.param("hls", "avc_aac.mp4", "iframes-v1-a1.m3u8", "application/vnd.apple.mpegurl", id="hls-iframes"),
    pytest.param("hls", "avc_aac.mp4", "seg-1-v1-a1.ts", "video/MP2T", id="hls-ts-video"),
    pytest.param("hls", "avc_aac.mp4", "seg-1-a1.ts", "video/MP2T", id="hls-ts-audio"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "master.m3u8", "application/vnd.apple.mpegurl", id="hlsfmp4-master"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "index-v1-a1.m3u8", "application/vnd.apple.mpegurl", id="hlsfmp4-index"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "init-v1-a1.mp4", "video/mp4", id="hlsfmp4-init-video"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "seg-1-v1-a1.m4s", "video/mp4", id="hlsfmp4-seg-video"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "init-a1.mp4", "audio/mp4", id="hlsfmp4-init-audio"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "seg-1-a1.m4s", "audio/mp4", id="hlsfmp4-seg-audio"),
    pytest.param("dash", "avc_aac.mp4", "manifest.mpd", "application/dash+xml", id="dash-manifest"),
    pytest.param("dash", "avc_aac.mp4", "init-v1-x3.mp4", "video/mp4", id="dash-init-video"),
    pytest.param("dash", "avc_aac.mp4", "fragment-1-v1-x3.m4s", "video/mp4", id="dash-frag-video"),
    pytest.param("dash", "avc_aac.mp4", "init-a1-x3.mp4", "audio/mp4", id="dash-init-audio"),
    pytest.param("dash", "avc_aac.mp4", "fragment-1-a1-x3.m4s", "audio/mp4", id="dash-frag-audio"),
    pytest.param("dash", "vp9_opus.mkv", "init-v1-x3.webm", "video/webm", id="dash-webm-init-video"),
    pytest.param("dash", "vp9_opus.mkv", "fragment-1-v1-x3.webm", "video/webm", id="dash-webm-frag-video"),
    pytest.param("dash", "vp9_opus.mkv", "init-a1-x3.webm", "audio/webm", id="dash-webm-init-audio"),
    pytest.param("dash", "vp9_opus.mkv", "fragment-1-a1-x3.webm", "audio/webm", id="dash-webm-frag-audio"),
    pytest.param("hls", "subs_en.vtt", "index.m3u8", "application/vnd.apple.mpegurl", id="hls-subtitle-index"),
    pytest.param("hls", "subs_en.vtt", "seg-1.vtt", "text/vtt", id="hls-vtt"),
    pytest.param("hlsfmp4", "subs_en.vtt", "seg-1.vtt", "text/vtt", id="hlsfmp4-vtt"),
    pytest.param("dash", "subs_en.vtt", "manifest.mpd", "application/dash+xml", id="dash-subtitle-manifest"),
    pytest.param("dash", "subs_en.vtt", "sub-.vtt", "text/vtt", id="dash-vtt"),
]

# Representative artifact kinds for HEAD parity and range checks.
ARTIFACT_CASES = [
    pytest.param("hls", "avc_aac.mp4", "master.m3u8", id="hls-master"),
    pytest.param("hls", "avc_aac.mp4", "index-v1-a1.m3u8", id="hls-index"),
    pytest.param("hls", "avc_aac.mp4", "seg-1-v1-a1.ts", id="hls-ts-segment"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "init-v1-a1.mp4", id="hlsfmp4-init"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "seg-1-v1-a1.m4s", id="hlsfmp4-segment"),
    pytest.param("dash", "avc_aac.mp4", "manifest.mpd", id="dash-manifest"),
    pytest.param("dash", "avc_aac.mp4", "init-v1-x3.mp4", id="dash-init"),
    pytest.param("hls", "subs_en.vtt", "seg-1.vtt", id="vtt-segment"),
]

# observed: grammar errors are 400 for every malformed name except a segment
# that parses but finds no stream, which is VOD_NO_STREAMS -> 404 (reference
# error_map). Track masks filter by type: -v9-a1 still serves the audio
# rendition (200), so the "no surviving track" case needs both types absent
# (-v9-a9). See test_a8_track_masks_filter rather than validate.
GRAMMAR_ERROR_CASES = [
    pytest.param("hls", "avc_aac.mp4", "seg-0-v1-a1.ts", BAD_REQUEST, id="seg-zero-ts"),
    pytest.param("hls", "avc_aac.mp4", "seg-0-v1-a1.m4s", BAD_REQUEST, id="seg-zero-m4s"),
    pytest.param("hls", "subs_en.vtt", "seg-0.vtt", BAD_REQUEST, id="seg-zero-vtt"),
    pytest.param("hls", "avc_aac.mp4", "seg--1-v1-a1.ts", BAD_REQUEST, id="seg-negative"),
    pytest.param("hls", "avc_aac.mp4", "foo.bin", BAD_REQUEST, id="unknown-extension"),
    pytest.param("hls", "avc_aac.mp4", "master.txt", BAD_REQUEST, id="known-prefix-wrong-extension"),
    pytest.param("hls", "avc_aac.mp4", "unknown.m3u8", BAD_REQUEST, id="unknown-m3u8"),
    pytest.param("hls", "avc_aac.mp4", "manifest.mpd", BAD_REQUEST, id="dash-artifact-on-hls"),
    pytest.param("dash", "avc_aac.mp4", "index-v1-a1.m3u8", BAD_REQUEST, id="hls-artifact-on-dash"),
    pytest.param("hls", "avc_aac.mp4", "index-v9-a9.m3u8", BAD_REQUEST, id="no-track-manifest"),
    pytest.param("hls", "avc_aac.mp4", "seg-1-v9-a9.ts", NOT_FOUND, id="no-track-segment"),
    pytest.param("hlsfmp4", "avc_aac.mp4", "init-v9-a9.mp4", BAD_REQUEST, id="no-track-init"),
    pytest.param("dash", "avc_aac.mp4", "fragment-1-v9-a9-x3.m4s", NOT_FOUND, id="no-track-fragment"),
    pytest.param("dash", "avc_aac.mp4", "manifest-v9-a9.mpd", BAD_REQUEST, id="no-track-mpd"),
    pytest.param("hls", "avc_aac.mp4", "seg-5-v1-a1.ts", NOT_FOUND, id="segment-past-end"),
    pytest.param("dash", "avc_aac.mp4", "fragment-5-v1-x3.m4s", NOT_FOUND, id="dash-fragment-past-end"),
]

# observed: a single absent track index is a filter, not an error. -v9 leaves
# only the audio track, -a9 leaves only the video track, and both serve 200.
TRACK_FILTER_CASES = [
    pytest.param("hls", "avc_aac.mp4", "index-v9-a1.m3u8", id="absent-video-keeps-audio"),
    pytest.param("hls", "avc_aac.mp4", "seg-1-v9-a1.ts", id="absent-video-segment-keeps-audio"),
    pytest.param("hls", "avc_aac.mp4", "index-v1-a9.m3u8", id="absent-audio-keeps-video"),
    pytest.param("hls", "avc_aac.mp4", "seg-1-v1-a9.ts", id="absent-audio-segment-keeps-video"),
]

# observed: cheap artifacts for the keep-alive loop.
KEEPALIVE_CASES = [
    ("hls", "avc_aac.mp4", "master.m3u8"),
    ("hls", "avc_aac.mp4", "index-v1-a1.m3u8"),
    ("hls", "avc_aac.mp4", "seg-1-v1-a1.ts"),
    ("dash", "avc_aac.mp4", "manifest.mpd"),
    ("hls", "subs_en.vtt", "seg-1.vtt"),
]


def _describe(resp) -> str:
    return (
        f"{resp.method} {resp.url} -> {resp.status} len={len(resp.body)} "
        f"content-type={resp.header('content-type')!r}"
    )


def _fail(resp) -> str:
    return f"{_describe(resp)} body={resp.body[:120]!r}: {resp.curl()}"


def _cache_headers(resp) -> dict[str, str | None]:
    return {name: resp.header(name) for name in FORBIDDEN_CACHE_HEADERS if resp.header(name) is not None}


# ---------------------------------------------------------------------------
# A1 -- content types
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("proto,file,artifact,expected", CONTENT_TYPE_CASES)
def test_a1_content_type(
    proto: str, file: str, artifact: str, expected: str, client: Client, grammar: Grammar
) -> None:
    """Every artifact kind carries its pinned Content-Type and a real body."""
    resp = client.get(grammar.url(proto, file, artifact))
    assert resp.status == OK, _fail(resp)
    assert resp.header("content-type") == expected, _fail(resp)
    assert resp.body, f"200 with an empty body: {_fail(resp)}"


# ---------------------------------------------------------------------------
# A2 -- HEAD parity
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("proto,file,artifact", ARTIFACT_CASES)
def test_a2_head_matches_get(proto: str, file: str, artifact: str, client: Client, grammar: Grammar) -> None:
    """HEAD returns GET's status and headers, no body, the same length."""
    url = grammar.url(proto, file, artifact)
    get_resp = client.get(url)
    head_resp = client.head(url)

    assert get_resp.status == OK, _fail(get_resp)
    assert head_resp.status == get_resp.status, _fail(head_resp)
    assert head_resp.body == b"", f"HEAD returned a body: {_fail(head_resp)}"
    assert head_resp.header("content-length") == str(len(get_resp.body)), _fail(head_resp)
    assert int(head_resp.header("content-length")) == len(get_resp.body)

    # Date is per-response; every other header must be identical.
    get_headers = {k: v for k, v in get_resp.headers.items() if k != "date"}
    head_headers = {k: v for k, v in head_resp.headers.items() if k != "date"}
    assert head_headers == get_headers, f"HEAD headers differ from GET: {head_resp.curl()}"


# ---------------------------------------------------------------------------
# A3 -- Range
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("proto,file,artifact", ARTIFACT_CASES)
def test_a3_range(
    proto: str, file: str, artifact: str, client: Client, grammar: Grammar
) -> None:
    """206 bodies are the live slice of the full body; 416 carries bytes */len."""
    url = grammar.url(proto, file, artifact)
    full = client.get(url)
    assert full.status == OK, _fail(full)
    length = len(full.body)
    assert length > 64, f"fixture too small for range checks: {_fail(full)}"
    etag = etag_for(length)

    spans = [(0, 9), (7, 42), (length - 7, length - 1)] if length > 64 else []
    spans = [(start, end) for start, end in spans if start <= end]
    for start, end in spans:
        resp = client.get(url, headers={"Range": f"bytes={start}-{end}"})
        assert resp.status == PARTIAL_CONTENT, _fail(resp)
        assert resp.header("content-range") == f"bytes {start}-{end}/{length}", _fail(resp)
        assert resp.body == full.body[start : end + 1], f"206 is not the live slice: {_fail(resp)}"
        assert resp.header("content-length") == str(end - start + 1), _fail(resp)
        assert int(resp.header("content-length")) == len(resp.body)
        assert resp.header(ETAG_HEADER) == etag, _fail(resp)
        assert resp.header(ACCEPT_RANGES_HEADER) is None, _fail(resp)
        assert resp.header(CORS_HEADER) == CORS_ORIGIN, _fail(resp)

    opened = client.get(url, headers={"Range": "bytes=5-"})
    assert opened.status == PARTIAL_CONTENT, _fail(opened)
    assert opened.header("content-range") == f"bytes 5-{length - 1}/{length}", _fail(opened)
    assert opened.body == full.body[5:], f"open-ended 206 is not the live slice: {_fail(opened)}"

    suffix = client.get(url, headers={"Range": "bytes=-7"})
    assert suffix.status == PARTIAL_CONTENT, _fail(suffix)
    assert suffix.header("content-range") == f"bytes {length - 7}-{length - 1}/{length}", _fail(suffix)
    assert suffix.body == full.body[-7:], f"suffix 206 is not the live slice: {_fail(suffix)}"

    past_eof = client.get(url, headers={"Range": f"bytes={length}-"})
    assert past_eof.status == RANGE_NOT_SATISFIABLE, _fail(past_eof)
    assert past_eof.header("content-range") == f"bytes */{length}", _fail(past_eof)
    assert past_eof.header(ETAG_HEADER) is None, _fail(past_eof)
    assert past_eof.header("content-type") == CONTENT_TYPE_HTML, _fail(past_eof)
    assert len(past_eof.body) == RANGE_416_BODY_LEN, _fail(past_eof)
    assert past_eof.header("content-length") == str(RANGE_416_BODY_LEN), _fail(past_eof)


# ---------------------------------------------------------------------------
# A4 -- conditional requests
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "proto,file,artifact",
    [
        pytest.param("hls", "avc_aac.mp4", "master.m3u8", id="manifest"),
        pytest.param("hls", "avc_aac.mp4", "seg-1-v1-a1.ts", id="segment"),
    ],
)
def test_a4_conditional(proto: str, file: str, artifact: str, client: Client, grammar: Grammar) -> None:
    """If-None-Match/If-Range semantics pinned; If-Modified-Since ignored."""
    url = grammar.url(proto, file, artifact)
    full = client.get(url)
    assert full.status == OK, _fail(full)
    etag = full.header(ETAG_HEADER)
    assert etag == etag_for(len(full.body)), _fail(full)

    not_modified = client.get(url, headers={"If-None-Match": etag})
    assert not_modified.status == NOT_MODIFIED, _fail(not_modified)
    assert not_modified.body == b"", f"304 returned a body: {_fail(not_modified)}"
    assert not_modified.header(ETAG_HEADER) == etag, _fail(not_modified)
    assert not_modified.header(CORS_HEADER) == CORS_ORIGIN, _fail(not_modified)
    assert not_modified.header("content-type") is None, _fail(not_modified)
    assert not_modified.header("content-length") is None, _fail(not_modified)

    star = client.get(url, headers={"If-None-Match": "*"})
    assert star.status == NOT_MODIFIED, _fail(star)

    bogus = client.get(url, headers={"If-None-Match": '"bogus"'})
    assert bogus.status == OK, _fail(bogus)
    assert bogus.body == full.body, f"bogus If-None-Match did not return the full body: {_fail(bogus)}"

    ignored = client.get(url, headers={"If-Modified-Since": IGNORED_IF_MODIFIED_SINCE})
    assert ignored.status == OK, _fail(ignored)
    assert ignored.body == full.body, f"If-Modified-Since was not ignored: {_fail(ignored)}"

    matched = client.get(url, headers={"Range": "bytes=0-9", "If-Range": etag})
    assert matched.status == PARTIAL_CONTENT, _fail(matched)
    assert matched.header("content-range") == f"bytes 0-9/{len(full.body)}", _fail(matched)
    assert matched.body == full.body[:10], f"If-Range match is not the live slice: {_fail(matched)}"

    stale = client.get(url, headers={"Range": "bytes=0-9", "If-Range": '"stale"'})
    assert stale.status == OK, _fail(stale)
    assert stale.body == full.body, f"stale If-Range did not fall back to 200 full: {_fail(stale)}"


# ---------------------------------------------------------------------------
# A5 -- framing
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("proto,file,artifact", ARTIFACT_CASES)
def test_a5_content_length_matches_bytes(
    proto: str, file: str, artifact: str, client: Client, grammar: Grammar
) -> None:
    """A non-HEAD 2xx body is exactly the declared Content-Length."""
    resp = client.get(grammar.url(proto, file, artifact))
    assert resp.status == OK, _fail(resp)
    declared = resp.header("content-length")
    assert declared is not None, f"200 without Content-Length: {_fail(resp)}"
    assert int(declared) == len(resp.body), _fail(resp)


def test_a5_twenty_requests_on_one_keepalive_connection(
    vod_server, grammar: Grammar
) -> None:
    """Twenty requests reuse one HTTP/1.1 connection, all framed correctly.

    If the server closed the connection after a response, the next request
    would fail on the same socket rather than return 200.
    """
    paths = [urlsplit(grammar.url(proto, file, artifact)).path for proto, file, artifact in KEEPALIVE_CASES]
    with contract.connection_for(vod_server.base_url, timeout=30.0) as conn:
        for index in range(20):
            path = paths[index % len(paths)]
            resp = conn.request("GET", path)
            assert resp.status == OK, _fail(resp)
            assert resp.header("content-length") is not None, _fail(resp)
            assert int(resp.header("content-length")) == len(resp.body), _fail(resp)
            assert resp.body, f"empty 200 body: {_fail(resp)}"


# ---------------------------------------------------------------------------
# A6 -- methods
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("method", ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"])
def test_a6_non_get_methods_are_405(method: str, client: Client, grammar: Grammar) -> None:
    """Only GET and HEAD serve; every other method is 405 with no Allow."""
    resp = client.request(method, grammar.url("hls", "avc_aac.mp4", "master.m3u8"))
    assert resp.status == METHOD_NOT_ALLOWED, _fail(resp)
    assert resp.header("allow") is None, f"{method} grew an Allow header: {_fail(resp)}"


def test_a6_get_and_head_still_serve(client: Client, grammar: Grammar) -> None:
    url = grammar.url("hls", "avc_aac.mp4", "master.m3u8")
    get_resp = client.get(url)
    head_resp = client.head(url)
    assert get_resp.status == OK, _fail(get_resp)
    assert head_resp.status == OK, _fail(head_resp)
    assert get_resp.body.startswith(b"#EXTM3U"), _fail(get_resp)


# ---------------------------------------------------------------------------
# A7 -- traversal and bad paths
# ---------------------------------------------------------------------------


def _bad_path_cases(grammar: Grammar) -> list[tuple[str, str, int]]:
    """Bad request-targets derived from the grammar's own artifact path.

    The directory comes from ``grammar.url`` so no test hard-codes ``/local/``
    or the v2 prefix.
    """
    base = urlsplit(grammar.url("hls", "avc_aac.mp4", "master.m3u8")).path
    directory, filename, artifact = base.rsplit("/", 2)

    def encode(proto: str, file: str, artifact_name: str) -> str:
        return urlsplit(grammar.url(proto, file, artifact_name)).path

    return [
        # observed: path.Clean removes the dot segments; the remainder is not a
        # three/ five-segment route, so no location matches -> 404.
        ("traversal", f"{directory}/../../../../etc/passwd", NOT_FOUND),
        ("encoded-dot-dot", f"{directory}/%2e%2e/%2e%2e/%2e%2e/etc/passwd", NOT_FOUND),
        ("encoded-slash", f"{directory}/..%2F..%2F..%2Fetc%2Fpasswd", NOT_FOUND),
        ("backslash", f"{directory}/..\\..\\etc\\passwd", NOT_FOUND),
        # observed on the stage-2b grammar build (c8aef0b): empty path segments
        # are refused, so both duplicate-slash forms are 404. (The previous
        # parser ran path.Clean and served the first form with 200; the plan
        # allows 404/400, and the pin follows the current build.)
        ("double-slash-collapses", f"{directory}//{filename}/{artifact}", NOT_FOUND),
        ("double-slash-empty-file", f"{directory}//{artifact}", NOT_FOUND),
        # observed: a NUL in the file component fails to open (404); in the
        # artifact name the tokenizer calls it unidentified (400).
        ("nul-in-file-name", encode("hls", "\x00", artifact), NOT_FOUND),
        ("nul-in-artifact", encode("hls", filename, "ma\x00ster.m3u8"), BAD_REQUEST),
        # observed: "." and ".." clean away and leave a shorter route -> 404.
        ("file-name-dot-dot", encode("hls", "..", artifact), NOT_FOUND),
        ("file-name-dot", encode("hls", ".", artifact), NOT_FOUND),
        ("five-thousand-char-name", encode("hls", "a" * 5000, artifact), NOT_FOUND),
        ("unknown-file", encode("hls", "nope.mp4", artifact), NOT_FOUND),
        ("directory-name", encode("hls", "hls", artifact), NOT_FOUND),
        ("document-root", "/", NOT_FOUND),
    ]


def _fresh_get(vod_server, path: str):
    """GET ``path`` on a new connection.

    These requests are pathological on purpose; the server may answer one and
    close the connection (observed: the 400 for a NUL artifact does), so the
    bad-path checks must not depend on keep-alive.
    """
    with contract.connection_for(vod_server.base_url) as conn:
        return conn.request("GET", path)


def test_a7_bad_paths_never_leak(vod_server, grammar: Grammar) -> None:
    """Every traversal/bad path is a pinned 4xx and never carries media bytes."""
    for label, path, expected in _bad_path_cases(grammar):
        resp = _fresh_get(vod_server, path)
        assert resp.status == expected, f"{label}: {_fail(resp)}"
        leaked = contract.has_marker(resp.body)
        assert leaked is None, f"{label}: error body leaked {leaked!r}: {_fail(resp)}"
        assert b"root:" not in resp.body, f"{label}: error body mentions root: {_fail(resp)}"


# ---------------------------------------------------------------------------
# A8 -- grammar errors
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("proto,file,artifact,expected", GRAMMAR_ERROR_CASES)
def test_a8_grammar_errors(
    proto: str, file: str, artifact: str, expected: int, client: Client, grammar: Grammar
) -> None:
    """Malformed artifact names are 400; a parsed-but-unservable segment is 404."""
    resp = client.get(grammar.url(proto, file, artifact))
    assert resp.status == expected, _fail(resp)
    assert contract.has_marker(resp.body) is None, f"error body leaked media: {_fail(resp)}"


@pytest.mark.parametrize("proto,file,artifact", TRACK_FILTER_CASES)
def test_a8_track_masks_filter_rather_than_validate(
    proto: str, file: str, artifact: str, client: Client, grammar: Grammar
) -> None:
    """Observed (plan said 404/400 for -v9/-a9): an absent index is filtered.

    ``-v9`` or ``-a9`` sets a mask bit no track has; the other media type is
    still served, so the response is 200. The plan's "nonexistent track ->
    404 or 400" is the -v9-a9 case, pinned in ``GRAMMAR_ERROR_CASES``.
    """
    resp = client.get(grammar.url(proto, file, artifact))
    assert resp.status == OK, _fail(resp)
    assert resp.body, f"filtered rendition is empty: {_fail(resp)}"


# ---------------------------------------------------------------------------
# A9 -- survives abuse
# ---------------------------------------------------------------------------


def test_a9_survives_abuse(vod_server, client: Client, grammar: Grammar) -> None:
    """A battery of bad requests and aborted sockets leaves a working server."""
    master = grammar.url("hls", "avc_aac.mp4", "master.m3u8")
    segment_path = urlsplit(grammar.url("hls", "avc_aac.mp4", "seg-1-v1-a1.ts")).path
    master_path = urlsplit(master).path

    for _, path, _ in _bad_path_cases(grammar):
        _fresh_get(vod_server, path)
    with contract.connection_for(vod_server.base_url) as conn:
        for method in ("POST", "PUT", "DELETE", "PATCH", "OPTIONS"):
            conn.request(method, master_path)
        for method in ("GET", "HEAD"):
            conn.request(method, master_path)

    parts = urlsplit(vod_server.base_url)
    assert parts.hostname is not None
    port = parts.port or 80
    for _ in range(10):
        sock = socket.create_connection((parts.hostname, port), timeout=5)
        # RST on close: the server must see the client vanish mid-response.
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        sock.sendall(
            f"GET {segment_path} HTTP/1.1\r\nHost: {parts.hostname}:{port}\r\n\r\n".encode()
        )
        sock.close()
    for _ in range(5):
        sock = socket.create_connection((parts.hostname, port), timeout=5)
        sock.sendall(b"GET " + segment_path.encode()[:12])  # truncated request line
        sock.close()

    recovered = client.get(master)
    assert recovered.status == OK, f"server did not recover: {_fail(recovered)}"
    assert recovered.body.startswith(b"#EXTM3U"), _fail(recovered)
    segment = client.get(grammar.url("hls", "avc_aac.mp4", "seg-1-v1-a1.ts"))
    assert segment.status == OK, f"server did not recover: {_fail(segment)}"
    assert segment.body, f"empty segment after abuse: {_fail(segment)}"


# ---------------------------------------------------------------------------
# A10 -- headers pinned
# ---------------------------------------------------------------------------


def test_a10_headers_pinned(client: Client, grammar: Grammar) -> None:
    """CORS on 2xx/206/304 and no cache headers; ETag/Accept-Ranges pinned."""
    url = grammar.url("hls", "avc_aac.mp4", "master.m3u8")

    full = client.get(url)
    assert full.status == OK, _fail(full)
    assert full.header(CORS_HEADER) == CORS_ORIGIN, _fail(full)
    assert full.header(ACCEPT_RANGES_HEADER) == ACCEPT_RANGES_BYTES, _fail(full)
    assert full.header(ETAG_HEADER) == etag_for(len(full.body)), _fail(full)
    assert _cache_headers(full) == {}, f"cache headers appeared: {_fail(full)}"

    partial = client.get(url, headers={"Range": "bytes=0-9"})
    assert partial.status == PARTIAL_CONTENT, _fail(partial)
    assert partial.header(CORS_HEADER) == CORS_ORIGIN, _fail(partial)
    assert partial.header(ACCEPT_RANGES_HEADER) is None, _fail(partial)
    assert partial.header(ETAG_HEADER) == etag_for(len(full.body)), _fail(partial)
    assert _cache_headers(partial) == {}, f"cache headers appeared: {_fail(partial)}"

    not_modified = client.get(url, headers={"If-None-Match": full.header(ETAG_HEADER)})
    assert not_modified.status == NOT_MODIFIED, _fail(not_modified)
    assert not_modified.header(CORS_HEADER) == CORS_ORIGIN, _fail(not_modified)
    assert not_modified.header(ETAG_HEADER) == etag_for(len(full.body)), _fail(not_modified)
    assert _cache_headers(not_modified) == {}, f"cache headers appeared: {_fail(not_modified)}"
    assert not_modified.body == b"", _fail(not_modified)
