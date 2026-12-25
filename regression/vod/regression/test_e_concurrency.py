"""Group E -- behaviour under concurrency and change (plan §3, RW6).

Every test spawns its own vod so the cache history is known: a test that
inherits a warm session process cannot claim a request was cold, and E3/E4
need a flag (``-revalidate-ms``) the shared fixture does not pass.

Observed on the stage-3 build (2026-10-21, ``-revalidate-ms 50`` where noted):

* E2: 70 hardlinked copies of ``tiny_3s.mp4`` plus one hot file exceed the
  64-entry metadata cache; every master and segment still matches the hot
  file's body.
* E3: replacing a file atomically under 20 readers yields exactly A or B,
  never a hybrid and never a torn body. Before stage 3 this was a known gap;
  with the held-File cache the old inode stays readable, so there is nothing
  to xfail.
* E4: deleting a cached file or ``chmod 000``-ing it answers 404 (a clean,
  marker-free error) within one revalidation window; other files are
  unaffected and the process stays alive.
* E5: 200 aborted downloads leave the FD count where it started.

Mutation checks (how each test is proved able to fail) are in each docstring.
"""

from __future__ import annotations

import hashlib
import os
import shutil
import socket
import struct
import subprocess
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import urlsplit

import pytest

from regression.harness import baseline, contract
from regression.harness.client import Client, Resp
from regression.harness.grammar import Grammar
from regression.harness.server import VodServer

pytestmark = [pytest.mark.regression]

OK = 200
NOT_FOUND = 404
UNAVAILABLE = 503

# The metadata cache holds 64 entries (internal/httpx/engine.go). One more
# distinct file than that forces an eviction on every further load.
CACHE_ENTRIES = 64
DISTINCT_FILES = 70

MANIFEST_ARTIFACT = "master.m3u8"
SEGMENT_ARTIFACT = "seg-1-v1-a1.ts"

# observed: tiny_3s.mp4's first TS segment is 286,136 bytes; small enough that
# an E2 pass over 70 copies costs little, large enough to be a real body.
SMALL_FIXTURE = "tiny_3s.mp4"

# E3: two valid MP4s whose first segment bodies differ (observed sha256 in
# comments below). Both answer the same HLS artifact path, so the only thing
# that changes under the reader is the source bytes.
E3_FIXTURE_A = "tiny_3s.mp4"
E3_FIXTURE_B = "hevc_aac.mp4"
E3_CLIENTS = 20
E3_SECONDS = 4.5
E3_SWAP_INTERVAL = 0.35

# E5: the largest corpus segment (1,739,000 bytes) keeps the handler writing
# while the client disappears.
ABORT_SEGMENT = "seg-2-v1-a1.ts"
ABORT_COUNT = 200
# observed: the FD count returns to baseline immediately; +2 tolerates
# a scheduling transient without hiding a leak.
LEAK_SLACK = 2
SETTLE_TIMEOUT = 15.0


# ---------------------------------------------------------------------------
# Small helpers (new here; not shared with other groups)
# ---------------------------------------------------------------------------


def _link_or_copy(source: Path, target: Path) -> None:
    """Hardlink ``source`` to ``target``; copy when the filesystems differ."""
    try:
        os.link(source, target)
    except OSError:
        shutil.copyfile(source, target)


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _normalised_master(resp: Resp) -> str:
    return baseline.normalize_manifest(
        resp.body.decode("utf-8", errors="replace"), resp.url, MANIFEST_ARTIFACT
    )


def _fetch_master(client: Client, grammar: Grammar, file: str) -> Resp:
    return client.get(grammar.manifest("hls", file))


def _master_fingerprint(client: Client, grammar: Grammar, file: str) -> tuple[str, str]:
    """Return ``(normalised body, content type)`` for one master playlist."""
    resp = _fetch_master(client, grammar, file)
    assert resp.status == OK, f"HLS master for {file}: {resp.describe()} [{resp.curl()}]"
    return _normalised_master(resp), resp.header("content-type") or ""


def _segment_fingerprint(client: Client, grammar: Grammar, file: str) -> tuple[str, str, int]:
    """Return ``(sha256, content type, length)`` for one TS segment."""
    resp = client.get(grammar.url("hls", file, SEGMENT_ARTIFACT))
    assert resp.status == OK, f"segment for {file}: {resp.describe()} [{resp.curl()}]"
    return _sha256(resp.body), resp.header("content-type") or "", len(resp.body)


def _spawn(vod_server: VodServer, grammar: Grammar, root: Path, ready_file: str, *,
           extra_args: tuple[str, ...] = ()) -> contract.VodProcess:
    ready = urlsplit(grammar.manifest("hls", ready_file)).path
    proc = contract.VodProcess(
        vod_server.binary_path,
        root,
        extra_args=extra_args,
        ready_path=ready,
    )
    proc.wait_ready()
    return proc


def _assert_sane_error(resp: Resp, label: str) -> None:
    """A failure response must not carry media bytes or a parser diagnostic."""
    assert resp.status >= 400, f"{label}: expected an error status, got {resp.describe()}"
    assert resp.body, f"{label}: empty error body"
    marker = contract.has_marker(resp.body)
    assert marker is None, f"{label}: error body leaked {marker!r}: {resp.body[:200]!r}"


def _poll_status(
    client: Client, grammar: Grammar, file: str, artifact: str, *, wanted: int, timeout: float = 5.0
) -> Resp:
    """Poll one URL until it answers ``wanted``; fail with the last response."""
    deadline = time.monotonic() + timeout
    last: Resp | None = None
    while time.monotonic() < deadline:
        last = client.get(grammar.url("hls", file, artifact))
        if last.status == wanted:
            return last
        time.sleep(0.05)
    assert last is not None
    raise AssertionError(
        f"{artifact} for {file} never reached {wanted} within {timeout:g}s; "
        f"last: {last.describe()} [{last.curl()}]"
    )


def _fd_count(pid: int) -> int:
    """Number of open file descriptors reported by lsof for ``pid``."""
    completed = subprocess.run(
        ["lsof", "-nP", "-p", str(pid)], capture_output=True, text=True, timeout=20
    )
    if completed.returncode != 0 and not completed.stdout.strip():
        raise RuntimeError(f"lsof could not list pid {pid}: {completed.stderr.strip()}")
    return max(0, len(completed.stdout.splitlines()) - 1)


def _abort_mid_body(port: int, path: str) -> None:
    """Open a download, read a little, then reset the connection."""
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    sock.settimeout(5.0)
    # SO_LINGER on/0 makes close() send RST, so the server sees the abort
    # immediately instead of a half-open FIN that waits for the idle timeout.
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
    try:
        sock.connect(("127.0.0.1", port))
        sock.sendall(f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n".encode())
        assert sock.recv(4096), "connection closed before any bytes arrived"
    finally:
        sock.close()


# ---------------------------------------------------------------------------
# E1 -- 50 concurrent requests for one cold manifest/segment
# ---------------------------------------------------------------------------


E1_CASES = [
    pytest.param("avc_aac_faststart.mp4", MANIFEST_ARTIFACT, id="cold-master"),
    # An audio-only segment (~50 KB): the single-flight cold load is what is
    # under test, not bulk transfer. 50 simultaneous 1.6 MB video segments hit
    # macOS's loopback mbuf limit (the server's write fails with ENOBUFS,
    # "no buffer space available") on a loaded machine, which says nothing
    # about vod.
    pytest.param("avc_aac_allkey.mp4", "seg-1-a1.ts", id="cold-segment"),
]


@pytest.mark.p0
@pytest.mark.needs_spawn
@pytest.mark.parametrize(("file", "artifact"), E1_CASES)
def test_e1_parallel_identical(
    vod_server: VodServer, grammar: Grammar, file: str, artifact: str
) -> None:
    """50 clients asking once each for a cold artifact all get the same 200.

    A fresh process makes the item cold (the readiness request only touches
    ``avc_aac.mp4``); the barrier puts all fifty requests on the wire together,
    which is the single-flight path.  Mutation: make the loader publish a
    half-parsed entry (e.g. insert before the frame table is built) and one or
    more bodies differ; answer a waiter with a 404 and the status assertion
    fires.
    """
    proc = _spawn(vod_server, grammar, vod_server.root, "avc_aac.mp4")
    try:
        local = Grammar(grammar.kind, proc.base_url)
        url = local.url("hls", file, artifact)
        start = threading.Barrier(len(range(50)))

        def fetch(index: int) -> tuple[int, Resp | None, BaseException | None]:
            try:
                with Client(proc.base_url, timeout=30.0) as client:
                    start.wait(timeout=30.0)
                    return index, client.get(url), None
            except BaseException as exc:  # collected so every client is reported
                return index, None, exc

        with ThreadPoolExecutor(max_workers=50) as pool:
            outcomes = [
                future.result(timeout=60.0)
                for future in [pool.submit(fetch, index) for index in range(50)]
            ]

        assert len(outcomes) == 50
        failed = [(index, exc) for index, resp, exc in outcomes if exc is not None]
        assert not failed, (
            f"{len(failed)} of 50 concurrent requests failed for {url}: "
            f"{failed[:5]}\nvod stderr:\n{proc.stderr_text()}"
        )
        responses = [resp for _, resp, _ in outcomes]
        for index, resp in enumerate(responses):
            assert resp is not None and resp.status == OK, (
                f"client {index}: {resp.describe() if resp else 'no response'} [{resp.curl() if resp else url}]"
            )

        first = responses[0]
        assert first.body, f"cold {artifact} for {file} is empty"
        first_sha = _sha256(first.body)
        for index, resp in enumerate(responses[1:], 1):
            assert resp.header("content-type") == first.header("content-type"), (
                f"client {index} got content-type {resp.header('content-type')!r}, "
                f"client 0 got {first.header('content-type')!r}"
            )
            assert len(resp.body) == len(first.body), (
                f"client {index} received {len(resp.body)} bytes, client 0 {len(first.body)} "
                f"({first.curl()})"
            )
            assert _sha256(resp.body) == first_sha, (
                f"client {index} received different bytes for the same cold URL "
                f"({first.curl()})"
            )
            declared = resp.header("content-length")
            assert declared is None or int(declared) == len(resp.body), (
                f"client {index}: Content-Length {declared} != body {len(resp.body)}"
            )

        assert proc.proc.poll() is None, f"vod died during E1; stderr:\n{proc.stderr_text()}"
        assert "panic" not in proc.stderr_text().lower(), proc.stderr_text()[-2000:]
    finally:
        proc.close()


# ---------------------------------------------------------------------------
# E2 -- cache pressure: more distinct files than cache entries
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.needs_spawn
def test_e2_cache_pressure_serves_every_file_correctly(
    vod_server: VodServer, grammar: Grammar, corpus: dict[str, Path], tmp_path: Path
) -> None:
    """71 distinct files (cache=64) interleaved with a hot file stay correct.

    All copies are hardlinks of one corpus file, so every master must
    normalise to the same body and every segment must hash the same; a
    corrupt or mixed entry shows up as a different body under one name.  Both
    passes are run (forward, then reverse) so the first names are re-read
    after eviction.  Mutation: close an evicted entry's File while a lease
    still reads it (or reuse an evicted inode's offsets for the next file) and
    the evicted copy returns a 500 or a different body.
    """
    root = tmp_path / "root"
    root.mkdir()
    source = corpus[SMALL_FIXTURE]
    names = [f"copy-{index:03d}.mp4" for index in range(DISTINCT_FILES)]
    hot = "hot.mp4"
    for name in [*names, hot]:
        _link_or_copy(source, root / name)
    assert len(names) + 1 > CACHE_ENTRIES

    proc = _spawn(vod_server, grammar, root, hot)
    try:
        local = Grammar(grammar.kind, proc.base_url)
        with Client(proc.base_url, timeout=30.0) as client:
            master_body, master_type = _master_fingerprint(client, local, hot)
            segment_sha, segment_type, segment_len = _segment_fingerprint(client, local, hot)

            def check(name: str, label: str) -> None:
                master = _fetch_master(client, local, name)
                assert master.status == OK, f"{label}: {master.describe()} [{master.curl()}]"
                assert master.header("content-type") == master_type, (
                    f"{label}: content-type {master.header('content-type')!r} != "
                    f"{master_type!r} [{master.curl()}]"
                )
                assert _normalised_master(master) == master_body, (
                    f"{label}: master body differs from the hot file's [{master.curl()}]"
                )

                segment = client.get(local.url("hls", name, SEGMENT_ARTIFACT))
                assert segment.status == OK, f"{label}: {segment.describe()} [{segment.curl()}]"
                assert segment.header("content-type") == segment_type, (
                    f"{label}: segment content-type {segment.header('content-type')!r} != "
                    f"{segment_type!r} [{segment.curl()}]"
                )
                assert len(segment.body) == segment_len, (
                    f"{label}: segment length {len(segment.body)} != {segment_len} "
                    f"[{segment.curl()}]"
                )
                assert _sha256(segment.body) == segment_sha, (
                    f"{label}: segment bytes differ from the hot file's [{segment.curl()}]"
                )

            # First pass: load one new file after another, re-reading the hot
            # file between loads. This drives the LRU past its 64 entries.
            for index, name in enumerate(names):
                label = f"forward pass, {name}"
                check(name, label)
                if index % 7 == 0:
                    check(hot, f"forward pass, hot file after {index} loads")

            # Second pass in reverse: every early name was evicted by now.
            for name in reversed(names):
                check(name, f"reverse pass, {name}")
            check(hot, "reverse pass, hot file")

        assert proc.proc.poll() is None, f"vod died during E2; stderr:\n{proc.stderr_text()}"
        assert "panic" not in proc.stderr_text().lower(), proc.stderr_text()[-2000:]
    finally:
        proc.close()


# ---------------------------------------------------------------------------
# E3 -- atomic replacement under load
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.needs_spawn
@pytest.mark.timeout(120)
def test_e3_replace_under_load_never_hybrids(
    vod_server: VodServer, grammar: Grammar, corpus: dict[str, Path], tmp_path: Path
) -> None:
    """Swap A for B under 20 readers: every 200 body is exactly A or B.

    ``swap.mp4`` is replaced with ``os.replace`` (an atomic rename) on a
    schedule while readers fetch ``seg-1-v1-a1.ts``.  A body that matches
    neither precomputed segment is a hybrid -- the failure stage 3 removed.
    A 503 is allowed only when its body is a clean error (ErrChanged path).
    The test also insists that both A and B were observed, otherwise the swap
    never reached the readers and the result means nothing.

    Mutation: read segments from the path on every request (the pre-stage-3
    behaviour) while swapping, and bodies split between the two source files
    appear as hybrids.
    """
    root = tmp_path / "root"
    root.mkdir()
    shutil.copyfile(corpus[E3_FIXTURE_A], root / "a.mp4")
    shutil.copyfile(corpus[E3_FIXTURE_B], root / "b.mp4")
    shutil.copyfile(corpus[E3_FIXTURE_A], root / "swap.mp4")

    proc = _spawn(vod_server, grammar, root, "a.mp4", extra_args=("-revalidate-ms", "50"))
    try:
        local = Grammar(grammar.kind, proc.base_url)
        url_path = urlsplit(local.url("hls", "swap.mp4", SEGMENT_ARTIFACT)).path
        # observed: 286,136 bytes for A and 382,392 bytes for B.
        with Client(proc.base_url, timeout=30.0) as client:
            segment_a, _, _ = _segment_fingerprint(client, local, "a.mp4")
            segment_b, _, _ = _segment_fingerprint(client, local, "b.mp4")
        assert segment_a != segment_b, (
            f"E3 needs distinct sources: {E3_FIXTURE_A} and {E3_FIXTURE_B} "
            "produce the same segment body"
        )

        stop = threading.Event()
        lock = threading.Lock()
        seen = {"A": 0, "B": 0, "hybrid": 0, "error": 0}
        bad: list[str] = []

        def reader() -> None:
            with Client(proc.base_url, timeout=10.0) as client:
                while not stop.is_set():
                    try:
                        resp = client.get(url_path)
                    except Exception as exc:  # a dropped/timed-out body is a failure
                        with lock:
                            seen["error"] += 1
                            if len(bad) < 10:
                                bad.append(f"request failed: {exc!r}")
                        continue
                    digest = _sha256(resp.body)
                    with lock:
                        if resp.status == OK:
                            if digest == segment_a:
                                seen["A"] += 1
                            elif digest == segment_b:
                                seen["B"] += 1
                            else:
                                seen["hybrid"] += 1
                                if len(bad) < 10:
                                    bad.append(
                                        f"hybrid: {resp.status} {len(resp.body)} bytes "
                                        f"sha256={digest[:16]}"
                                    )
                        elif resp.status == UNAVAILABLE:
                            marker = contract.has_marker(resp.body)
                            if marker is not None or not resp.body:
                                seen["error"] += 1
                                if len(bad) < 10:
                                    bad.append(
                                        f"torn 503 ({marker!r}): {resp.body[:120]!r}"
                                    )
                        else:
                            seen["error"] += 1
                            if len(bad) < 10:
                                bad.append(f"unexpected {resp.describe()}")

        threads = [threading.Thread(target=reader) for _ in range(E3_CLIENTS)]
        for thread in threads:
            thread.start()

        current = "a"
        swaps = 0
        deadline = time.monotonic() + E3_SECONDS
        while time.monotonic() < deadline:
            time.sleep(E3_SWAP_INTERVAL)
            target = "b" if current == "a" else "a"
            staged = root / "swap.staged"
            shutil.copyfile(root / f"{target}.mp4", staged)
            os.replace(staged, root / "swap.mp4")
            current = target
            swaps += 1

        stop.set()
        for thread in threads:
            thread.join(timeout=30.0)

        detail = (
            f"swaps={swaps} responses={seen} "
            f"({E3_SECONDS:g}s, {E3_CLIENTS} readers)\n" + "\n".join(bad)
        )
        assert seen["error"] == 0, f"failed/torn responses under replacement:\n{detail}"
        assert seen["hybrid"] == 0, f"hybrid responses under replacement:\n{detail}"
        assert seen["A"] > 0 and seen["B"] > 0, (
            f"only one source was ever observed, so the swap proved nothing:\n{detail}"
        )
        print(f"E3 {detail}", flush=True)
        assert proc.proc.poll() is None, f"vod died during E3; stderr:\n{proc.stderr_text()}"
        assert "panic" not in proc.stderr_text().lower(), proc.stderr_text()[-2000:]
    finally:
        proc.close()


# ---------------------------------------------------------------------------
# E4 -- deleted or unreadable source
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.needs_spawn
def test_e4_deleted_and_unreadable_source_fail_cleanly(
    vod_server: VodServer, grammar: Grammar, corpus: dict[str, Path], tmp_path: Path
) -> None:
    """Deleting or chmod 000-ing a cached file is a clean 404, not a hang.

    Both changed files are warmed first, so this exercises a *cached* entry
    becoming unopenable.  A request that hangs raises httpx's timeout (the
    client has 5 s); a panic shows in stderr; other files must keep serving.
    Mutation: ignore Source.Open errors and serve the retired entry forever
    (the post-delete request stays 200), or panic on the missing file.
    """
    root = tmp_path / "root"
    root.mkdir()
    for name in ("gone.mp4", "locked.mp4", "stay.mp4"):
        shutil.copyfile(corpus[SMALL_FIXTURE], root / name)

    proc = _spawn(vod_server, grammar, root, "stay.mp4", extra_args=("-revalidate-ms", "50"))
    try:
        local = Grammar(grammar.kind, proc.base_url)
        with Client(proc.base_url, timeout=5.0) as client:
            warm = {
                name: (
                    _master_fingerprint(client, local, name),
                    _segment_fingerprint(client, local, name),
                )
                for name in ("gone.mp4", "locked.mp4", "stay.mp4")
            }

            # --- delete a cached file -------------------------------------
            (root / "gone.mp4").unlink()
            deleted = _poll_status(
                client, local, "gone.mp4", MANIFEST_ARTIFACT, wanted=NOT_FOUND
            )
            assert deleted.status == NOT_FOUND, deleted.describe()
            _assert_sane_error(deleted, "deleted master")
            deleted_segment = client.get(local.url("hls", "gone.mp4", SEGMENT_ARTIFACT))
            assert deleted_segment.status == NOT_FOUND, (
                f"deleted segment: {deleted_segment.describe()} [{deleted_segment.curl()}]"
            )
            _assert_sane_error(deleted_segment, "deleted segment")

            # --- make another cached file unreadable ----------------------
            os.chmod(root / "locked.mp4", 0o000)
            locked = _poll_status(
                client, local, "locked.mp4", MANIFEST_ARTIFACT, wanted=NOT_FOUND
            )
            assert locked.status == NOT_FOUND, locked.describe()
            _assert_sane_error(locked, "unreadable master")
            locked_segment = client.get(local.url("hls", "locked.mp4", SEGMENT_ARTIFACT))
            assert locked_segment.status == NOT_FOUND, (
                f"unreadable segment: {locked_segment.describe()} [{locked_segment.curl()}]"
            )
            _assert_sane_error(locked_segment, "unreadable segment")

            # --- an untouched file is unaffected --------------------------
            stay_master, stay_segment = warm["stay.mp4"]
            assert _master_fingerprint(client, local, "stay.mp4") == stay_master, (
                "an unaffected file's master changed after two files failed"
            )
            assert _segment_fingerprint(client, local, "stay.mp4") == stay_segment, (
                "an unaffected file's segment changed after two files failed"
            )

        assert proc.proc.poll() is None, f"vod died during E4; stderr:\n{proc.stderr_text()}"
        assert "panic" not in proc.stderr_text().lower(), proc.stderr_text()[-2000:]
        assert proc.stop() == 0, f"SIGTERM after E4 exited non-zero; stderr:\n{proc.stderr_text()}"
    finally:
        os.chmod(root / "locked.mp4", 0o644)
        proc.close()


# ---------------------------------------------------------------------------
# E5 -- aborted clients do not leak descriptors
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.needs_spawn
@pytest.mark.timeout(120)
def test_e5_aborted_clients_leave_no_leak(vod_server: VodServer, grammar: Grammar) -> None:
    """200 downloads aborted mid-body: the FD count returns to the baseline.

    The count is read with lsof.  A leak or a stuck handler holds it above the
    baseline for the whole settle window.  Mutation: drop the per-request
    cancel and a blocked writer keeps its socket after the client resets.
    """
    proc = _spawn(vod_server, grammar, vod_server.root, "avc_aac.mp4")
    try:
        time.sleep(0.2)  # let the readiness request's connection finish
        base_fds = _fd_count(proc.pid)

        local = Grammar(grammar.kind, proc.base_url)
        path = urlsplit(local.url("hls", "avc_aac_allkey.mp4", ABORT_SEGMENT)).path
        for _ in range(ABORT_COUNT):
            _abort_mid_body(proc.port, path)

        peak_fds = 0
        settle_deadline = time.monotonic() + SETTLE_TIMEOUT
        while time.monotonic() < settle_deadline:
            fds = _fd_count(proc.pid)
            peak_fds = max(peak_fds, fds)
            if fds <= base_fds + LEAK_SLACK:
                break
            time.sleep(0.25)
        else:
            raise AssertionError(
                f"the FD count did not settle within {SETTLE_TIMEOUT:g}s after {ABORT_COUNT} aborts: "
                f"fds {base_fds} -> {fds} (peak {peak_fds})\n"
                f"stderr:\n{proc.stderr_text()}"
            )

        # A normal request still works after the abuse.
        with Client(proc.base_url, timeout=10.0) as client:
            resp = client.get(local.manifest("hls", "avc_aac.mp4"))
            assert resp.status == OK, f"normal request after aborts: {resp.describe()}"

        assert proc.proc.poll() is None, f"vod died during E5; stderr:\n{proc.stderr_text()}"
        assert "panic" not in proc.stderr_text().lower(), proc.stderr_text()[-2000:]
        print(
            f"E5 baseline fds={base_fds}; "
            f"after {ABORT_COUNT} aborts fds={fds} "
            f"(peak {peak_fds})",
            flush=True,
        )
        assert proc.stop() == 0, f"SIGTERM after E5 exited non-zero; stderr:\n{proc.stderr_text()}"
    finally:
        proc.close()
