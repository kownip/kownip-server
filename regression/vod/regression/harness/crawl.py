"""Crawl every URL a player would fetch, resolving against each manifest's URL.

A crawl starts at a master playlist, a media playlist or an MPD, follows every
variant, rendition, iframe playlist and Representation, and fetches every
initialization segment and media segment. All resolution goes through
``urljoin`` against the manifest's own URL, so absolute and relative manifests
behave the same. Nothing here is lenient about HTTP: a resource that is not
2xx, is empty, or disagrees with its ``Content-Length`` is recorded as a
failure and reported with a reproducible curl line.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field
from urllib.parse import urljoin, urlsplit

from regression.harness import m3u8, mpd
from regression.harness.client import Client


class CrawlError(RuntimeError):
    """A crawl could not start: the root manifest was missing or unparseable."""

    def __init__(self, message: str, failures: list[str] | None = None):
        super().__init__(message)
        self.failures = list(failures or [])


@dataclass(frozen=True)
class Fetched:
    """One HTTP resource fetched while crawling."""

    role: str
    url: str
    status: int
    content_type: str | None
    content_length: int | None
    body: bytes
    byte_range: tuple[int, int] | None
    curl: str

    @property
    def ok(self) -> bool:
        return 200 <= self.status < 300

    @property
    def text(self) -> str:
        return self.body.decode("utf-8", "replace")

    def failure(self) -> str | None:
        """Return a description of the violated contract, or None."""
        if self.byte_range is not None:
            start, end = self.byte_range
            expected = end - start
            if self.status != 206:
                return (
                    f"{self.role} {self.url}: Range bytes={start}-{end - 1} returned "
                    f"{self.status}, expected 206: {self.curl}"
                )
            if not self.body:
                return f"{self.role} {self.url}: empty range body: {self.curl}"
            if self.content_length != expected:
                return (
                    f"{self.role} {self.url}: Content-Length {self.content_length} "
                    f"!= range length {expected}: {self.curl}"
                )
            return None
        if self.status != 200:
            return f"{self.role} {self.url}: status {self.status}, expected 200: {self.curl}"
        if not self.body:
            return f"{self.role} {self.url}: empty body: {self.curl}"
        if self.content_length != len(self.body):
            return (
                f"{self.role} {self.url}: Content-Length {self.content_length} "
                f"!= {len(self.body)} bytes received: {self.curl}"
            )
        return None


@dataclass
class Rendition:
    """One playable stream: a media playlist or a DASH Representation."""

    kind: str
    name: str
    container: str
    playlist: Fetched | None
    init: Fetched | None
    segments: list[Fetched]
    model: object | None = None
    iframes: bool = False

    @property
    def resources(self) -> list[Fetched]:
        out = [self.init] if self.init is not None else []
        return [*out, *self.segments]

    @property
    def content_types(self) -> tuple[str, ...]:
        seen: list[str] = []
        for resource in self.resources:
            value = resource.content_type
            if value is not None and value not in seen:
                seen.append(value)
        return tuple(seen)

    def failures(self) -> list[str]:
        out: list[str] = []
        for resource in [*([self.playlist] if self.playlist else []), *self.resources]:
            problem = resource.failure()
            if problem is not None:
                out.append(problem)
        return out


@dataclass
class Crawl:
    """Everything reachable from one manifest URL."""

    kind: str
    root: Fetched
    manifest: object
    playlists: list[Fetched] = field(default_factory=list)
    renditions: list[Rendition] = field(default_factory=list)

    @property
    def resources(self) -> list[Fetched]:
        return [resource for rendition in self.renditions for resource in rendition.resources]

    @property
    def fetches(self) -> list[Fetched]:
        return [self.root, *self.playlists, *self.resources]

    def failures(self) -> list[str]:
        """Every HTTP contract violation in this crawl, one line each."""
        out: list[str] = []
        seen: set[tuple[str, tuple[int, int] | None]] = set()
        for fetched in self.fetches:
            key = (fetched.url, fetched.byte_range)
            if key in seen:
                continue
            seen.add(key)
            problem = fetched.failure()
            if problem is not None:
                out.append(problem)
        return out

    def rendition(self, name: str) -> Rendition:
        for rendition in self.renditions:
            if rendition.name == name:
                return rendition
        raise KeyError(f"no rendition named {name!r}; have {[r.name for r in self.renditions]}")


class _Fetcher:
    """Fetches each (URL, range) once so a shared playlist is not re-requested."""

    def __init__(self, client: Client):
        self._client = client
        self._cache: dict[tuple[str, tuple[int, int] | None], Fetched] = {}

    def get(
        self, url: str, role: str, byte_range: tuple[int, int] | None = None
    ) -> Fetched:
        key = (url, byte_range)
        cached = self._cache.get(key)
        if cached is not None:
            return cached
        headers = None
        if byte_range is not None:
            start, end = byte_range
            headers = {"Range": f"bytes={start}-{end - 1}"}
        resp = self._client.get(url, headers=headers)
        fetched = Fetched(
            role=role,
            url=resp.url,
            status=resp.status,
            content_type=resp.header("content-type"),
            content_length=_int_header(resp.header("content-length")),
            body=resp.body,
            byte_range=byte_range,
            curl=resp.curl(),
        )
        self._cache[key] = fetched
        return fetched


def _int_header(value: str | None) -> int | None:
    if value is None:
        return None
    try:
        return int(value)
    except ValueError:
        return None


def _parse_hls(fetched: Fetched) -> m3u8.MasterPlaylist | m3u8.MediaPlaylist:
    try:
        return m3u8.parse(fetched.text, fetched.url)
    except m3u8.ParseError as exc:
        raise CrawlError(f"{fetched.url}: {exc}\n{fetched.curl}") from exc


def _require(fetched: Fetched) -> Fetched:
    problem = fetched.failure()
    if problem is not None:
        raise CrawlError(problem)
    return fetched


def _range_suffix(uri: str) -> str:
    name = urlsplit(uri).path.rsplit("/", 1)[-1]
    return name.rsplit(".", 1)[-1].lower() if "." in name else ""


_VIDEO_TOKEN = re.compile(r"(?:^|-)v\d+(?=-|$)")
_AUDIO_TOKEN = re.compile(r"(?:^|-)a(\d+)(?=-|$)")


def _audio_ordinal(name: str) -> int:
    match = re.search(r"(?:^|-)a2(?=-|$)", name)
    return 1 if match else 0


def stream_kinds(rendition: Rendition) -> tuple[bool, tuple[int, ...]]:
    """Return the tracks a rendition must carry: (has_video, audio ordinals).

    DASH uses the Representation's mime type; HLS uses the track tokens in the
    media playlist name (``index-v1-a1.m3u8``), which is what the master selects.
    """
    if rendition.kind == "dash":
        rep = rendition.model
        mime = (rep.mime_type or "").lower() if rep is not None else ""
        if mime.startswith("video/"):
            return True, ()
        if mime.startswith("audio/"):
            return False, (_audio_ordinal(rep.id),)
        return False, ()
    name = rendition.name
    if name.endswith(".m3u8"):
        name = name[: -len(".m3u8")]
    ordinals = {int(match.group(1)) - 1 for match in _AUDIO_TOKEN.finditer(name)}
    return bool(_VIDEO_TOKEN.search(name)), tuple(sorted(ordinals))


def _hls_container(model: m3u8.MediaPlaylist, iframes: bool) -> str:
    suffixes = {_range_suffix(segment.uri) for segment in model.segments}
    if model.map is not None:
        if "webm" in suffixes or _range_suffix(model.map.uri) == "webm":
            return "webm"
        return "mp4"
    if suffixes and suffixes <= {"vtt"}:
        return "vtt"
    if "webm" in suffixes:
        return "webm"
    if suffixes & {"m4s", "mp4", "m4a"}:
        return "mp4"
    if "ts" in suffixes or iframes:
        return "mpegts"
    return "unknown"


def _dash_container(rep: mpd.Representation, urls: list[str]) -> str:
    mime = (rep.mime_type or "").lower()
    if "webm" in mime:
        return "webm"
    if mime == "text/vtt":
        return "vtt"
    if "mp4" in mime:
        return "mp4"
    suffixes = {_range_suffix(url) for url in urls}
    if "webm" in suffixes:
        return "webm"
    if "vtt" in suffixes:
        return "vtt"
    if suffixes & {"mp4", "m4s"}:
        return "mp4"
    return "unknown"


def _hls_rendition(
    fetcher: _Fetcher,
    playlist: Fetched,
    model: m3u8.MediaPlaylist,
    name: str,
    *,
    iframes: bool = False,
) -> Rendition:
    init: Fetched | None = None
    if model.map is not None:
        start = 0 if model.map.byterange is None else model.map.byterange.offset or 0
        length = None if model.map.byterange is None else model.map.byterange.length
        byte_range = None if length is None else (start, start + length)
        init = fetcher.get(urljoin(model.url, model.map.uri), "init", byte_range)

    segments: list[Fetched] = []
    for segment in model.segments:
        url = urljoin(model.url, segment.uri)
        byte_range = None
        if segment.byterange is not None:
            offset = segment.byterange.offset or 0
            byte_range = (offset, offset + segment.byterange.length)
        segments.append(fetcher.get(url, "segment", byte_range))

    return Rendition(
        kind="hls",
        name=name,
        container=_hls_container(model, iframes),
        playlist=playlist,
        init=init,
        segments=segments,
        model=model,
        iframes=iframes,
    )


def _playlist_name(url: str) -> str:
    return urlsplit(url).path.rsplit("/", 1)[-1]


def crawl_hls(client: Client, url: str) -> Crawl:
    """Crawl an HLS master or media playlist at *url*."""
    fetcher = _Fetcher(client)
    root = _require(fetcher.get(url, "master"))
    manifest = _parse_hls(root)

    if isinstance(manifest, m3u8.MasterPlaylist):
        playlists: list[Fetched] = []
        renditions: list[Rendition] = []

        def add_playlist(target: str, name: str, iframes: bool) -> None:
            playlist = fetcher.get(target, "playlist")
            playlists.append(playlist)
            if not playlist.ok:
                return
            model = _parse_hls(playlist)
            if not isinstance(model, m3u8.MediaPlaylist):
                raise CrawlError(f"{target}: expected a media playlist, got a master\n{playlist.curl}")
            renditions.append(_hls_rendition(fetcher, playlist, model, name, iframes=iframes))

        for variant in manifest.variants:
            target = urljoin(manifest.url, variant.uri)
            add_playlist(target, _playlist_name(target), False)
        for rendition in manifest.renditions:
            if rendition.uri is None:
                continue
            target = urljoin(manifest.url, rendition.uri)
            add_playlist(target, _playlist_name(target), False)
        for iframe in manifest.iframe_variants:
            target = urljoin(manifest.url, iframe.uri)
            add_playlist(target, _playlist_name(target), True)

        return Crawl(
            kind="hls",
            root=root,
            manifest=manifest,
            playlists=playlists,
            renditions=renditions,
        )

    rendition = _hls_rendition(fetcher, root, manifest, _playlist_name(url))
    return Crawl(kind="hls", root=root, manifest=manifest, renditions=[rendition])


def crawl_dash(client: Client, url: str) -> Crawl:
    """Crawl every Representation in the MPD at *url*."""
    fetcher = _Fetcher(client)
    root = _require(fetcher.get(url, "manifest"))
    try:
        manifest = mpd.parse(root.text, root.url)
    except mpd.ParseError as exc:
        raise CrawlError(f"{url}: {exc}\n{root.curl}") from exc

    renditions: list[Rendition] = []
    for rep in manifest.representations():
        template = manifest._effective_template(rep)
        if template is None:
            base = manifest._base_for(rep)
            if rep.base_url is None:
                raise CrawlError(
                    f"{url}: Representation {rep.id!r} has neither SegmentTemplate nor BaseURL"
                )
            target = urljoin(base, rep.base_url)
            fetched = fetcher.get(target, "subtitle")
            renditions.append(
                Rendition(
                    kind="dash",
                    name=rep.id,
                    container=_dash_container(rep, [target]),
                    playlist=None,
                    init=None,
                    segments=[fetched],
                    model=rep,
                )
            )
            continue

        init_url, media_urls = manifest.expand_segment_urls(rep)
        init = fetcher.get(init_url, "init") if init_url is not None else None
        segments = [fetcher.get(media_url, "segment") for media_url in media_urls]
        renditions.append(
            Rendition(
                kind="dash",
                name=rep.id,
                container=_dash_container(rep, [*([init_url] if init_url else []), *media_urls]),
                playlist=None,
                init=init,
                segments=segments,
                model=rep,
            )
        )

    return Crawl(kind="dash", root=root, manifest=manifest, renditions=renditions)


def crawl(client: Client, url: str) -> Crawl:
    """Crawl the manifest at *url*, choosing the parser from the path suffix."""
    path = urlsplit(url).path.lower()
    if path.endswith(".m3u8"):
        return crawl_hls(client, url)
    if path.endswith(".mpd"):
        return crawl_dash(client, url)
    raise CrawlError(f"not an HLS or DASH manifest URL: {url}")
