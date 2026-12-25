"""Strict HLS playlist parser (RFC 8216 subset used by vod).

Structures are parsed exactly and structural violations raise :class:`ParseError`.
Policy checks that are not syntax (for example a segment longer than
``#EXT-X-TARGETDURATION``) are reported by :meth:`MediaPlaylist.validate`.
"""

from __future__ import annotations

import math
from dataclasses import dataclass, field
from urllib.parse import urljoin

MASTER_TAGS = {
    "#EXT-X-STREAM-INF",
    "#EXT-X-I-FRAME-STREAM-INF",
    "#EXT-X-MEDIA",
}
MEDIA_TAGS = {
    "#EXT-X-TARGETDURATION",
    "#EXT-X-MEDIA-SEQUENCE",
    "#EXTINF",
    "#EXT-X-MAP",
    "#EXT-X-BYTERANGE",
    "#EXT-X-PLAYLIST-TYPE",
    "#EXT-X-ENDLIST",
    "#EXT-X-I-FRAMES-ONLY",
    "#EXT-X-KEY",
    "#EXT-X-DISCONTINUITY",
    "#EXT-X-ALLOW-CACHE",
}


class ParseError(ValueError):
    """A playlist violates the HLS grammar."""

    def __init__(self, message: str, line: int | None = None):
        super().__init__(message)
        self.message = message
        self.line = line

    def __str__(self) -> str:
        if self.line is None:
            return self.message
        return f"line {self.line}: {self.message}"


@dataclass
class ByteRange:
    length: int
    offset: int | None


@dataclass
class Key:
    method: str
    uri: str | None = None
    iv: str | None = None
    keyformat: str | None = None


@dataclass
class Map:
    uri: str
    byterange: ByteRange | None = None


@dataclass
class Segment:
    uri: str
    duration: float
    title: str
    byterange: ByteRange | None
    discontinuity: bool
    key: Key | None
    map: Map | None
    sequence: int
    line: int


@dataclass
class Variant:
    uri: str
    bandwidth: int
    codecs: list[str]
    resolution: tuple[int, int] | None
    frame_rate: float | None
    audio: str | None
    subtitles: str | None
    program_id: int | None
    average_bandwidth: int | None
    line: int


@dataclass
class IFrameVariant:
    uri: str
    bandwidth: int
    codecs: list[str]
    resolution: tuple[int, int] | None
    program_id: int | None
    line: int


@dataclass
class Rendition:
    type: str
    group_id: str
    name: str
    language: str | None
    default: bool
    autoselect: bool
    uri: str | None
    channels: str | None
    line: int


@dataclass
class MasterPlaylist:
    url: str
    version: int | None
    variants: list[Variant] = field(default_factory=list)
    iframe_variants: list[IFrameVariant] = field(default_factory=list)
    renditions: list[Rendition] = field(default_factory=list)

    def resolved_uris(self) -> list[str]:
        """Every URI in the playlist, resolved against the playlist URL."""
        out = [urljoin(self.url, v.uri) for v in self.variants]
        out.extend(urljoin(self.url, v.uri) for v in self.iframe_variants)
        out.extend(urljoin(self.url, r.uri) for r in self.renditions if r.uri is not None)
        return out


@dataclass
class MediaPlaylist:
    url: str
    target_duration: int
    media_sequence: int
    version: int | None
    playlist_type: str | None
    endlist: bool
    i_frames_only: bool
    segments: list[Segment] = field(default_factory=list)
    map: Map | None = None
    keys: list[Key] = field(default_factory=list)

    def resolved_uris(self) -> list[str]:
        """Map, key and segment URIs resolved against the playlist URL."""
        out: list[str] = []
        if self.map is not None:
            out.append(urljoin(self.url, self.map.uri))
        out.extend(urljoin(self.url, k.uri) for k in self.keys if k.uri is not None)
        out.extend(urljoin(self.url, s.uri) for s in self.segments)
        return out

    def total_duration(self) -> float:
        return sum(s.duration for s in self.segments)

    def validate(self) -> list[str]:
        """Return policy violations; never raises."""
        violations = []
        for segment in self.segments:
            if int(segment.duration + 0.5) > self.target_duration:
                violations.append(
                    f"line {segment.line}: #EXTINF {segment.duration:g} rounds above "
                    f"#EXT-X-TARGETDURATION {self.target_duration}"
                )
        return violations


def parse_attributes(text: str, line: int | None = None) -> dict[str, str]:
    """Parse an HLS attribute list, honouring quoted strings that contain commas."""
    attrs: dict[str, str] = {}
    i = 0
    n = len(text)
    while i < n:
        while i < n and text[i] in " \t":
            i += 1
        if i >= n:
            break
        start = i
        while i < n and text[i] not in "=,":
            i += 1
        if i >= n or text[i] != "=":
            raise ParseError(f"malformed attribute near {text[start:]!r}", line)
        key = text[start:i].strip()
        if not key:
            raise ParseError("malformed attribute: empty name", line)
        i += 1
        if i < n and text[i] == '"':
            i += 1
            value_start = i
            while i < n and text[i] != '"':
                i += 1
            if i >= n:
                raise ParseError(f"unterminated quoted string for attribute {key}", line)
            value = text[value_start:i]
            i += 1
            if i < n and text[i] != ",":
                raise ParseError(f"malformed attribute {key}: expected comma", line)
        else:
            value_start = i
            while i < n and text[i] != ",":
                i += 1
            value = text[value_start:i].strip()
        if key in attrs:
            raise ParseError(f"duplicate attribute {key}", line)
        attrs[key] = value
        if i < n:
            i += 1
            if i >= n or not text[i:].strip(" \t"):
                raise ParseError("malformed attribute list: trailing comma", line)
    return attrs


def _tag(line: str) -> tuple[str, str | None]:
    tag, sep, value = line.partition(":")
    return tag, value if sep else None


def _int(attrs: dict[str, str], key: str, line: int, what: str, minimum: int = 1) -> int:
    raw = attrs.get(key)
    if raw is None:
        raise ParseError(f"{what} requires {key}", line)
    try:
        value = int(raw)
    except ValueError:
        raise ParseError(f"invalid {key}: {raw!r}", line) from None
    if value < minimum:
        raise ParseError(f"invalid {key}: {raw!r}", line)
    return value


def _optional_int(attrs: dict[str, str], key: str, line: int) -> int | None:
    raw = attrs.get(key)
    if raw is None:
        return None
    try:
        return int(raw)
    except ValueError:
        raise ParseError(f"invalid {key}: {raw!r}", line) from None


def _codecs(attrs: dict[str, str]) -> list[str]:
    raw = attrs.get("CODECS")
    if raw is None:
        return []
    return [part.strip() for part in raw.split(",") if part.strip()]


def _resolution(attrs: dict[str, str], line: int) -> tuple[int, int] | None:
    raw = attrs.get("RESOLUTION")
    if raw is None:
        return None
    width, sep, height = raw.lower().partition("x")
    if not sep:
        raise ParseError(f"invalid RESOLUTION: {raw!r}", line)
    try:
        w, h = int(width), int(height)
    except ValueError:
        raise ParseError(f"invalid RESOLUTION: {raw!r}", line) from None
    if w <= 0 or h <= 0:
        raise ParseError(f"invalid RESOLUTION: {raw!r}", line)
    return w, h


def _frame_rate(attrs: dict[str, str], line: int) -> float | None:
    raw = attrs.get("FRAME-RATE")
    if raw is None:
        return None
    try:
        value = float(raw)
    except ValueError:
        raise ParseError(f"invalid FRAME-RATE: {raw!r}", line) from None
    if not math.isfinite(value) or value <= 0:
        raise ParseError(f"invalid FRAME-RATE: {raw!r}", line)
    return value


def _yes_no(attrs: dict[str, str], key: str, line: int) -> bool:
    raw = attrs.get(key)
    if raw is None:
        return False
    if raw not in ("YES", "NO"):
        raise ParseError(f"{key} must be YES or NO, got {raw!r}", line)
    return raw == "YES"


def _parse_byterange(raw: str, line: int) -> ByteRange:
    length_s, sep, offset_s = raw.partition("@")
    try:
        length = int(length_s)
        offset = int(offset_s) if sep else None
    except ValueError:
        raise ParseError(f"invalid BYTERANGE: {raw!r}", line) from None
    if length <= 0 or (offset is not None and offset < 0):
        raise ParseError(f"invalid BYTERANGE: {raw!r}", line)
    return ByteRange(length, offset)


def _parse_extinf(value: str | None, line: int) -> tuple[float, str]:
    if value is None or "," not in value:
        raise ParseError("#EXTINF requires a comma after the duration", line)
    duration_s, title = value.split(",", 1)
    try:
        duration = float(duration_s)
    except ValueError:
        raise ParseError(f"invalid EXTINF duration: {duration_s!r}", line) from None
    if not math.isfinite(duration):
        raise ParseError(f"invalid EXTINF duration: {duration_s!r}", line)
    if duration < 0:
        raise ParseError(f"negative EXTINF duration: {duration_s!r}", line)
    return duration, title


def _next_uri_index(lines: list[str], start: int, line: int) -> int:
    i = start
    while i < len(lines):
        candidate = lines[i].strip()
        if not candidate or (candidate.startswith("#") and not candidate.startswith("#EXT")):
            i += 1
            continue
        if candidate.startswith("#"):
            raise ParseError("#EXT-X-STREAM-INF without a following URI", line)
        return i
    raise ParseError("#EXT-X-STREAM-INF without a following URI", line)


def _parse_master(lines: list[str], url: str, version: int | None) -> MasterPlaylist:
    playlist = MasterPlaylist(url=url, version=version)
    i = 1
    while i < len(lines):
        raw = lines[i]
        line = raw.strip()
        lineno = i + 1
        if not line or (line.startswith("#") and not line.startswith("#EXT")):
            i += 1
            continue
        if line.startswith("#EXTM3U"):
            i += 1
            continue
        if line.startswith("#"):
            tag, value = _tag(line)
            if tag == "#EXT-X-STREAM-INF":
                attrs = parse_attributes(value or "", lineno)
                bandwidth = _int(attrs, "BANDWIDTH", lineno, "#EXT-X-STREAM-INF")
                uri_index = _next_uri_index(lines, i + 1, lineno)
                playlist.variants.append(
                    Variant(
                        uri=lines[uri_index].strip(),
                        bandwidth=bandwidth,
                        codecs=_codecs(attrs),
                        resolution=_resolution(attrs, lineno),
                        frame_rate=_frame_rate(attrs, lineno),
                        audio=attrs.get("AUDIO"),
                        subtitles=attrs.get("SUBTITLES"),
                        program_id=_optional_int(attrs, "PROGRAM-ID", lineno),
                        average_bandwidth=_optional_int(attrs, "AVERAGE-BANDWIDTH", lineno),
                        line=lineno,
                    )
                )
                i = uri_index + 1
                continue
            if tag == "#EXT-X-I-FRAME-STREAM-INF":
                attrs = parse_attributes(value or "", lineno)
                bandwidth = _int(attrs, "BANDWIDTH", lineno, "#EXT-X-I-FRAME-STREAM-INF")
                uri = attrs.get("URI")
                if not uri:
                    raise ParseError("#EXT-X-I-FRAME-STREAM-INF requires URI", lineno)
                playlist.iframe_variants.append(
                    IFrameVariant(
                        uri=uri,
                        bandwidth=bandwidth,
                        codecs=_codecs(attrs),
                        resolution=_resolution(attrs, lineno),
                        program_id=_optional_int(attrs, "PROGRAM-ID", lineno),
                        line=lineno,
                    )
                )
            elif tag == "#EXT-X-MEDIA":
                attrs = parse_attributes(value or "", lineno)
                for required in ("TYPE", "GROUP-ID", "NAME"):
                    if not attrs.get(required):
                        raise ParseError(f"#EXT-X-MEDIA requires {required}", lineno)
                if attrs["TYPE"] not in ("AUDIO", "VIDEO", "SUBTITLES", "CLOSED-CAPTIONS"):
                    raise ParseError(f"invalid #EXT-X-MEDIA TYPE: {attrs['TYPE']!r}", lineno)
                playlist.renditions.append(
                    Rendition(
                        type=attrs["TYPE"],
                        group_id=attrs["GROUP-ID"],
                        name=attrs["NAME"],
                        language=attrs.get("LANGUAGE"),
                        default=_yes_no(attrs, "DEFAULT", lineno),
                        autoselect=_yes_no(attrs, "AUTOSELECT", lineno),
                        uri=attrs.get("URI"),
                        channels=attrs.get("CHANNELS"),
                        line=lineno,
                    )
                )
            elif tag == "#EXT-X-VERSION":
                try:
                    playlist.version = int((value or "").strip())
                except ValueError:
                    raise ParseError(
                        f"#EXT-X-VERSION must be an integer: {value!r}", lineno
                    ) from None
            i += 1
            continue
        raise ParseError(f"unexpected URI line {line!r} in master playlist", lineno)
    return playlist


def _parse_media(lines: list[str], url: str, first_media_line: int) -> MediaPlaylist:
    version: int | None = None
    target_duration: int | None = None
    media_sequence = 0
    playlist_type: str | None = None
    endlist = False
    i_frames_only = False
    segments: list[Segment] = []
    current_map: Map | None = None
    current_key: Key | None = None
    keys: list[Key] = []
    pending_extinf: tuple[float, str, int] | None = None
    pending_byterange: ByteRange | None = None
    pending_discontinuity = False
    last_range_end: int | None = None

    i = 1
    while i < len(lines):
        raw = lines[i]
        line = raw.strip()
        lineno = i + 1
        i += 1
        if not line or (line.startswith("#") and not line.startswith("#EXT")):
            continue
        if not line.startswith("#"):
            if pending_extinf is None:
                raise ParseError("URI line without a preceding #EXTINF", lineno)
            duration, title, extinf_line = pending_extinf
            byterange = pending_byterange
            if byterange is not None and byterange.offset is None:
                if last_range_end is None:
                    raise ParseError(
                        "#EXT-X-BYTERANGE without an offset needs a previous sub-range",
                        extinf_line,
                    )
                byterange = ByteRange(byterange.length, last_range_end)
            if byterange is not None:
                last_range_end = byterange.offset + byterange.length
            segments.append(
                Segment(
                    uri=line,
                    duration=duration,
                    title=title,
                    byterange=byterange,
                    discontinuity=pending_discontinuity,
                    key=current_key,
                    map=current_map,
                    sequence=media_sequence + len(segments),
                    line=extinf_line,
                )
            )
            pending_extinf = None
            pending_byterange = None
            pending_discontinuity = False
            continue

        tag, value = _tag(line)
        if tag == "#EXT-X-TARGETDURATION":
            if target_duration is not None:
                raise ParseError("duplicate #EXT-X-TARGETDURATION", lineno)
            try:
                target_duration = int((value or "").strip())
            except ValueError:
                raise ParseError(
                    f"#EXT-X-TARGETDURATION must be a positive integer: {value!r}", lineno
                ) from None
            if target_duration <= 0:
                raise ParseError(
                    f"#EXT-X-TARGETDURATION must be a positive integer: {value!r}", lineno
                )
        elif tag == "#EXT-X-VERSION":
            try:
                version = int((value or "").strip())
            except ValueError:
                raise ParseError(f"#EXT-X-VERSION must be an integer: {value!r}", lineno) from None
        elif tag == "#EXT-X-MEDIA-SEQUENCE":
            try:
                media_sequence = int((value or "").strip())
            except ValueError:
                raise ParseError(
                    f"#EXT-X-MEDIA-SEQUENCE must be an integer: {value!r}", lineno
                ) from None
            if media_sequence < 0:
                raise ParseError(
                    f"#EXT-X-MEDIA-SEQUENCE must be an integer: {value!r}", lineno
                )
        elif tag == "#EXTINF":
            if pending_extinf is not None:
                raise ParseError(
                    f"previous #EXTINF on line {pending_extinf[2]} has no URI", lineno
                )
            duration, title = _parse_extinf(value, lineno)
            pending_extinf = (duration, title, lineno)
        elif tag == "#EXT-X-BYTERANGE":
            if pending_extinf is None:
                raise ParseError("#EXT-X-BYTERANGE without a preceding #EXTINF", lineno)
            pending_byterange = _parse_byterange((value or "").strip(), lineno)
        elif tag == "#EXT-X-MAP":
            attrs = parse_attributes(value or "", lineno)
            uri = attrs.get("URI")
            if not uri:
                raise ParseError("#EXT-X-MAP requires URI", lineno)
            byterange = None
            if "BYTERANGE" in attrs:
                byterange = _parse_byterange(attrs["BYTERANGE"], lineno)
            current_map = Map(uri=uri, byterange=byterange)
        elif tag == "#EXT-X-KEY":
            attrs = parse_attributes(value or "", lineno)
            method = attrs.get("METHOD")
            if not method:
                raise ParseError("#EXT-X-KEY requires METHOD", lineno)
            current_key = Key(
                method=method,
                uri=attrs.get("URI"),
                iv=attrs.get("IV"),
                keyformat=attrs.get("KEYFORMAT"),
            )
            keys.append(current_key)
        elif tag == "#EXT-X-PLAYLIST-TYPE":
            playlist_type = (value or "").strip()
        elif tag == "#EXT-X-ENDLIST":
            endlist = True
        elif tag == "#EXT-X-I-FRAMES-ONLY":
            i_frames_only = True
        elif tag == "#EXT-X-DISCONTINUITY":
            pending_discontinuity = True
        # Other #EXT tags are ignored, as RFC 8216 requires.

    if pending_extinf is not None:
        raise ParseError(
            f"#EXTINF on line {pending_extinf[2]} without a following URI",
            pending_extinf[2],
        )
    if pending_byterange is not None:
        raise ParseError("#EXT-X-BYTERANGE without a following URI", first_media_line)
    if target_duration is None:
        raise ParseError("media playlist requires #EXT-X-TARGETDURATION", first_media_line)

    playlist = MediaPlaylist(
        url=url,
        target_duration=target_duration,
        media_sequence=media_sequence,
        version=version,
        playlist_type=playlist_type,
        endlist=endlist,
        i_frames_only=i_frames_only,
        segments=segments,
        map=current_map,
        keys=keys,
    )
    return playlist


def parse(text: str, url: str) -> MasterPlaylist | MediaPlaylist:
    """Parse *text* fetched from *url* into a master or media playlist."""
    lines = text.splitlines()
    if lines and lines[0].startswith("\ufeff"):
        lines[0] = lines[0][1:]
    if not lines or lines[0].strip() != "#EXTM3U":
        raise ParseError("playlist does not start with #EXTM3U", 1)

    master_line: int | None = None
    media_line: int | None = None
    for index, raw in enumerate(lines[1:], start=2):
        line = raw.strip()
        if not line.startswith("#EXT"):
            continue
        tag = line.split(":", 1)[0]
        if tag in MASTER_TAGS and master_line is None:
            master_line = index
        elif tag in MEDIA_TAGS and media_line is None:
            media_line = index

    if master_line is not None and media_line is not None:
        raise ParseError(
            "playlist cannot be both master and media "
            f"(master tag line {master_line}, media tag line {media_line})",
            max(master_line, media_line),
        )
    if master_line is None and media_line is None:
        raise ParseError("not an HLS playlist: no master or media tags", 2)

    if master_line is not None:
        return _parse_master(lines, url, None)
    return _parse_media(lines, url, media_line)
