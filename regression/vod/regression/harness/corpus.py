"""Corpus lock verification.

The lock file lists ``<sha256>  <path>`` lines; files are matched by basename.
A missing, changed or unlocked file is a hard error: skipping the check would
skip the only guard against silently testing different media.
"""

from __future__ import annotations

import hashlib
import string
from pathlib import Path, PurePosixPath


#: The corpus of this run, from the options (set in ``conftest.py``); None without them.
DIRECTORY: Path | None = None


def configured_dir(corpus: str | None, vod_src: str | None) -> Path | None:
    """``--corpus``, else the corpus inside ``--vod-src``, else None."""
    if corpus:
        return Path(corpus).resolve()
    if vod_src:
        return Path(vod_src).resolve() / "tests" / "corpus" / "files"
    return None


class CorpusError(RuntimeError):
    """Raised when the corpus does not match its lock file."""

    def __init__(
        self,
        message: str,
        *,
        missing: list[str] | None = None,
        changed: list[str] | None = None,
        extra: list[str] | None = None,
    ):
        super().__init__(message)
        self.missing = sorted(missing or [])
        self.changed = sorted(changed or [])
        self.extra = sorted(extra or [])


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def _read_lock(lock_file: Path) -> dict[str, str]:
    entries: dict[str, str] = {}
    try:
        text = lock_file.read_text(encoding="utf-8")
    except OSError as exc:
        raise CorpusError(f"cannot read corpus lock {lock_file}: {exc}") from exc
    for lineno, line in enumerate(text.splitlines(), 1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split()
        if len(parts) != 2:
            raise CorpusError(f"{lock_file}:{lineno}: expected '<sha256>  <path>', got {line!r}")
        digest, locked_path = parts
        if len(digest) != 64 or any(ch not in string.hexdigits for ch in digest):
            raise CorpusError(f"{lock_file}:{lineno}: malformed sha256 {digest!r}")
        name = PurePosixPath(locked_path).name
        if not name or name in (".", ".."):
            raise CorpusError(f"{lock_file}:{lineno}: no file name in {locked_path!r}")
        if name in entries:
            raise CorpusError(f"{lock_file}:{lineno}: duplicate lock entry for {name!r}")
        entries[name] = digest.lower()
    if not entries:
        raise CorpusError(f"corpus lock {lock_file} lists no files")
    return entries


def verify_corpus(corpus_dir: str | Path, lock_file: str | Path) -> dict[str, Path]:
    """Verify every locked file and return ``{basename: path}``.

    Guarantees: raises ``CorpusError`` listing all missing, changed and
    unlocked files; never returns a mapping for an unverified corpus.
    """
    corpus_dir = Path(corpus_dir)
    lock_file = Path(lock_file)
    if not corpus_dir.is_dir():
        raise CorpusError(f"corpus directory not found: {corpus_dir}")
    if not lock_file.is_file():
        raise CorpusError(f"corpus lock not found: {lock_file}")

    entries = _read_lock(lock_file)
    missing: list[str] = []
    changed: list[str] = []
    paths: dict[str, Path] = {}
    for name, expected in sorted(entries.items()):
        path = corpus_dir / name
        if not path.is_file():
            missing.append(name)
            continue
        if _sha256(path) != expected:
            changed.append(name)
        paths[name] = path

    extra = sorted(path.name for path in corpus_dir.iterdir() if path.is_file() and path.name not in entries)
    if missing or changed or extra:
        details = []
        if missing:
            details.append("missing: " + ", ".join(missing))
        if changed:
            details.append("changed: " + ", ".join(changed))
        if extra:
            details.append("unlocked: " + ", ".join(extra))
        raise CorpusError(
            f"corpus {corpus_dir} does not match lock {lock_file} ({'; '.join(details)})",
            missing=missing,
            changed=changed,
            extra=extra,
        )
    return paths
