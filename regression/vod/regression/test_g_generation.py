"""Group G -- API-generation tests (plan §3, RW8) against the v2 grammar.

Group G is v2-only: it asks whether the *shipped binary* serves the new
``/<proto>/<id>/<artifact>`` grammar, keeps every manifest self-contained
(relative URLs), enforces the bearer authorizer on every artifact shape, and
treats IDs as exact, percent-decoded path segments.  Under
``--grammar legacy`` the module skips (the legacy prefix belongs to group A/D;
the spawned binary's shim is intentionally not re-tested here).

Observed on vod bda0ebc (2026-10-21), v2 grammar, relative manifests:

* G1: every corpus file answers its group-B status on all three protocols
  (the table is imported, not duplicated); every 200 crawls cleanly, except
  ``subs_en.vtt``'s MPD, which the strict parser rejects (G8, bandwidth="0"),
  so that one is checked by fetching its BaseURL.
* G2: artifact addresses are bare file names.  The MPD still carries
  ``xmlns:xsi``/``xsi:schemaLocation`` URIs; those are XML schema identifiers,
  not artifact addresses, so the test checks every artifact-bearing field
  (BaseURL/Location text, ``media``/``initialization``/``sourceURL``/``index``/
  ``href`` attributes, HLS URI lines and ``URI="..."`` attributes).
* G3: without a token 401, with a wrong token 403, with the token 200 (206 for
  Range, headers-only 200 for HEAD) for master, media playlist, init and
  segment alike; refusal bodies are ``Unauthorized``/``Forbidden`` only.
* G4: ``a file.mp4``, ``ünïcode-视频.mp4`` and ``100%.mp4`` serve when
  percent-encoded; empty IDs, ``.``/``..``, an escaped ``..`` and an escaped
  slash are 404; an upper-case spelling is a different item on a
  case-sensitive filesystem (the test skips with a probe on case-insensitive
  volumes, which is what tmp_path is on this machine).
* G5: the handler mounts under a nested prefix (``/edge/vod/v1``) behind a
  prefix-stripping proxy; Range and HEAD survive the extra hop unchanged.

Mutation checks (each test names the change that makes it red in its
docstring).  One fault per group is enough: remove the v2 route (G1), have the
proxy rewrite one manifest URL to an absolute URL (G2), skip the authorizer for
HEAD or Range requests (G3), lower-case the ID before opening it (G4), or make
the proxy forward the mount prefix instead of stripping it (G5).
"""

from __future__ import annotations

import os
import re
import shutil
import time
import xml.etree.ElementTree as ET
from pathlib import Path
from urllib.parse import quote, urljoin

import httpx
import pytest

from regression.harness import contract
from regression.harness.client import Client, Resp
from regression.harness.crawl import crawl
from regression.harness.grammar import Grammar
from regression.harness.prefixproxy import PrefixProxy
from regression.harness.server import VodServer
from regression.test_b_manifests import MATRIX, cell_param

pytestmark = [pytest.mark.regression]

OK = 200
PARTIAL = 206
UNAUTHORIZED = 401
FORBIDDEN = 403
NOT_FOUND = 404

PROTOS = ("hls", "hlsfmp4", "dash")
CORPUS_CELLS = [
    cell_param(fixture, proto)
    for fixture, row in MATRIX.items()
    for proto in PROTOS
]
SERVED_CELLS = [
    pytest.param(fixture, proto, id=f"{fixture}-{proto}")
    for fixture, row in MATRIX.items()
    for proto in PROTOS
    if row[proto] == OK
]

# Cells crawled through the foreign-Host client and both proxy mounts: one per
# container (TS/fMP4/MP4/WebM), one multi-audio, one HEVC, one DASH-only codec.
CRAWL_CELLS = (
    ("avc_aac.mp4", "hls"),
    ("avc_aac_2audio.mp4", "hlsfmp4"),
    ("avc_aac.mp4", "dash"),
    ("hevc_aac.mp4", "dash"),
    ("vp9_opus.mkv", "dash"),
)

FOREIGN_HOST = "media.example.test"
AUTH_TOKEN = "s3cret"
WRONG_TOKEN = "not-the-token"


# ---------------------------------------------------------------------------
# Shared helpers
# ---------------------------------------------------------------------------


@pytest.fixture(autouse=True)
def _v2_grammar_only(request: pytest.FixtureRequest) -> None:
    """Skip the whole module under ``--grammar legacy`` (group G is v2-only)."""
    kind = request.config.getoption("--grammar")
    if kind != "v2":
        pytest.skip(
            f"group G tests the /<proto>/<id>/<artifact> grammar; "
            f"run with --grammar v2 (got {kind!r})"
        )


def _describe(resp: Resp) -> str:
    """One-line summary for assertion messages (the Client's Resp has no helper)."""
    return (
        f"{resp.method} {resp.url} -> {resp.status} "
        f"len={len(resp.body)} content-type={resp.header('content-type')!r}"
    )


def _assert_clean_error(
    resp: Resp, label: str, root: Path | None = None, token: str | None = None
) -> None:
    """A refusal must be short text: no media bytes, no storage path, no secret."""
    assert resp.status >= 400, f"{label}: expected an error status, got {_describe(resp)}"
    assert resp.body, f"{label}: empty error body"
    marker = contract.has_marker(resp.body)
    assert marker is None, f"{label}: error body leaked {marker!r}: {resp.body[:200]!r}"
    text = resp.body.decode("utf-8", "replace")
    assert "root:" not in text, f"{label}: parser diagnostic in the body: {text!r}"
    if root is not None:
        assert str(root) not in text, f"{label}: body leaks the content root: {text!r}"
    if token is not None:
        assert token not in text, f"{label}: body leaks the token: {text!r}"


def _assert_relative(literal: str, where: str) -> None:
    """An artifact address must be a bare, relative sibling file name."""
    assert literal, f"{where}: empty URL literal"
    assert "://" not in literal, f"{where}: absolute URL literal {literal!r}"
    assert not literal.startswith("//"), f"{where}: scheme-relative URL literal {literal!r}"
    assert not literal.startswith("/"), f"{where}: leading-slash URL literal {literal!r}"


_MPD_URL_ATTRIBUTES = frozenset({"media", "initialization", "sourceURL", "index", "href"})
_HLS_URI_ATTRIBUTE = re.compile(r'URI="([^"]*)"')


def _artifact_literals(resp: Resp, proto: str) -> list[str]:
    """Every artifact address in a manifest body, verbatim.

    HLS: non-comment lines and ``URI="..."`` attributes.  DASH: ``BaseURL`` /
    ``Location`` element text and the usual URL-bearing attributes.  XML
    namespace URIs and ``xsi:schemaLocation`` are deliberately not collected:
    they identify the schema, not a playable artifact.
    """
    text = resp.body.decode("utf-8")
    literals: list[str] = []
    if proto in ("hls", "hlsfmp4"):
        for line in text.splitlines():
            stripped = line.strip()
            if not stripped:
                continue
            if stripped.startswith("#"):
                literals.extend(_HLS_URI_ATTRIBUTE.findall(stripped))
            else:
                literals.append(stripped)
        return literals

    root = ET.fromstring(text)
    for element in root.iter():
        tag = element.tag.rsplit("}", 1)[-1]
        for name, value in element.attrib.items():
            if name.rsplit("}", 1)[-1] in _MPD_URL_ATTRIBUTES:
                literals.append(value)
        if tag in ("BaseURL", "Location") and element.text and element.text.strip():
            literals.append(element.text.strip())
    return literals


def _link_or_copy(source: Path, target: Path) -> None:
    """Hardlink ``source`` to ``target``; copy when the filesystems differ."""
    try:
        os.link(source, target)
    except OSError:
        shutil.copyfile(source, target)


def _spawn(binary: Path | None, root: Path, *, ready_path: str) -> contract.VodProcess:
    assert binary is not None, "spawn mode needs a built binary"
    proc = contract.VodProcess(binary, root, ready_path=ready_path)
    try:
        proc.wait_ready()
    except BaseException:
        proc.close()
        raise
    return proc


def _spawn_with_auth(
    binary: Path | None, root: Path, ready_path: str, token: str
) -> contract.VodProcess:
    """Spawn with ``-auth-token`` and wait ready using the token.

    ``VodProcess.wait_ready`` sends no headers, so token mode cannot use it.
    """
    assert binary is not None, "spawn mode needs a built binary"
    proc = contract.VodProcess(
        binary, root, ready_path=None, extra_args=("-auth-token", token)
    )
    deadline = time.monotonic() + 20.0
    try:
        while time.monotonic() < deadline:
            if proc.proc.poll() is not None:
                raise AssertionError(
                    f"vod exited with code {proc.proc.returncode} before becoming ready\n"
                    f"stderr:\n{proc.stderr_text()}"
                )
            try:
                with Client(proc.base_url, timeout=2.0,
                            headers={"Authorization": f"Bearer {token}"}) as http:
                    if http.get(ready_path).status == OK:
                        return proc
            except httpx.HTTPError:
                pass
            time.sleep(0.05)
        raise AssertionError(
            f"vod did not answer {ready_path} with a valid token within 20s\n"
            f"stderr:\n{proc.stderr_text()}"
        )
    except BaseException:
        proc.close()
        raise


# ---------------------------------------------------------------------------
# G1 -- the new grammar serves the whole corpus
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.parametrize(("fixture", "proto"), CORPUS_CELLS)
def test_g1_new_grammar_serves_every_corpus_file(
    client: Client, grammar: Grammar, fixture: str, proto: str
) -> None:
    """``/<proto>/<id>/<artifact>`` answers the group-B status for every file.

    A 200 is only accepted after the manifest's own URLs have been crawled (the
    payload is *served*, not merely routed); a refusal must be a clean error.
    Mutation: put the stage-2a ``/local/<proto>/content/`` prefix back into
    ``splitPath`` -- every request here becomes a 404 and the status assertion
    fires.  Mutation: drop the id from the artifact resolution -- the 200s turn
    into 404s in the crawl.
    """
    resp = client.get(grammar.manifest(proto, fixture))
    expected = MATRIX[fixture][proto]
    assert resp.status == expected, (
        f"{fixture} {proto}: expected {expected}, got {resp.status}: {resp.curl()}"
    )
    if expected != OK:
        _assert_clean_error(resp, f"{fixture} {proto}")
        return

    assert resp.body, f"{fixture} {proto}: 200 with an empty manifest: {resp.curl()}"
    if fixture == "subs_en.vtt" and proto == "dash":
        # The strict MPD parser rejects vod's text Representation
        # (bandwidth="0"; G8), so fetch the BaseURL it names directly.
        literals = _artifact_literals(resp, proto)
        assert literals, f"{fixture} {proto}: MPD names no subtitle URL"
        subtitle = client.get(urljoin(resp.url, literals[0]))
        assert subtitle.status == OK, f"{fixture} {proto}: {subtitle.curl()}"
        assert subtitle.body.startswith(b"WEBVTT"), (
            f"{fixture} {proto}: subtitle body is not WebVTT: {subtitle.body[:40]!r}"
        )
        return

    crawled = crawl(client, resp.url)
    assert crawled.renditions, f"{fixture} {proto}: manifest references no rendition"
    failures = crawled.failures()
    assert not failures, f"{fixture} {proto}: crawl contract violation:\n" + "\n".join(failures)


@pytest.mark.p0
def test_g1_unknown_prefix_is_404(client: Client) -> None:
    """Only the three-segment v2 shape routes; anything else is a clean 404.

    The spawned binary runs the legacy shim by default, so the old
    ``/local/<proto>/content/<id>/<artifact>`` shape is deliberately not
    asserted here (group A/D own it).  An unknown first segment, a missing
    artifact, an extra segment and a plausible-but-unstripped mount prefix must
    all miss the router.

    Mutation: make the router fall back to file-name-only resolution (ignore
    the proto/unknown segment) and one of these answers 200.
    """
    paths = [
        "/bogus/avc_aac.mp4/master.m3u8",
        "/hlsx/avc_aac.mp4/master.m3u8",
        "/avc_aac.mp4/master.m3u8",
        "/hls/avc_aac.mp4",
        "/hls/avc_aac.mp4/nested/master.m3u8",
        "/video/hls/avc_aac.mp4/master.m3u8",
    ]
    for path in paths:
        resp = client.get(path)
        assert resp.status == NOT_FOUND, (
            f"{path}: expected 404 from the router, got {resp.status}: {resp.curl()}"
        )
        _assert_clean_error(resp, path)


# ---------------------------------------------------------------------------
# G2 -- relative manifests, foreign Host, prefix proxy
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.parametrize(("fixture", "proto"), SERVED_CELLS)
def test_g2_manifests_carry_only_relative_urls(
    client: Client, grammar: Grammar, fixture: str, proto: str
) -> None:
    """Every artifact address in a served manifest is a bare file name.

    The client resolves literals against the manifest URL, exactly like a
    player, so an absolute or root-relative literal would still "work" for a
    client that happened to be talking to the origin.  The point here is that
    the manifest does not depend on the origin or mount path at all.

    Mutation: emit one URL with the old ``http://<host>/local/...`` form (or a
    leading slash) and the corresponding literal assertion fires.
    """
    resp = client.get(grammar.manifest(proto, fixture))
    assert resp.status == OK, f"{fixture} {proto}: {_describe(resp)} [{resp.curl()}]"
    literals = _artifact_literals(resp, proto)
    assert literals, (
        f"{fixture} {proto}: manifest names no artifact, so the check proves nothing: "
        f"{resp.curl()}"
    )
    for literal in literals:
        _assert_relative(literal, f"{fixture} {proto}")
    if proto in ("hls", "hlsfmp4"):
        # No XML namespaces in a playlist: the whole body must be scheme-free.
        text = resp.body.decode("utf-8", "replace").lower()
        assert "http://" not in text and "https://" not in text, (
            f"{fixture} {proto}: playlist mentions an absolute URL: {resp.curl()}"
        )


@pytest.mark.p0
def test_g2_crawl_succeeds_under_a_foreign_host(grammar: Grammar) -> None:
    """A player that reaches vod under another Host still resolves everything.

    Every request in the crawl carries ``Host: media.example.test`` while the
    socket still goes to 127.0.0.1; since manifests are relative, no URL can
    acquire the foreign host, and the server must not derive anything from it.

    Mutation: build manifest URLs from ``r.Host`` -- the first manifest answers
    with a host the crawl then cannot reach (or the literal check in G2 fails).
    """
    with Client(grammar.base_url, headers={"Host": FOREIGN_HOST}) as foreign:
        root = foreign.get(grammar.manifest("hls", "avc_aac.mp4"))
        assert root.status == OK, f"foreign Host root manifest: {_describe(root)}"
        for fixture, proto in CRAWL_CELLS:
            crawled = crawl(foreign, grammar.manifest(proto, fixture))
            assert crawled.renditions, f"{fixture} {proto} under {FOREIGN_HOST}: no rendition"
            failures = crawled.failures()
            assert not failures, (
                f"{fixture} {proto} under Host {FOREIGN_HOST}:\n" + "\n".join(failures)
            )


@pytest.mark.p0
def test_g2_crawl_through_a_prefix_proxy(vod_server: VodServer, grammar: Grammar) -> None:
    """Mounted under ``/video`` by a stripping proxy, playlists crawl cleanly.

    The proxy is the harness's own (threaded, streaming, Range/HEAD-capable):
    it removes exactly the mount prefix and relays everything else.  The mount
    URL is built by :class:`Grammar` from the proxy's origin, so this also
    proves the grammar adapter does not assume a fixed prefix.

    Mutation: let the proxy forward ``/video/hls/...`` unstripped (vod then
    answers 404 and the root fetch fails), or rewrite one manifest URL to an
    absolute origin URL (crawl still passes, and G2's literal test fails).
    """
    with PrefixProxy(vod_server.base_url, prefix="/video") as proxy:
        mounted = Grammar(grammar.kind, proxy.mount_url)
        with Client(proxy.base_url) as http:
            for fixture, proto in CRAWL_CELLS:
                crawled = crawl(http, mounted.manifest(proto, fixture))
                assert crawled.renditions, f"{fixture} {proto} through /video: no rendition"
                failures = crawled.failures()
                assert not failures, (
                    f"{fixture} {proto} through /video:\n" + "\n".join(failures)
                )

            # The proxy answers 404 outside its mount; vod is never asked.
            outside = http.get(proxy.base_url + "/hls/avc_aac.mp4/master.m3u8")
            assert outside.status == NOT_FOUND, (
                f"a manifest outside the mount prefix was served: {_describe(outside)}"
            )


# ---------------------------------------------------------------------------
# G3 -- bearer authorizer on every artifact shape
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.needs_spawn
def test_g3_auth_token_is_enforced_on_every_artifact(
    vod_server: VodServer, grammar: Grammar
) -> None:
    """401 without a token, 403 with a wrong one, 200/206 with the right one.

    Covers a master, a media playlist, an init segment and a media segment for
    GET, HEAD and Range: a denial must happen before the asset is loaded and
    before the body is produced.  Refusal bodies are short status text, so
    neither the token nor a filesystem path can leak.

    Mutation: skip the authorizer on HEAD (or on Range requests) -- the
    corresponding 401/403 assertion fires while plain GETs still pass.
    """
    proc = _spawn_with_auth(
        vod_server.binary_path,
        vod_server.root,
        "/hlsfmp4/avc_aac.mp4/master.m3u8",
        AUTH_TOKEN,
    )
    try:
        local = Grammar(grammar.kind, proc.base_url)
        authed = Client(proc.base_url, timeout=10.0,
                        headers={"Authorization": f"Bearer {AUTH_TOKEN}"})
        anonymous = Client(proc.base_url, timeout=10.0)
        wrong = Client(proc.base_url, timeout=10.0,
                       headers={"Authorization": f"Bearer {WRONG_TOKEN}"})
        try:
            master = authed.get(local.manifest("hlsfmp4", "avc_aac.mp4"))
            assert master.status == OK, f"master with a valid token: {_describe(master)}"
            crawled = crawl(authed, master.url)
            assert not crawled.failures(), (
                "authenticated crawl failed:\n" + "\n".join(crawled.failures())
            )
            rendition = crawled.renditions[0]
            assert rendition.playlist is not None, "no media playlist was crawled"
            assert rendition.init is not None, "hlsfmp4 rendition has no init segment"
            assert rendition.segments, "no media segment was crawled"
            artifacts = {
                "master": master.url,
                "index": rendition.playlist.url,
                "init": rendition.init.url,
                "segment": rendition.segments[0].url,
            }

            for kind, url in artifacts.items():
                allowed = authed.get(url)
                assert allowed.status == OK, f"{kind} with a valid token: {_describe(allowed)}"
                assert allowed.body, f"{kind} with a valid token is empty: {allowed.curl()}"

                denied = anonymous.get(url)
                assert denied.status == UNAUTHORIZED, (
                    f"{kind} without a token: expected 401, got {_describe(denied)}"
                )
                _assert_clean_error(denied, f"{kind} without a token", proc.root, AUTH_TOKEN)

                forbidden = wrong.get(url)
                assert forbidden.status == FORBIDDEN, (
                    f"{kind} with a wrong token: expected 403, got {_describe(forbidden)}"
                )
                _assert_clean_error(forbidden, f"{kind} with a wrong token", proc.root, AUTH_TOKEN)

                head = authed.head(url)
                assert head.status == OK, f"{kind} HEAD with a valid token: {_describe(head)}"
                assert head.body == b"", f"{kind} HEAD returned a body"
                assert head.header("content-length") == str(len(allowed.body)), (
                    f"{kind} HEAD Content-Length {head.header('content-length')!r} != "
                    f"GET body {len(allowed.body)}"
                )
                head_denied = anonymous.head(url)
                assert head_denied.status == UNAUTHORIZED, (
                    f"{kind} HEAD without a token: expected 401, got {_describe(head_denied)}"
                )
                head_forbidden = wrong.head(url)
                assert head_forbidden.status == FORBIDDEN, (
                    f"{kind} HEAD with a wrong token: expected 403, got {_describe(head_forbidden)}"
                )

            for kind in ("master", "segment"):
                url = artifacts[kind]
                full = authed.get(url)
                ranged = authed.get(url, headers={"Range": "bytes=0-99"})
                assert ranged.status == PARTIAL, (
                    f"{kind} Range with a valid token: expected 206, got {_describe(ranged)}"
                )
                assert ranged.header("content-range") == f"bytes 0-99/{len(full.body)}", (
                    f"{kind} Range Content-Range {ranged.header('content-range')!r} "
                    f"!= bytes 0-99/{len(full.body)}"
                )
                assert len(ranged.body) == 100, f"{kind} Range returned {len(ranged.body)} bytes"

                assert anonymous.get(url, headers={"Range": "bytes=0-99"}).status == UNAUTHORIZED, (
                    f"{kind} Range without a token was not 401"
                )
                assert wrong.get(url, headers={"Range": "bytes=0-99"}).status == FORBIDDEN, (
                    f"{kind} Range with a wrong token was not 403"
                )
        finally:
            authed.close()
            anonymous.close()
            wrong.close()

        assert proc.proc.poll() is None, f"vod died during G3; stderr:\n{proc.stderr_text()}"
    finally:
        proc.close()


# ---------------------------------------------------------------------------
# G4 -- IDs: percent-encoding, exact case, bad shapes
# ---------------------------------------------------------------------------

SPECIAL_IDS = ("a file.mp4", "ünïcode-视频.mp4", "100%.mp4")


@pytest.mark.p1
@pytest.mark.needs_spawn
def test_g4_percent_encoded_ids(
    vod_server: VodServer, grammar: Grammar, corpus: dict[str, Path], tmp_path: Path
) -> None:
    """Spaces, non-ASCII and ``%`` in an ID work when percent-encoded.

    All fixtures are hardlinks of ``tiny_3s.mp4`` under distinct names, so the
    served manifest and segment bodies must be byte-identical across names:
    the only variable is the encoded ID.  A wrong decode shows up either as a
    404 (name not found) or, for a double decode, as a name mismatch.

    Mutation: decode the ID twice, or decode only ``%20`` -- ``100%.mp4``
    (encoded ``100%25.mp4``) then fails to open and the 200 assertion fires.
    """
    root = tmp_path / "root"
    root.mkdir()
    for name in (*SPECIAL_IDS, "ready.mp4"):
        _link_or_copy(corpus["tiny_3s.mp4"], root / name)

    proc = _spawn(vod_server.binary_path, root, ready_path="/hls/ready.mp4/master.m3u8")
    try:
        local = Grammar(grammar.kind, proc.base_url)
        with Client(proc.base_url, timeout=10.0) as http:
            reference = http.get(local.manifest("hls", "ready.mp4"))
            assert reference.status == OK, f"reference master: {_describe(reference)}"
            reference_segment = http.get(local.url("hls", "ready.mp4", "seg-1-v1-a1.ts"))
            assert reference_segment.status == OK, (
                f"reference segment: {_describe(reference_segment)}"
            )

            for name in SPECIAL_IDS:
                encoded = quote(name, safe="")
                master = http.get(local.manifest("hls", name))
                assert master.status == OK, (
                    f"{name!r} (encoded {encoded!r}): {_describe(master)} [{master.curl()}]"
                )
                assert master.body == reference.body, (
                    f"{name!r}: manifest body differs from the identical hardlink's body "
                    f"[{master.curl()}]"
                )

                segment = http.get(local.url("hls", name, "seg-1-v1-a1.ts"))
                assert segment.status == OK, (
                    f"{name!r} segment (encoded {encoded!r}): {_describe(segment)} "
                    f"[{segment.curl()}]"
                )
                assert segment.body == reference_segment.body, (
                    f"{name!r}: segment bytes differ from the identical hardlink's "
                    f"[{segment.curl()}]"
                )

        assert proc.proc.poll() is None, f"vod died during G4; stderr:\n{proc.stderr_text()}"
    finally:
        proc.close()


@pytest.mark.p1
def test_g4_invalid_ids_are_404(client: Client) -> None:
    """Empty, dot, dot-dot and separator IDs are router 404s, never files.

    Paths are sent verbatim over a raw HTTP/1.1 connection so the HTTP client
    cannot normalise ``../`` or re-encode ``%2F`` before the server sees it.

    Mutation: resolve the ID with ``filepath.Join(root, id)`` instead of
    refusing separators and dot segments -- ``/hls/../master.m3u8`` escapes the
    item directory (and at minimum stops being a clean 404).
    """
    paths = [
        ("empty-id", "/hls//master.m3u8"),
        ("dot", "/hls/./master.m3u8"),
        ("dotdot", "/hls/../master.m3u8"),
        ("escaped-dotdot", "/hls/%2E%2E/master.m3u8"),
        ("escaped-slash", "/hls/%2Fetc%2Fpasswd/master.m3u8"),
        ("backslash-traversal", "/hls/..%5C..%5Cetc/master.m3u8"),
    ]
    for label, path in paths:
        with contract.connection_for(client.base_url) as conn:
            resp = conn.request("GET", path)
        assert resp.status == NOT_FOUND, f"{label} {path}: {resp.describe()}"
        marker = contract.has_marker(resp.body)
        assert marker is None, f"{label}: error body leaked {marker!r}: {resp.body[:200]!r}"
        assert b"#EXTM3U" not in resp.body, f"{label}: served a playlist for a bad ID"


@pytest.mark.p1
@pytest.mark.needs_spawn
def test_g4_uppercase_id_is_a_distinct_item(
    vod_server: VodServer, grammar: Grammar, corpus: dict[str, Path], tmp_path: Path
) -> None:
    """``Case.mp4`` and ``case.mp4`` are different items on a case-sensitive FS.

    The probe (does the lower-case name exist after creating ``Case.mp4``?)
    skips on a case-insensitive volume, where the two spellings cannot differ
    and the assertion would say nothing about vod.

    Mutation: lower-case (or case-fold) the ID before opening it -- the
    lower-case request answers 200 and the 404 assertion fires.
    """
    root = tmp_path / "root"
    root.mkdir()
    _link_or_copy(corpus["tiny_3s.mp4"], root / "ready.mp4")
    _link_or_copy(corpus["tiny_3s.mp4"], root / "Case.mp4")
    if (root / "case.mp4").exists():
        pytest.skip(
            "the test root's filesystem is case-insensitive, so an upper-case "
            "spelling cannot be a distinct item here"
        )

    proc = _spawn(vod_server.binary_path, root, ready_path="/hls/ready.mp4/master.m3u8")
    try:
        local = Grammar(grammar.kind, proc.base_url)
        with Client(proc.base_url, timeout=10.0) as http:
            upper = http.get(local.manifest("hls", "Case.mp4"))
            assert upper.status == OK, f"exact-case ID: {_describe(upper)} [{upper.curl()}]"

            lower = http.get(local.manifest("hls", "case.mp4"))
            assert lower.status == NOT_FOUND, (
                f"lower-case spelling served the item: {_describe(lower)} [{lower.curl()}]"
            )
            _assert_clean_error(lower, "lower-case spelling", root)

        assert proc.proc.poll() is None, f"vod died during G4; stderr:\n{proc.stderr_text()}"
    finally:
        proc.close()


# ---------------------------------------------------------------------------
# G5 -- mount anywhere
# ---------------------------------------------------------------------------


@pytest.mark.p1
def test_g5_handler_mounts_under_a_nested_prefix(
    vod_server: VodServer, grammar: Grammar
) -> None:
    """A nested mount (``/edge/vod/v1``) serves playlists, Range and HEAD.

    G2 already proves the ``/video`` mount; this one uses a multi-segment
    prefix to show the handler has no assumption about its mount path, and
    re-checks the byte-range and HEAD contracts through the extra hop (a
    buffering proxy that rewrites ``Content-Length``/``Content-Range`` would
    fail here).

    Mutation: forward the prefix unstripped (or strip one segment too many) --
    the root manifest answers 404 and the crawl never starts.
    """
    with PrefixProxy(vod_server.base_url, prefix="/edge/vod/v1") as proxy:
        mounted = Grammar(grammar.kind, proxy.mount_url)
        with Client(proxy.base_url, timeout=30.0) as http:
            for fixture, proto in CRAWL_CELLS:
                crawled = crawl(http, mounted.manifest(proto, fixture))
                assert crawled.renditions, f"{fixture} {proto} under /edge/vod/v1: no rendition"
                failures = crawled.failures()
                assert not failures, (
                    f"{fixture} {proto} under /edge/vod/v1:\n" + "\n".join(failures)
                )

            crawled = crawl(http, mounted.manifest("hls", "avc_aac.mp4"))
            segment_url = crawled.renditions[0].segments[0].url
            full = http.get(segment_url)
            assert full.status == OK, f"full segment through the mount: {_describe(full)}"

            head = http.head(segment_url)
            assert head.status == OK, f"HEAD through the mount: {_describe(head)}"
            assert head.body == b"", "HEAD through the mount returned a body"
            assert head.header("content-length") == str(len(full.body)), (
                f"HEAD Content-Length {head.header('content-length')!r} != "
                f"GET body {len(full.body)}"
            )

            ranged = http.get(segment_url, headers={"Range": "bytes=0-99"})
            assert ranged.status == PARTIAL, f"Range through the mount: {_describe(ranged)}"
            assert ranged.header("content-range") == f"bytes 0-99/{len(full.body)}", (
                f"Range through the mount: Content-Range {ranged.header('content-range')!r}"
            )
            assert ranged.body == full.body[:100], (
                "Range through the mount returned different bytes than the full body prefix"
            )
