"""Shared pytest options and session fixtures for the vod regression suite.

The corpus lock is verified before a test can use corpus paths, and every test
talks to vod through a base URL: spawned from source by default, or attached
with ``--base-url`` (``--no-spawn`` makes that explicit).
"""

from __future__ import annotations

import shutil
from collections.abc import Iterator
from pathlib import Path
from urllib.parse import urlsplit

import pytest

from regression.harness import corpus as corpus_location
from regression.harness.client import Client
from regression.harness.corpus import verify_corpus
from regression.harness.grammar import Grammar
from regression.harness.server import VodServer

pytest_plugins = ["regression.conftest_d"]  # --capture-baseline / --raw-baseline

REPO_ROOT = Path(__file__).resolve().parent.parent


def pytest_addoption(parser) -> None:
    group = parser.getgroup("vod")
    group.addoption(
        "--base-url",
        default=None,
        help="attach to an already-running vod instead of spawning one (implies no process control)",
    )
    group.addoption(
        "--no-spawn",
        action="store_true",
        help="never start vod; requires --base-url",
    )
    group.addoption(
        "--vod-src",
        default=None,
        help="vod source tree: builds the binary without --vod-bin, and holds the corpus without --corpus",
    )
    group.addoption(
        "--vod-bin",
        default=None,
        help="use this prebuilt vod binary instead of building from --vod-src",
    )
    group.addoption(
        "--corpus",
        default=None,
        help="corpus directory (default: <vod-src>/tests/corpus/files)",
    )
    group.addoption(
        "--ffmpeg",
        default=None,
        help="ffmpeg binary for the transcoding tests (group Q); default: ffmpeg from PATH",
    )
    group.addoption(
        "--hwaccel",
        default=None,
        help="hardware backend (e.g. videotoolbox) to force on every transcoding vod it spawns (B8 HG4)",
    )
    group.addoption(
        "--safari",
        action="store_true",
        help="also drive this machine's Safari (group R); off by default",
    )
    group.addoption(
        "--grammar",
        choices=("legacy", "v2"),
        default="legacy",
        help="URL grammar the target understands (default: legacy)",
    )


def pytest_configure(config: pytest.Config) -> None:
    # The parser tests read this at import time.
    corpus_location.DIRECTORY = corpus_location.configured_dir(
        config.getoption("--corpus"), config.getoption("--vod-src")
    )
    base_url = config.getoption("--base-url")
    if config.getoption("--no-spawn") and not base_url:
        raise pytest.UsageError("--no-spawn requires --base-url")
    if base_url:
        parts = urlsplit(base_url)
        if parts.scheme not in ("http", "https") or not parts.netloc:
            raise pytest.UsageError(f"--base-url must be an absolute http(s) URL, got {base_url!r}")


def _corpus_dir(config: pytest.Config) -> Path:
    directory = corpus_location.configured_dir(config.getoption("--corpus"), config.getoption("--vod-src"))
    if directory is None:
        raise pytest.UsageError("pass --corpus DIR, or --vod-src DIR with the corpus under tests/corpus/files")
    return directory


def _corpus_lock(config: pytest.Config) -> Path:
    corpus_dir = _corpus_dir(config)
    return corpus_dir.parent / f"{corpus_dir.name}.sha256"


def pytest_collection_modifyitems(config: pytest.Config, items: list[pytest.Item]) -> None:
    if config.getoption("--base-url"):
        skip_spawn = pytest.mark.skip(reason="attach mode (--base-url): test needs to spawn its own vod")
        for item in items:
            if "needs_spawn" in item.keywords:
                item.add_marker(skip_spawn)
    if shutil.which("ffprobe") is None or shutil.which("ffmpeg") is None:
        skip_ffmpeg = pytest.mark.skip(reason="needs ffmpeg/ffprobe on PATH")
        for item in items:
            if "needs_ffmpeg" in item.keywords:
                item.add_marker(skip_ffmpeg)


@pytest.fixture(scope="session")
def corpus(request: pytest.FixtureRequest) -> dict[str, Path]:
    """Verified ``{basename: path}`` mapping; a mismatch is a hard error."""
    return verify_corpus(_corpus_dir(request.config), _corpus_lock(request.config))


@pytest.fixture(scope="session")
def vod_server(request: pytest.FixtureRequest) -> Iterator[VodServer]:
    """The target under test: spawned from source or attached by URL."""
    base_url = request.config.getoption("--base-url")
    if base_url:
        server = VodServer(base_url=base_url)
        yield server
        return

    request.getfixturevalue("corpus")  # verify the lock before serving anything from it
    probe = Grammar(request.config.getoption("--grammar"), "http://127.0.0.1")
    ready_path = urlsplit(probe.manifest("hls", "avc_aac.mp4")).path
    server = VodServer(
        vod_src=request.config.getoption("--vod-src"),
        vod_bin=request.config.getoption("--vod-bin"),
        root=_corpus_dir(request.config),
        ready_path=ready_path,
    )
    server.start()
    try:
        yield server
    finally:
        server.close()


@pytest.fixture(scope="session")
def grammar(vod_server: VodServer, request: pytest.FixtureRequest) -> Grammar:
    return Grammar(request.config.getoption("--grammar"), vod_server.base_url)


@pytest.fixture(scope="session")
def client(vod_server: VodServer) -> Iterator[Client]:
    http = Client(vod_server.base_url)
    try:
        yield http
    finally:
        http.close()


# ---------------------------------------------------------------------------
# Transcoding (group Q, HT): servers started with -ffmpeg
# ---------------------------------------------------------------------------


@pytest.fixture(scope="session")
def ffmpeg_path(request: pytest.FixtureRequest) -> str:
    """The ffmpeg vod is told to use: ``--ffmpeg`` or the one on PATH."""
    option = request.config.getoption("--ffmpeg")
    path = option or shutil.which("ffmpeg")
    if not path:
        pytest.skip("needs ffmpeg on PATH (or --ffmpeg)")
    return path


def _assert_clean_stop(server: VodServer, label: str) -> None:
    server.stop()
    assert not server.orphans, f"{label}: processes left in vod's process group after exit: {server.orphans}"


def _start_transcode_server(
    vod_server: VodServer,
    request: pytest.FixtureRequest,
    ffmpeg_path: str,
    tdir: Path,
    root: Path,
    flags: tuple[str, ...],
    ready_timeout: float,
    ready_headers: dict[str, str] | None = None,
) -> VodServer:
    if not vod_server.spawned:
        pytest.skip("attach mode: transcoding tests need to spawn their own vod")
    args = list(flags)
    if "-ffmpeg" not in args:
        args += ["-ffmpeg", ffmpeg_path]
    if "-transcode-dir" not in args:
        args += ["-transcode-dir", str(tdir)]
    hwaccel = request.config.getoption("--hwaccel")
    if hwaccel and "-hwaccel" not in args:
        args += ["-hwaccel", hwaccel]
    probe = Grammar(request.config.getoption("--grammar"), "http://127.0.0.1")
    server = VodServer(
        vod_bin=vod_server.binary_path,
        root=root,
        extra_args=args,
        ready_path=urlsplit(probe.manifest("hls", "avc_aac.mp4")).path,
        ready_timeout=ready_timeout,
        new_session=True,
        ready_headers=ready_headers,
    )
    server.tdir = tdir  # type: ignore[attr-defined]
    server.start()
    return server


@pytest.fixture(scope="session")
def transcode_server(
    vod_server: VodServer,
    request: pytest.FixtureRequest,
    ffmpeg_path: str,
    corpus: dict[str, Path],
    tmp_path_factory: pytest.TempPathFactory,
) -> Iterator[VodServer]:
    """A shared vod over the corpus with ``-ffmpeg`` and a private transcode dir."""
    tdir = tmp_path_factory.mktemp("transcode-session") / "tdir"
    server = _start_transcode_server(
        vod_server, request, ffmpeg_path, tdir, _corpus_dir(request.config), (), 60.0
    )
    try:
        yield server
    finally:
        _assert_clean_stop(server, "session transcode server")


@pytest.fixture
def spawn_transcode(
    vod_server: VodServer,
    request: pytest.FixtureRequest,
    ffmpeg_path: str,
    corpus: dict[str, Path],
) -> Iterator:
    """Factory ``spawn_transcode(tmp_path, *flags, root=None)`` -> started VodServer.

    Adds ``-ffmpeg`` and a private ``-transcode-dir`` unless the flags carry
    them. Every server it made is stopped at teardown and must leave no
    process behind in its group.
    """
    made: list[VodServer] = []

    def factory(
        tmp_path: Path,
        *flags: str,
        root: Path | None = None,
        ready_timeout: float = 60.0,
        ready_headers: dict[str, str] | None = None,
    ) -> VodServer:
        server = _start_transcode_server(
            vod_server,
            request,
            ffmpeg_path,
            tmp_path / "tdir",
            root or _corpus_dir(request.config),
            flags,
            ready_timeout,
            ready_headers,
        )
        made.append(server)
        return server

    try:
        yield factory
    finally:
        problems = []
        for server in made:
            server.stop()
            if server.orphans:
                problems.append(server.orphans)
        assert not problems, f"processes left in a transcode server's group after exit: {problems}"


@pytest.fixture(scope="session")
def long_root(
    vod_server: VodServer,
    request: pytest.FixtureRequest,
    corpus: dict[str, Path],
    tmp_path_factory: pytest.TempPathFactory,
) -> Path:
    """A content root with ``long_720p.mp4`` (300 s, 1280x720) and ``avc_aac.mp4``.

    ``real_world_1min.mkv`` is not in the corpus, so the long source is
    generated with ffmpeg (testsrc2 + sine) once per session.
    """
    from regression.harness import transcode

    if shutil.which("ffmpeg") is None:
        pytest.skip("needs ffmpeg on PATH")
    root = tmp_path_factory.mktemp("transcode-root")
    shutil.copyfile(corpus["avc_aac.mp4"], root / "avc_aac.mp4")
    transcode.make_long_source(root / LONG_FIXTURE)
    return root


LONG_FIXTURE = "long_720p.mp4"
