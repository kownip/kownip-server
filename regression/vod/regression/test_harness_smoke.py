"""P0 smoke checks for the regression harness itself.

These prove the glue works: grammar URLs, the HTTP client, the corpus lock and
the spawn/stop/restart lifecycle. They are not vod feature tests.
"""

from __future__ import annotations

import hashlib
import shlex
import shutil
from pathlib import Path
from urllib.parse import urlsplit

import httpx
import pytest

from regression.harness.client import Client, Resp
from regression.harness.corpus import CorpusError, verify_corpus
from regression.harness.grammar import Grammar, GrammarError
from regression.harness.server import ServerStartError, VodServer

pytestmark = pytest.mark.p0


# ---------------------------------------------------------------------------
# Grammar
# ---------------------------------------------------------------------------


def test_grammar_legacy_urls() -> None:
    grammar = Grammar("legacy", "http://127.0.0.1:8080/")
    assert grammar.kind == "legacy"
    assert (
        grammar.url("hls", "avc_aac.mp4", "master.m3u8")
        == "http://127.0.0.1:8080/local/hls/content/avc_aac.mp4/master.m3u8"
    )
    assert (
        grammar.manifest("hlsfmp4", "tiny_3s.mp4")
        == "http://127.0.0.1:8080/local/hlsfmp4/content/tiny_3s.mp4/master.m3u8"
    )
    assert (
        grammar.manifest("dash", "avc_aac.mp4")
        == "http://127.0.0.1:8080/local/dash/content/avc_aac.mp4/manifest.mpd"
    )


def test_grammar_v2_urls() -> None:
    grammar = Grammar("v2", "http://127.0.0.1:8080")
    assert (
        grammar.url("hls", "avc_aac.mp4", "seg-1-v1-a1.ts")
        == "http://127.0.0.1:8080/hls/avc_aac.mp4/seg-1-v1-a1.ts"
    )
    assert grammar.manifest("dash", "avc_aac.mp4") == "http://127.0.0.1:8080/dash/avc_aac.mp4/manifest.mpd"


def test_grammar_percent_encodes_file_names() -> None:
    grammar = Grammar("legacy", "http://127.0.0.1:8080")
    spaced = grammar.url("hls", "two words.mp4", "master.m3u8")
    assert "/two%20words.mp4/" in spaced
    assert " " not in spaced

    unicode_url = grammar.url("hls", "日本語.mp4", "master.m3u8")
    assert "/%E6%97%A5%E6%9C%AC%E8%AA%9E.mp4/" in unicode_url
    assert urlsplit(unicode_url).path.endswith("/master.m3u8")


def test_grammar_rejects_unsafe_inputs() -> None:
    grammar = Grammar("legacy", "http://127.0.0.1:8080")
    with pytest.raises(GrammarError, match="one path segment"):
        grammar.url("hls", "nested/file.mp4", "master.m3u8")
    with pytest.raises(GrammarError, match="must not be empty"):
        grammar.url("hls", "", "master.m3u8")
    with pytest.raises(GrammarError, match="one path segment"):
        grammar.url("hls", "avc_aac.mp4", "nested/master.m3u8")
    with pytest.raises(GrammarError, match="unknown protocol"):
        grammar.manifest("rtmp", "avc_aac.mp4")
    with pytest.raises(GrammarError, match="unknown grammar"):
        Grammar("v3", "http://127.0.0.1:8080")


# ---------------------------------------------------------------------------
# Client
# ---------------------------------------------------------------------------


def test_resp_curl_shape() -> None:
    get = Resp("GET", "http://127.0.0.1:1/a", 200, {}, [], b"", 0.01)
    assert get.curl() == f"curl -i {shlex.quote('http://127.0.0.1:1/a')}"

    head = Resp("HEAD", "http://127.0.0.1:1/a", 200, {}, [], b"", 0.01)
    assert head.curl() == f"curl -i -I {shlex.quote('http://127.0.0.1:1/a')}"

    post = Resp("POST", "http://127.0.0.1:1/a b", 405, {}, [], b"", 0.01)
    assert post.curl() == f"curl -i -X POST {shlex.quote('http://127.0.0.1:1/a b')}"
    assert "'http://127.0.0.1:1/a b'" in post.curl()


def test_master_serves_with_expected_type(client: Client, grammar: Grammar) -> None:
    resp = client.get(grammar.manifest("hls", "avc_aac.mp4"))
    assert resp.status == 200, f"expected 200, got {resp.status}: {resp.curl()}"
    assert resp.header("content-type") == "application/vnd.apple.mpegurl", (
        f"unexpected content type {resp.header('content-type')!r}: {resp.curl()}"
    )
    assert resp.body.startswith(b"#EXTM3U"), f"not an HLS master: {resp.curl()}"
    assert resp.elapsed > 0
    assert "content-length" in resp.headers
    assert all(name == name.lower() for name in resp.headers)
    assert any(name == "Content-Type" for name, _ in resp.headers_raw), (
        f"raw header casing not preserved: {resp.headers_raw}"
    )


def test_head_matches_get(client: Client, grammar: Grammar) -> None:
    url = grammar.manifest("hls", "avc_aac.mp4")
    get = client.get(url)
    head = client.head(url)
    assert head.status == get.status, f"HEAD {head.status} != GET {get.status}: {head.curl()}"
    assert head.body == b"", f"HEAD returned a body: {head.curl()}"
    assert head.header("content-type") == get.header("content-type")
    assert head.header("content-length") == str(len(get.body))


# ---------------------------------------------------------------------------
# Corpus lock
# ---------------------------------------------------------------------------


def _synthetic_corpus(root: Path, files: dict[str, bytes]) -> tuple[Path, Path]:
    corpus_dir = root / "files"
    corpus_dir.mkdir()
    lines = []
    for name, data in files.items():
        (corpus_dir / name).write_bytes(data)
        lines.append(f"{hashlib.sha256(data).hexdigest()}  tests/corpus/files/{name}")
    lock = root / "files.sha256"
    lock.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return corpus_dir, lock


def test_corpus_lock_accepts_unchanged_files(tmp_path: Path) -> None:
    corpus_dir, lock = _synthetic_corpus(tmp_path, {"a.txt": b"alpha", "b.txt": b"beta"})
    verified = verify_corpus(corpus_dir, lock)
    assert sorted(verified) == ["a.txt", "b.txt"]
    assert verified["a.txt"].read_bytes() == b"alpha"


def test_corpus_lock_rejects_missing_file(tmp_path: Path) -> None:
    corpus_dir, lock = _synthetic_corpus(tmp_path, {"a.txt": b"alpha", "b.txt": b"beta"})
    (corpus_dir / "b.txt").unlink()
    with pytest.raises(CorpusError) as excinfo:
        verify_corpus(corpus_dir, lock)
    assert excinfo.value.missing == ["b.txt"]
    assert "missing: b.txt" in str(excinfo.value)


def test_corpus_lock_rejects_changed_file(tmp_path: Path) -> None:
    corpus_dir, lock = _synthetic_corpus(tmp_path, {"a.txt": b"alpha"})
    (corpus_dir / "a.txt").write_bytes(b"tampered")
    with pytest.raises(CorpusError) as excinfo:
        verify_corpus(corpus_dir, lock)
    assert excinfo.value.changed == ["a.txt"]
    assert "changed: a.txt" in str(excinfo.value)


def test_corpus_lock_rejects_unlocked_file(tmp_path: Path) -> None:
    corpus_dir, lock = _synthetic_corpus(tmp_path, {"a.txt": b"alpha"})
    (corpus_dir / "extra.txt").write_bytes(b"surprise")
    with pytest.raises(CorpusError) as excinfo:
        verify_corpus(corpus_dir, lock)
    assert excinfo.value.extra == ["extra.txt"]
    assert "unlocked: extra.txt" in str(excinfo.value)


def test_corpus_lock_rejects_malformed_lock(tmp_path: Path) -> None:
    corpus_dir, lock = _synthetic_corpus(tmp_path, {"a.txt": b"alpha"})
    lock.write_text("not-a-sha  tests/corpus/files/a.txt\n", encoding="utf-8")
    with pytest.raises(CorpusError, match="malformed sha256"):
        verify_corpus(corpus_dir, lock)


def test_real_corpus_is_locked(corpus: dict[str, Path]) -> None:
    assert "avc_aac.mp4" in corpus, "expected fixture missing from the verified corpus"
    assert "subs_en.vtt" in corpus
    assert corpus["avc_aac.mp4"].is_file()


def test_real_corpus_tamper_is_detected(corpus: dict[str, Path], tmp_path: Path) -> None:
    source = corpus["avc_aac.mp4"].parent
    lock = source.parent / f"{source.name}.sha256"
    copy = tmp_path / "files"
    shutil.copytree(source, copy)

    target = copy / "avc_aac.mp4"
    data = target.read_bytes()
    target.write_bytes(data[:100] + bytes([data[100] ^ 0xFF]) + data[101:])

    with pytest.raises(CorpusError) as excinfo:
        verify_corpus(copy, lock)
    assert "avc_aac.mp4" in excinfo.value.changed
    assert "changed: avc_aac.mp4" in str(excinfo.value)


# ---------------------------------------------------------------------------
# Process lifecycle
# ---------------------------------------------------------------------------


@pytest.mark.needs_spawn
def test_spawn_stop_restart(vod_server: VodServer, grammar: Grammar) -> None:
    ready_path = urlsplit(grammar.manifest("hls", "avc_aac.mp4")).path
    server = VodServer(
        vod_bin=vod_server.binary_path,
        root=vod_server.root,
        ready_path=ready_path,
        ready_timeout=15,
    )
    try:
        server.start()
        first_url = server.base_url
        with Client(first_url) as client:
            assert client.get(grammar.manifest("hls", "avc_aac.mp4")).status == 200
        assert "listening on http://" in server.stderr_text(), "spawned process stderr was not captured"

        exit_code = server.stop()
        assert exit_code == 0, f"SIGTERM exit code {exit_code}; stderr:\n{server.stderr_text()}"
        with pytest.raises((httpx.ConnectError, httpx.ConnectTimeout)):
            with Client(first_url, timeout=2.0) as client:
                client.get("/")

        server.restart()
        assert server.base_url == first_url, "restart must keep the base URL"
        with Client(server.base_url) as client:
            resp = client.get(grammar.manifest("hls", "avc_aac.mp4"))
            assert resp.status == 200, f"master failed after restart: {resp.curl()}"
    finally:
        server.close()


@pytest.mark.needs_spawn
def test_missing_root_exits_non_zero(vod_server: VodServer, grammar: Grammar, tmp_path: Path) -> None:
    ready_path = urlsplit(grammar.manifest("hls", "avc_aac.mp4")).path
    server = VodServer(
        vod_bin=vod_server.binary_path,
        root=tmp_path / "does-not-exist",
        ready_path=ready_path,
        ready_timeout=3,
    )
    try:
        with pytest.raises(ServerStartError) as excinfo:
            server.start()
        assert excinfo.value.returncode is not None and excinfo.value.returncode != 0, (
            f"missing root did not exit non-zero: {excinfo.value}"
        )
        assert "content root" in excinfo.value.stderr.lower(), (
            f"missing root stderr did not mention the content root:\n{excinfo.value.stderr}"
        )
    finally:
        server.close()
