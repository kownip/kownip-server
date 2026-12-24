"""URL grammar adapter for the two vod route shapes.

legacy: /local/<proto>/content/<file>/<artifact>
v2:     /<proto>/<file>/<artifact>

Tests build every URL through this adapter, so a grammar change is a flag
change, not a test edit.
"""

from __future__ import annotations

from urllib.parse import quote

KIND_LEGACY = "legacy"
KIND_V2 = "v2"
KINDS = (KIND_LEGACY, KIND_V2)

PROTOS = ("hls", "hlsfmp4", "dash")

MANIFEST_ARTIFACT = {
    "hls": "master.m3u8",
    "hlsfmp4": "master.m3u8",
    "dash": "manifest.mpd",
}


class GrammarError(ValueError):
    """Raised for an unknown grammar/protocol or an unsafe file name."""


class Grammar:
    """Builds vod artifact URLs for one route grammar.

    Guarantees: ``url`` returns an absolute URL with the file name
    percent-encoded as a single path segment; ``manifest`` returns the master
    playlist for HLS protocols and the MPD for DASH.
    """

    def __init__(self, kind: str, base_url: str):
        if kind not in KINDS:
            raise GrammarError(f"unknown grammar {kind!r}; expected one of {KINDS}")
        if not base_url:
            raise GrammarError("base_url must not be empty")
        self.kind = kind
        self.base_url = base_url.rstrip("/")

    def _check_proto(self, proto: str) -> None:
        if proto not in PROTOS:
            raise GrammarError(f"unknown protocol {proto!r}; expected one of {PROTOS}")

    @staticmethod
    def _encode_file(file: str) -> str:
        if not file:
            raise GrammarError("file must not be empty")
        if "/" in file:
            raise GrammarError(f"file must be one path segment, got {file!r}")
        return quote(file, safe="")

    def url(self, proto: str, file: str, artifact: str) -> str:
        """Return the absolute URL of ``artifact`` for ``file`` under ``proto``."""
        self._check_proto(proto)
        if not artifact or "/" in artifact:
            raise GrammarError(f"artifact must be one path segment, got {artifact!r}")
        name = self._encode_file(file)
        if self.kind == KIND_LEGACY:
            return f"{self.base_url}/local/{proto}/content/{name}/{artifact}"
        return f"{self.base_url}/{proto}/{name}/{artifact}"

    def manifest(self, proto: str, file: str) -> str:
        """Return the URL of the protocol's top-level manifest for ``file``."""
        self._check_proto(proto)
        return self.url(proto, file, MANIFEST_ARTIFACT[proto])
