"""Group F -- process lifecycle (plan §3, RW3). Spawn mode only.

Values below are observed on vod main (measured on c291d1a, re-verified on the
stage-2b grammar build c8aef0b, 2026-10-21):

* bad startup exits 1 and prints the reason on stderr; nothing listens;
* the process owns exactly one listening socket (the content listener) and
  serves no ``/debug/pprof``;
* ``/`` and the artifact directory are 404 (no directory listing).
"""

from __future__ import annotations

import socket
from urllib.parse import urlsplit

import pytest

from regression.harness import contract
from regression.harness.grammar import Grammar

pytestmark = [pytest.mark.p1, pytest.mark.needs_spawn]

# observed: all three bad-startup cases exit 1 (log.Fatalf) with a stderr line.
BAD_STARTUP_EXIT = 1
# observed: nothing serves pprof.
NOT_FOUND = 404
PPROF_INDEX = "/debug/pprof/"
PPROF_HEAP = "/debug/pprof/heap"

# observed: the readiness path is the HLS master; the grammar fixture supplies
# the prefix, so this module never hard-codes /local/.
READY_CASE = ("hls", "avc_aac.mp4", "master.m3u8")


def _ready_path(grammar: Grammar) -> str:
    return urlsplit(grammar.manifest(*READY_CASE[:2])).path


# ---------------------------------------------------------------------------
# F1 -- bad startup
# ---------------------------------------------------------------------------


def test_f1_missing_root_exits_non_zero(vod_server, tmp_path) -> None:
    """A missing content root exits non-zero, says why, and opens no listener."""
    port = contract.free_port()
    completed = contract.run_process(
        vod_server.binary_path,
        ["-root", str(tmp_path / "does-not-exist"), "-listen", f"127.0.0.1:{port}"],
    )
    assert completed.returncode == BAD_STARTUP_EXIT, (
        f"missing root exited {completed.returncode}, stderr={completed.stderr!r}"
    )
    assert completed.stderr.strip(), "missing root printed nothing on stderr"
    assert "content root" in completed.stderr.lower(), completed.stderr
    assert not contract.port_accepts("127.0.0.1", port), (
        f"vod listened on {port} despite a missing root"
    )


def test_f1_root_is_a_file_exits_non_zero(vod_server, corpus) -> None:
    """A content root that is a regular file is refused at startup."""
    port = contract.free_port()
    root_file = corpus["avc_aac.mp4"]
    assert root_file.is_file()
    completed = contract.run_process(
        vod_server.binary_path,
        ["-root", str(root_file), "-listen", f"127.0.0.1:{port}"],
    )
    assert completed.returncode == BAD_STARTUP_EXIT, (
        f"file root exited {completed.returncode}, stderr={completed.stderr!r}"
    )
    assert completed.stderr.strip(), "file root printed nothing on stderr"
    assert "not a directory" in completed.stderr.lower(), completed.stderr
    assert not contract.port_accepts("127.0.0.1", port), (
        f"vod listened on {port} despite a file root"
    )


def test_f1_port_in_use_exits_non_zero(vod_server) -> None:
    """A port already held by another socket is reported, not silently shared."""
    port = contract.free_port()
    holder = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    holder.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    holder.bind(("127.0.0.1", port))
    holder.listen(1)
    try:
        completed = contract.run_process(
            vod_server.binary_path,
            ["-root", str(vod_server.root), "-listen", f"127.0.0.1:{port}"],
        )
    finally:
        holder.close()

    assert completed.returncode == BAD_STARTUP_EXIT, (
        f"busy port exited {completed.returncode}, stderr={completed.stderr!r}"
    )
    assert completed.stderr.strip(), "busy port printed nothing on stderr"
    assert "address already in use" in completed.stderr.lower(), completed.stderr


# ---------------------------------------------------------------------------
# F3 -- safe defaults
# ---------------------------------------------------------------------------


def _artifact_dirs(local_grammar: Grammar) -> list[tuple[str, str]]:
    path = urlsplit(local_grammar.url(*READY_CASE)).path
    file_dir = path.rsplit("/", 1)[0] + "/"
    content_dir = path.rsplit("/", 2)[0] + "/"
    return [("content-directory", content_dir), ("file-directory", file_dir)]


def test_f3_defaults_serve_no_listing_and_no_pprof(vod_server, corpus, grammar: Grammar) -> None:
    """By default: one listener, no pprof, and no directory listing anywhere."""
    ready = _ready_path(grammar)
    proc = contract.VodProcess(vod_server.binary_path, vod_server.root, ready_path=ready)
    try:
        proc.wait_ready()
        assert contract.listening_ports(proc.pid) == {proc.port}, (
            f"default process listens on more than its content port; stderr:\n{proc.stderr_text()}"
        )

        local_grammar = Grammar(grammar.kind, proc.base_url)
        # The 404 body echoes the requested path (which names avc_aac.mp4);
        # a listing would name *other* files in the directory.
        other_names = [name.encode() for name in corpus if name != "avc_aac.mp4"]
        with contract.connection_for(proc.base_url) as conn:
            for label, path in [("document-root", "/"), *_artifact_dirs(local_grammar)]:
                resp = conn.request("GET", path)
                assert resp.status == NOT_FOUND, f"{label}: {resp.describe()}: {resp.curl()}"
                for name in other_names:
                    assert name not in resp.body, (
                        f"{label} listed corpus file {name!r}: {resp.body[:300]!r}"
                    )
                assert b"<a " not in resp.body.lower(), f"{label} returned HTML: {resp.body[:300]!r}"
                assert contract.has_marker(resp.body) is None, (
                    f"{label} leaked media bytes: {resp.body[:200]!r}"
                )

            for pprof_path in (PPROF_INDEX, PPROF_HEAP):
                resp = conn.request("GET", pprof_path)
                assert resp.status == NOT_FOUND, (
                    f"pprof {pprof_path} is served: {resp.describe()}"
                )
    finally:
        proc.close()
