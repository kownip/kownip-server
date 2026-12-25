"""Lifecycle for a vod process (spawn) or a pre-existing base URL (attach).

Spawn mode builds ``vod-test-server``, which makes the same engine call as
moss, from a vod source tree (or uses a prebuilt binary), picks a free port,
waits for a corpus manifest to answer 200 and captures stdout/stderr for
failure reports. Attach mode never owns a process.
"""

from __future__ import annotations

import json
import os
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Sequence


class NotSpawned(RuntimeError):
    """Raised for process control that attach mode cannot provide."""


class ServerStartError(RuntimeError):
    """Raised when a spawned vod fails to build, exit cleanly or become ready."""

    def __init__(self, message: str, *, returncode: int | None = None, stderr: str = ""):
        super().__init__(message)
        self.returncode = returncode
        self.stderr = stderr


def _free_port() -> int:
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]
    finally:
        sock.close()


def _ps() -> list[tuple[int, int, int, str]]:
    """``(pid, ppid, pgid, command)`` for every process."""
    out = subprocess.run(
        ["ps", "-A", "-o", "pid=,ppid=,pgid=,command="], capture_output=True, text=True, timeout=15
    ).stdout
    rows = []
    for line in out.splitlines():
        parts = line.split(None, 3)
        if len(parts) >= 3 and all(p.isdigit() for p in parts[:3]):
            rows.append((int(parts[0]), int(parts[1]), int(parts[2]), parts[3] if len(parts) > 3 else ""))
    return rows


def children_of(pid: int) -> list[tuple[int, str]]:
    """Direct children of ``pid`` as ``(pid, command line)``."""
    return [(p, cmd) for p, ppid, _, cmd in _ps() if ppid == pid]


def _reap_group(pgid: int) -> list[int]:
    """Wait up to 5 s for the group to empty; SIGKILL what is left and return it."""
    deadline = time.monotonic() + 5.0
    left: list[int] = []
    while True:
        left = [p for p, _, g, _ in _ps() if g == pgid]
        if not left or time.monotonic() > deadline:
            break
        time.sleep(0.1)
    if left:
        try:
            os.killpg(pgid, signal.SIGKILL)
        except OSError:
            pass
    return left


class VodServer:
    """A running vod target.

    Guarantees: ``start`` returns only once the server answers the readiness
    manifest with 200; ``stop`` leaves no process behind (SIGTERM, then SIGKILL
    after 10 s) and returns the exit code.
    """

    def __init__(
        self,
        *,
        base_url: str | None = None,
        vod_src: str | Path | None = None,
        vod_bin: str | Path | None = None,
        root: str | Path | None = None,
        extra_args: Sequence[str] = (),
        ready_path: str | None = None,
        ready_timeout: float = 15.0,
        build_timeout: float = 120.0,
        new_session: bool = False,
        ready_headers: dict[str, str] | None = None,
    ):
        self.ready_headers = dict(ready_headers or {})
        self.extra_args = list(extra_args)
        #: start vod in its own process group so stop() can reap ffmpeg children
        self.new_session = new_session
        #: pids still alive in vod's process group after vod exited (new_session only)
        self.orphans: list[int] = []
        self.ready_path = ready_path
        self.ready_timeout = ready_timeout
        self.build_timeout = build_timeout

        if base_url is not None and not base_url:
            raise ValueError("base_url must not be empty")
        self._attach = base_url is not None
        self._base_url = base_url.rstrip("/") if base_url else None
        self._vod_src = Path(vod_src).resolve() if vod_src else None
        self._vod_bin = Path(vod_bin).resolve() if vod_bin else None
        self._root = Path(root).resolve() if root else None
        self._proc: subprocess.Popen | None = None
        self._port: int | None = None
        self._work_dir: Path | None = None
        self._binary: Path | None = None
        self._opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self._stdout_path: Path | None = None
        self._stderr_path: Path | None = None
        self._stdout_file = None
        self._stderr_file = None

        if self._attach:
            if self._vod_src or self._vod_bin or self._root:
                raise ValueError("attach mode (base_url) and spawn options are mutually exclusive")
            return
        if not self._vod_src and not self._vod_bin:
            raise ValueError("spawn mode needs vod_src or vod_bin")
        if self._root is None:
            raise ValueError("spawn mode needs root")
        if not self.ready_path:
            raise ValueError("spawn mode needs ready_path")

    @property
    def spawned(self) -> bool:
        """True when this object owns the server process."""
        return not self._attach

    @property
    def base_url(self) -> str:
        if self._attach:
            assert self._base_url is not None
            return self._base_url
        if self._base_url is None:
            raise RuntimeError("server has not been started")
        return self._base_url

    @property
    def binary_path(self) -> Path | None:
        """The built or supplied binary, for tests that need a second instance."""
        return self._binary

    @property
    def root(self) -> Path:
        """The content root the spawned server serves."""
        if self._root is None:
            raise RuntimeError("attach mode has no content root")
        return self._root

    def _ensure_work_dir(self) -> Path:
        if self._work_dir is None:
            self._work_dir = Path(tempfile.mkdtemp(prefix="vod-test-"))
        return self._work_dir

    def _build(self) -> Path:
        if self._vod_bin is not None:
            if not self._vod_bin.is_file():
                raise ServerStartError(f"vod binary not found: {self._vod_bin}")
            return self._vod_bin
        assert self._vod_src is not None
        if not self._vod_src.is_dir():
            raise ServerStartError(f"vod source not found: {self._vod_src}")
        try:
            metadata = subprocess.run(
                ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
                cwd=self._vod_src,
                capture_output=True,
                text=True,
                timeout=self.build_timeout,
                check=True,
            )
            # vod is a workspace member: cargo builds into the workspace's target.
            binary = Path(json.loads(metadata.stdout)["target_directory"]) / "release" / "vod-test-server"
            completed = subprocess.run(
                [
                    "cargo", "build", "-p", "vod", "--locked", "--release",
                    "--features", "test-server", "--bin", "vod-test-server",
                ],
                cwd=self._vod_src,
                capture_output=True,
                text=True,
                timeout=self.build_timeout,
            )
        except subprocess.TimeoutExpired as exc:
            raise ServerStartError(
                f"cargo build timed out after {self.build_timeout:g}s in {self._vod_src}"
            ) from exc
        except subprocess.CalledProcessError as exc:
            raise ServerStartError(
                f"cargo metadata failed in {self._vod_src} (exit {exc.returncode})\n{exc.stderr}",
                returncode=exc.returncode,
                stderr=exc.stderr,
            ) from exc
        except OSError as exc:
            raise ServerStartError(f"cannot run cargo build in {self._vod_src}: {exc}") from exc
        if completed.returncode != 0:
            raise ServerStartError(
                f"cargo build failed in {self._vod_src} (exit {completed.returncode})\n"
                f"stdout:\n{completed.stdout}\nstderr:\n{completed.stderr}",
                returncode=completed.returncode,
                stderr=completed.stderr,
            )
        return binary

    def _open_logs(self) -> None:
        work_dir = self._ensure_work_dir()
        self._stdout_path = work_dir / "vod.stdout.log"
        self._stderr_path = work_dir / "vod.stderr.log"
        self._stdout_file = self._stdout_path.open("wb", buffering=0)
        self._stderr_file = self._stderr_path.open("wb", buffering=0)

    def _close_logs(self) -> None:
        for handle in (self._stdout_file, self._stderr_file):
            if handle is not None:
                handle.close()
        self._stdout_file = None
        self._stderr_file = None

    def _log_text(self, path: Path | None) -> str:
        if path is None or not path.exists():
            return ""
        return path.read_text(encoding="utf-8", errors="replace")

    def _probe_ready(self) -> bool:
        assert self._port is not None and self.ready_path is not None
        url = f"http://127.0.0.1:{self._port}{self.ready_path}"
        try:
            request = urllib.request.Request(url, headers=self.ready_headers)
            with self._opener.open(request, timeout=1.0) as response:
                return response.status == 200
        except (urllib.error.URLError, OSError):
            return False

    def _fail(self, message: str, returncode: int | None = None) -> ServerStartError:
        stderr = self.stderr_text()
        if stderr:
            message = f"{message}\nvod stderr:\n{stderr}"
        self.close()
        return ServerStartError(message, returncode=returncode, stderr=stderr)

    def start(self) -> None:
        """Start (spawn) the server and wait for the readiness manifest."""
        if self._attach:
            return
        if self._proc is not None:
            raise RuntimeError("vod is already running; call stop() or restart()")
        try:
            binary = self._build()
        except ServerStartError:
            self.close()
            raise
        self._binary = binary
        if self._port is None:  # a restart keeps its port so session clients stay valid
            self._port = _free_port()
        self._base_url = f"http://127.0.0.1:{self._port}"
        self._open_logs()
        args = [
            str(binary),
            "-root",
            str(self._root),
            "-listen",
            f"127.0.0.1:{self._port}",
            *self.extra_args,
        ]
        try:
            self._proc = subprocess.Popen(
                args,
                stdin=subprocess.DEVNULL,
                stdout=self._stdout_file,
                stderr=self._stderr_file,
                start_new_session=self.new_session,
            )
        except OSError as exc:
            self._close_logs()
            raise self._fail(f"cannot start {binary}: {exc}") from exc

        deadline = time.monotonic() + self.ready_timeout
        while time.monotonic() < deadline:
            code = self._proc.poll()
            if code is not None:
                raise self._fail(
                    f"vod exited with code {code} before becoming ready ({self._base_url})",
                    returncode=code,
                )
            if self._probe_ready():
                return
            time.sleep(0.05)
        raise self._fail(
            f"vod did not answer {self.ready_path} within {self.ready_timeout:g}s at {self._base_url}"
        )

    def stop(self) -> int | None:
        """Stop a spawned server (SIGTERM, then SIGKILL) and return its exit code."""
        if self._attach:
            return None
        proc = self._proc
        if proc is None:
            self._close_logs()
            return None
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
        code = proc.returncode
        if self.new_session:
            self.orphans = _reap_group(proc.pid)
        self._proc = None
        self._close_logs()
        return code

    @property
    def pid(self) -> int:
        """The pid of the running spawned process."""
        if self._proc is None:
            raise RuntimeError("vod is not running")
        return self._proc.pid

    def children(self) -> list[tuple[int, str]]:
        """``(pid, command line)`` of vod's direct children (its ffmpeg runs)."""
        return children_of(self.pid)

    def restart(self) -> None:
        """Stop and start the server; the base URL may change (new free port)."""
        if self._attach:
            raise NotSpawned("attach mode has no process to restart")
        self.stop()
        self.start()

    def stderr_text(self) -> str:
        """Return everything the spawned process wrote to stderr."""
        return self._log_text(self._stderr_path)

    def close(self) -> None:
        """Stop the process (if any) and remove the temporary build/log directory."""
        self.stop()
        if self._work_dir is not None and self._work_dir.exists():
            shutil.rmtree(self._work_dir, ignore_errors=True)
        self._work_dir = None
        self._stdout_path = None
        self._stderr_path = None
        if self._vod_src is not None:
            self._binary = None

    def __enter__(self) -> "VodServer":
        self.start()
        return self

    def __exit__(self, *exc_info) -> None:
        self.close()
