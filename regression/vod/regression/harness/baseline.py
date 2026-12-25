"""Byte baseline capture, normalisation and comparison for group D.

A cell is one ``(protocol, fixture, artifact)`` response from the fixture x
shape matrix copied from ``vod/snapshot_test.go``.  The baseline records the
status, content type, body length and SHA-256 of the raw body, plus a
``normalized_sha256`` for manifests.

Normalisation is what lets the baseline survive the route grammar change
(stage 2b) and absolute -> relative manifest URLs (stage 6): every URL the
strict parsers find in a manifest is resolved with ``urljoin`` against the
manifest's own URL and replaced in the text by ``{item}/<artifact>`` where
``<artifact>`` is the resolved URL's last path segment plus query.  Host, port,
route prefix and fixture id therefore never reach the compared hash.

Capture is only performed by the test when ``--capture-baseline`` is given;
``compare`` never writes.  Text bodies are stored next to the index so a
failure can be reported as a unified diff.
"""

from __future__ import annotations

import difflib
import hashlib
import json
import re
import shlex
import shutil
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable, Sequence
from urllib.parse import urljoin, urlsplit

from regression.harness import m3u8, mpd

REPO_ROOT = Path(__file__).resolve().parents[2]
MANIFEST_SUFFIXES = frozenset({".m3u8", ".mpd"})
TEXT_SUFFIXES = MANIFEST_SUFFIXES | {".vtt"}

#: Maximum number of differing cells described in one failure.
DIFF_BUDGET = 50

# Normalisation only uses the last path segment of a resolved URL, so a
# synthetic origin reproduces the same artifact for relative and absolute
# manifest URLs alike (the real capture URL is ephemeral).
_SYNTHETIC_BASE = "http://baseline.invalid"


class BaselineError(RuntimeError):
    """Raised when a baseline file or manifest cannot be normalised."""


def sha256_hex(data: bytes) -> str:
    """Return the lower-case hex SHA-256 of *data*."""
    return hashlib.sha256(data).hexdigest()


def artifact_suffix(artifact: str) -> str:
    """Return the lower-case extension of an artifact name (no query)."""
    return Path(artifact.split("?", 1)[0]).suffix.lower()


def is_manifest(artifact: str) -> bool:
    """True for HLS playlists and DASH MPDs."""
    return artifact_suffix(artifact) in MANIFEST_SUFFIXES


def stores_body(status: int, artifact: str) -> bool:
    """True when the plan stores the full body: a 2xx text artifact."""
    return 200 <= status < 300 and artifact_suffix(artifact) in TEXT_SUFFIXES


def _artifact_of(url: str) -> str:
    """Last path segment of *url* plus its query, as used in the placeholder."""
    parts = urlsplit(url)
    name = parts.path.rsplit("/", 1)[-1]
    return f"{name}?{parts.query}" if parts.query else name


def _hls_literals(playlist: m3u8.MasterPlaylist | m3u8.MediaPlaylist) -> set[str]:
    if isinstance(playlist, m3u8.MasterPlaylist):
        uris = [variant.uri for variant in playlist.variants]
        uris.extend(variant.uri for variant in playlist.iframe_variants)
        uris.extend(rendition.uri for rendition in playlist.renditions if rendition.uri)
    else:
        uris = [segment.uri for segment in playlist.segments]
        if playlist.map is not None:
            uris.append(playlist.map.uri)
        uris.extend(key.uri for key in playlist.keys if key.uri)
    return {uri for uri in uris if uri}


def _mpd_literals(document: mpd.Mpd) -> set[str]:
    uris: set[str] = set()

    def add_base(value: str | None) -> None:
        if value:
            uris.add(value)

    def add_template(template: mpd.SegmentTemplate | None) -> None:
        if template is None:
            return
        if template.initialization:
            uris.add(template.initialization)
        if template.media:
            uris.add(template.media)

    add_base(document.base_url)
    for period in document.periods:
        add_base(period.base_url)
        add_template(period.segment_template)
        for adaptation_set in period.adaptation_sets:
            add_base(adaptation_set.base_url)
            add_template(adaptation_set.segment_template)
            for representation in adaptation_set.representations:
                add_base(representation.base_url)
                add_template(representation.segment_template)
    return uris


def _mpd_literals_from_xml(text: str, manifest_url: str) -> set[str]:
    """URL literals from a well-formed MPD the strict parser refused.

    The strict ``mpd.parse`` requires ``Representation@bandwidth >= 1``, but
    vod legitimately serves the WebVTT DASH manifest with ``bandwidth="0"``
    (its text Representation).  Normalisation cannot fail on a cell the server
    answers 200 for, so fall back to walking the same URL-bearing constructs
    (``BaseURL`` text and ``SegmentTemplate@media/initialization``) from a
    strictly parsed XML tree.  Structural validation remains RW4's job.
    """
    try:
        root = ET.fromstring(text)
    except ET.ParseError as exc:
        raise BaselineError(f"cannot parse DASH manifest {manifest_url}: {exc}") from exc

    literals: set[str] = set()

    def local(tag: str) -> str:
        return tag.rsplit("}", 1)[-1]

    for element in root.iter():
        if local(element.tag) == "BaseURL":
            value = (element.text or "").strip()
            if value:
                literals.add(value)
        elif local(element.tag) == "SegmentTemplate":
            for attribute in ("media", "initialization"):
                value = element.get(attribute)
                if value:
                    literals.add(value)
    return literals


def normalize_manifest(text: str, manifest_url: str, artifact: str | None = None) -> str:
    """Replace every manifest URL literal with ``{item}/<artifact>``.

    URLs are found with the strict parsers, resolved with ``urljoin`` against
    *manifest_url*, and rewritten in one pass (longest literal first, so one
    URL can never be rewritten inside another).  A literal the parser found
    but could not be located verbatim in the text is an error: silently
    comparing a partially normalised manifest would hide a regression.
    """
    suffix = artifact_suffix(artifact or urlsplit(manifest_url).path)
    if suffix == ".m3u8":
        try:
            playlist = m3u8.parse(text, manifest_url)
        except m3u8.ParseError as exc:
            raise BaselineError(f"cannot parse HLS manifest {manifest_url}: {exc}") from exc
        literals = _hls_literals(playlist)
    elif suffix == ".mpd":
        try:
            document = mpd.parse(text, manifest_url)
        except mpd.ParseError:
            # A served 200 must still be comparable; see _mpd_literals_from_xml.
            literals = _mpd_literals_from_xml(text, manifest_url)
        else:
            literals = _mpd_literals(document)
    else:
        raise BaselineError(f"not a manifest artifact: {artifact or manifest_url!r}")

    replacements = {
        literal: "{item}/" + _artifact_of(urljoin(manifest_url, literal))
        for literal in literals
    }
    if not replacements:
        return text

    missing = sorted(literal for literal in replacements if literal not in text)
    if missing:
        raise BaselineError(
            f"normalisation found URLs that are not present verbatim in {manifest_url}: "
            + ", ".join(repr(item) for item in missing)
        )

    ordered = sorted(replacements, key=len, reverse=True)
    pattern = re.compile("|".join(re.escape(literal) for literal in ordered))
    return pattern.sub(lambda match: replacements[match.group(0)], text)


def normalized_sha256(data: bytes, manifest_url: str, artifact: str | None = None) -> str:
    """SHA-256 of the normalised manifest text; *data* must be UTF-8."""
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise BaselineError(f"manifest {manifest_url} is not valid UTF-8: {exc}") from exc
    return sha256_hex(normalize_manifest(text, manifest_url, artifact).encode("utf-8"))


@dataclass(frozen=True)
class Cell:
    """One recorded or live matrix cell."""

    proto: str
    fixture: str
    artifact: str
    status: int
    content_type: str
    content_length: int
    sha256: str
    normalized_sha256: str | None

    @property
    def key(self) -> str:
        return f"{self.proto}/{self.fixture}/{self.artifact}"

    def to_mapping(self) -> dict[str, object]:
        return {
            "proto": self.proto,
            "fixture": self.fixture,
            "artifact": self.artifact,
            "status": self.status,
            "content_type": self.content_type,
            "content_length": self.content_length,
            "sha256": self.sha256,
            "normalized_sha256": self.normalized_sha256,
        }

    @classmethod
    def from_mapping(cls, raw: dict[str, object]) -> "Cell":
        try:
            return cls(
                proto=str(raw["proto"]),
                fixture=str(raw["fixture"]),
                artifact=str(raw["artifact"]),
                status=int(raw["status"]),  # type: ignore[arg-type]
                content_type=str(raw["content_type"]),
                content_length=int(raw["content_length"]),  # type: ignore[arg-type]
                sha256=str(raw["sha256"]),
                normalized_sha256=(
                    None if raw.get("normalized_sha256") is None else str(raw["normalized_sha256"])
                ),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise BaselineError(f"malformed baseline cell {raw!r}: {exc}") from exc


@dataclass(frozen=True)
class LiveResponse:
    """One live HTTP response, carrying the body for body/diff checks."""

    proto: str
    fixture: str
    artifact: str
    url: str
    status: int
    content_type: str
    body: bytes

    @property
    def key(self) -> str:
        return f"{self.proto}/{self.fixture}/{self.artifact}"

    @property
    def sha256(self) -> str:
        return sha256_hex(self.body)

    @property
    def content_length(self) -> int:
        return len(self.body)

    @property
    def normalized_sha256(self) -> str | None:
        if not (200 <= self.status < 300 and is_manifest(self.artifact)):
            return None
        return normalized_sha256(self.body, self.url, self.artifact)

    def curl(self) -> str:
        return f"curl -i {shlex.quote(self.url)}"

    def to_cell(self) -> Cell:
        return Cell(
            proto=self.proto,
            fixture=self.fixture,
            artifact=self.artifact,
            status=self.status,
            content_type=self.content_type,
            content_length=self.content_length,
            sha256=self.sha256,
            normalized_sha256=self.normalized_sha256,
        )


def fetch(client, grammar, proto: str, fixture: str, artifact: str) -> LiveResponse:
    """Request one matrix cell and capture its full body."""
    url = grammar.url(proto, fixture, artifact)
    response = client.get(url)
    return LiveResponse(
        proto=proto,
        fixture=fixture,
        artifact=artifact,
        url=url,
        status=response.status,
        content_type=response.header("content-type") or "",
        body=response.body,
    )


def _validate_unique(cells: Iterable[Cell]) -> None:
    seen: set[str] = set()
    duplicates: set[str] = set()
    for cell in cells:
        if cell.key in seen:
            duplicates.add(cell.key)
        seen.add(cell.key)
    if duplicates:
        raise BaselineError("duplicate baseline cells: " + ", ".join(sorted(duplicates)))


def json_path(root: Path, grammar_kind: str) -> Path:
    """``baselines/regression-<grammar>.json`` under *root* (default repo root)."""
    return root / "baselines" / f"regression-{grammar_kind}.json"


def bodies_dir(root: Path, grammar_kind: str) -> Path:
    """``baselines/regression-<grammar>/bodies`` under *root*."""
    return root / "baselines" / f"regression-{grammar_kind}" / "bodies"


def capture(
    responses: Sequence[LiveResponse],
    index_path: Path,
    stored_bodies: Path,
    grammar_kind: str,
) -> None:
    """Rewrite the baseline index and text bodies from live responses.

    The body tree is removed first so an artifact that stops producing a text
    body cannot leave a stale file behind.  Nothing here depends on time or on
    the listen port, so two captures against the same target are byte-identical.
    """
    cells = [response.to_cell() for response in responses]
    _validate_unique(cells)

    if stored_bodies.exists():
        shutil.rmtree(stored_bodies)
    stored_bodies.mkdir(parents=True)

    for response in responses:
        if not stores_body(response.status, response.artifact):
            continue
        path = stored_bodies / response.proto / response.fixture / response.artifact
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(response.body)

    cells.sort(key=lambda cell: (cell.proto, cell.fixture, cell.artifact))
    payload = {"grammar": grammar_kind, "cells": [cell.to_mapping() for cell in cells]}
    index_path.parent.mkdir(parents=True, exist_ok=True)
    index_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")


def load(index_path: Path) -> list[Cell]:
    """Load a baseline index; a missing or malformed file is a hard error."""
    try:
        raw = json.loads(index_path.read_text(encoding="utf-8"))
    except OSError as exc:
        raise BaselineError(
            f"cannot read byte baseline {index_path}: {exc} "
            "(record it with --capture-baseline)"
        ) from exc
    except json.JSONDecodeError as exc:
        raise BaselineError(f"cannot parse byte baseline {index_path}: {exc}") from exc

    if isinstance(raw, dict):
        entries = raw.get("cells")
    else:  # accept a bare list as well; older captures may be just the cells
        entries = raw
    if not isinstance(entries, list):
        raise BaselineError(f"{index_path}: expected a 'cells' list")
    cells = [Cell.from_mapping(entry) for entry in entries if isinstance(entry, dict)]
    if len(cells) != len(entries):
        raise BaselineError(f"{index_path}: every cell must be an object")
    _validate_unique(cells)
    return cells


def _manifest_base(cell: Cell) -> str:
    """A stable stand-in for the manifest URL used when normalising a stored body."""
    return f"{_SYNTHETIC_BASE}/{cell.proto}/{cell.fixture}/{cell.artifact}"


def _unified_diff(want: str, got: str, key: str) -> str:
    lines = list(
        difflib.unified_diff(
            want.splitlines(keepends=True),
            got.splitlines(keepends=True),
            fromfile=f"baseline/{key}",
            tofile=f"live/{key}",
            n=2,
        )
    )
    if len(lines) > 60:
        lines = lines[:60] + ["... (diff truncated)\n"]
    return "".join(lines)


def _body_diff(path: Path, want: bytes, got: bytes) -> str:
    try:
        want_text = want.decode("utf-8")
        got_text = got.decode("utf-8")
    except UnicodeDecodeError:
        return ""
    return _unified_diff(want_text, got_text, path.as_posix())


def compare(
    recorded: Sequence[Cell],
    live: Sequence[LiveResponse],
    *,
    raw: bool,
    bodies: Path,
) -> tuple[list[str], int]:
    """Compare live responses with the baseline.

    Returns ``(messages, differing_cells)``; ``messages`` is capped at
    :data:`DIFF_BUDGET`.  In normalised mode (the default) a manifest is
    compared by ``normalized_sha256`` and its raw length/hash are ignored,
    because both embed the ephemeral listen port and the route prefix.  The
    stored bodies are still checked for integrity and diffed for readability.
    """
    wanted = {cell.key: cell for cell in recorded}
    produced = {response.key: response for response in live}
    reported: list[str] = []
    differing = 0

    for key in sorted(set(wanted) | set(produced)):
        want = wanted.get(key)
        got = produced.get(key)
        problems: list[str] = []
        details: list[str] = []

        if want is None:
            assert got is not None
            problems.append("produced by the matrix but missing from the baseline (recapture with --capture-baseline)")
        elif got is None:
            problems.append("recorded in the baseline but not produced by this matrix (recapture with --capture-baseline)")
        else:
            if got.status != want.status:
                problems.append(f"status {want.status} -> {got.status}")
            if got.content_type != want.content_type:
                problems.append(f"content_type {want.content_type!r} -> {got.content_type!r}")

            # Only a served manifest can be normalised; a 400/404 body for an
            # artifact with a manifest extension is compared like any other
            # body (it has no normalized_sha256 in the baseline).
            manifest = is_manifest(got.artifact) and 200 <= got.status < 300
            if manifest and not raw:
                actual = got.normalized_sha256
                if want.normalized_sha256 is None:
                    problems.append("baseline has no normalized_sha256 for a manifest")
                elif actual != want.normalized_sha256:
                    problems.append(f"normalized_sha256 {want.normalized_sha256} -> {actual}")
            else:
                if got.content_length != want.content_length:
                    problems.append(f"content_length {want.content_length} -> {got.content_length}")
                if got.sha256 != want.sha256:
                    problems.append(f"sha256 {want.sha256} -> {got.sha256}")

            if stores_body(want.status, want.artifact):
                path = bodies / want.proto / want.fixture / want.artifact
                try:
                    stored = path.read_bytes()
                except OSError as exc:
                    problems.append(f"stored body {path}: {exc}")
                else:
                    if sha256_hex(stored) != want.sha256:
                        problems.append("stored body sha256 does not match the baseline sha256")
                    if manifest and not raw:
                        try:
                            stored_normalized = normalize_manifest(
                                stored.decode("utf-8"), _manifest_base(want), want.artifact
                            )
                            live_normalized = normalize_manifest(
                                got.body.decode("utf-8"), got.url, got.artifact
                            )
                        except (UnicodeDecodeError, BaselineError) as exc:
                            problems.append(f"stored/live manifest cannot be normalised: {exc}")
                        else:
                            if sha256_hex(stored_normalized.encode("utf-8")) != want.normalized_sha256:
                                problems.append(
                                    "stored body does not normalise to the baseline normalized_sha256"
                                )
                            if stored_normalized != live_normalized:
                                details.append(_unified_diff(stored_normalized, live_normalized, key))
                    elif stored != got.body:
                        problems.append("raw body differs from the stored body")
                        details.append(_body_diff(path, stored, got.body))

        if not problems:
            continue
        differing += 1
        if len(reported) >= DIFF_BUDGET:
            continue
        location = f" [{got.curl()}]" if got is not None else ""
        message = f"{key}: {'; '.join(problems)}{location}"
        if details:
            message += "\n" + "\n".join(details)
        reported.append(message)

    return reported, differing


def compare_samples(
    wanted: Sequence[LiveResponse],
    produced: Sequence[LiveResponse],
) -> tuple[list[str], int]:
    """Compare two live runs without a baseline file (D3).

    Manifests are compared in normalised form because two freshly spawned
    processes listen on different ports; everything else is compared by raw
    bytes.
    """
    want_by_key = {response.key: response for response in wanted}
    got_by_key = {response.key: response for response in produced}
    reported: list[str] = []
    differing = 0

    for key in sorted(set(want_by_key) | set(got_by_key)):
        want = want_by_key.get(key)
        got = got_by_key.get(key)
        problems: list[str] = []
        if want is None or got is None:
            problems.append("cell missing from one of the two runs")
        else:
            if got.status != want.status:
                problems.append(f"status {want.status} -> {got.status}")
            if got.content_type != want.content_type:
                problems.append(f"content_type {want.content_type!r} -> {got.content_type!r}")
            if is_manifest(got.artifact) and 200 <= got.status < 300 and 200 <= want.status < 300:
                if got.normalized_sha256 != want.normalized_sha256:
                    problems.append(
                        f"normalized_sha256 {want.normalized_sha256} -> {got.normalized_sha256}"
                    )
            else:
                if got.content_length != want.content_length:
                    problems.append(f"content_length {want.content_length} -> {got.content_length}")
                if got.sha256 != want.sha256:
                    problems.append(f"sha256 {want.sha256} -> {got.sha256}")

        if not problems:
            continue
        differing += 1
        if len(reported) >= DIFF_BUDGET:
            continue
        location = f" [{got.curl()}]" if got is not None else ""
        reported.append(f"{key}: {'; '.join(problems)}{location}")

    return reported, differing
