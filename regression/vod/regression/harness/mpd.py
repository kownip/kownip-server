"""Strict DASH MPD parser for the manifest shapes vod emits.

The parser is namespace-aware, validates the structure it relies on, and resolves
template URLs against the MPD's own URL (honouring nested ``BaseURL`` elements).
"""

from __future__ import annotations

import math
import re
import xml.etree.ElementTree as ET
from dataclasses import dataclass, field
from urllib.parse import urljoin

_DURATION = re.compile(r"^PT(?:(\d+)H)?(?:(\d+)M)?(?:(\d+(?:\.\d+)?)S)?$")
_IDENTIFIER = re.compile(r"\$(RepresentationID|Number|Bandwidth|Time)(?:%(0?\d+)d)?\$|\$\$")


class ParseError(ValueError):
    """An MPD violates the structure the parser requires."""

    def __init__(self, message: str, line: int | None = None):
        super().__init__(message)
        self.message = message
        self.line = line

    def __str__(self) -> str:
        if self.line is None:
            return self.message
        return f"line {self.line}: {self.message}"


def parse_duration(text: str) -> float:
    """Parse an ISO 8601 ``PT#H#M#S`` duration (fractional seconds allowed)."""
    match = _DURATION.match(text.strip())
    if not match or not any(match.groups()):
        raise ParseError(f"invalid ISO 8601 duration: {text!r}")
    hours, minutes, seconds = match.groups()
    return int(hours or 0) * 3600 + int(minutes or 0) * 60 + float(seconds or 0)


def _local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def _children(element: ET.Element, name: str) -> list[ET.Element]:
    return [child for child in element if _local(child.tag) == name]


def _child(element: ET.Element, name: str) -> ET.Element | None:
    found = _children(element, name)
    return found[0] if found else None


def _text(element: ET.Element | None) -> str | None:
    if element is None or element.text is None:
        return None
    value = element.text.strip()
    return value or None


def _int_attr(
    element: ET.Element, name: str, *, required: bool = False, minimum: int | None = None
) -> int | None:
    raw = element.get(name)
    if raw is None:
        if required:
            raise ParseError(f"{_local(element.tag)} requires {name}")
        return None
    try:
        value = int(raw)
    except ValueError:
        raise ParseError(f"invalid {name}: {raw!r}") from None
    if minimum is not None and value < minimum:
        raise ParseError(f"invalid {name}: {raw!r}")
    return value


@dataclass
class S:
    d: int
    t: int | None = None
    r: int = 0


@dataclass
class SegmentTemplate:
    media: str | None = None
    initialization: str | None = None
    start_number: int = 1
    timescale: int = 1
    duration: int | None = None
    presentation_time_offset: int = 0
    timeline: list[S] = field(default_factory=list)


@dataclass
class ContentProtection:
    scheme_id_uri: str | None
    value: str | None


@dataclass
class Representation:
    id: str
    bandwidth: int
    codecs: str | None = None
    mime_type: str | None = None
    content_type: str | None = None
    width: int | None = None
    height: int | None = None
    frame_rate: str | None = None
    audio_sampling_rate: int | None = None
    base_url: str | None = None
    segment_template: SegmentTemplate | None = None
    content_protection: list[ContentProtection] = field(default_factory=list)
    adaptation_set: "AdaptationSet | None" = field(default=None, repr=False, compare=False)
    period: "Period | None" = field(default=None, repr=False, compare=False)
    mpd: "Mpd | None" = field(default=None, repr=False, compare=False)


@dataclass
class AdaptationSet:
    id: str | None
    content_type: str | None
    mime_type: str | None
    lang: str | None
    label: str | None
    base_url: str | None
    segment_template: SegmentTemplate | None
    content_protection: list[ContentProtection]
    representations: list[Representation] = field(default_factory=list)
    period: "Period | None" = field(default=None, repr=False, compare=False)


@dataclass
class Period:
    id: str | None
    duration: float | None
    start: float | None
    base_url: str | None
    segment_template: SegmentTemplate | None
    adaptation_sets: list[AdaptationSet] = field(default_factory=list)
    mpd: "Mpd | None" = field(default=None, repr=False, compare=False)


@dataclass
class Mpd:
    type: str | None
    media_presentation_duration: float | None
    min_buffer_time: float | None
    url: str
    base_url: str | None
    periods: list[Period] = field(default_factory=list)

    def representations(self):
        """Iterate every Representation in document order."""
        for period in self.periods:
            for adaptation_set in period.adaptation_sets:
                yield from adaptation_set.representations

    def expand_segment_urls(self, rep: Representation) -> tuple[str | None, list[str]]:
        """Return the resolved (initialization URL, media URLs) for *rep*."""
        template = self._effective_template(rep)
        if template is None:
            raise ParseError(f"Representation {rep.id!r} has no SegmentTemplate")
        if not template.media:
            raise ParseError(f"Representation {rep.id!r} SegmentTemplate has no media")

        base = self._base_for(rep)
        timescale = template.timescale
        start = template.start_number

        entries: list[tuple[int, int]] = []
        if template.timeline:
            number = start
            time = template.timeline[0].t or 0
            for index, segment in enumerate(template.timeline):
                if segment.t is not None:
                    time = segment.t
                if segment.r >= 0:
                    count = segment.r + 1
                else:
                    bound = self._repeat_bound(rep, template, index, time)
                    if bound is None:
                        raise ParseError(
                            f"negative repeat in SegmentTimeline for {rep.id!r} has no bound"
                        )
                    count = math.ceil((bound - time) / segment.d)
                    if count <= 0:
                        raise ParseError(
                            f"negative repeat in SegmentTimeline for {rep.id!r} covers no segments"
                        )
                for _ in range(count):
                    entries.append((number, time))
                    number += 1
                    time += segment.d
        elif template.duration is not None:
            bound_seconds = None
            if rep.period is not None and rep.period.duration is not None:
                bound_seconds = rep.period.duration
            if bound_seconds is None:
                bound_seconds = self.media_presentation_duration
            if bound_seconds is None:
                raise ParseError(
                    f"SegmentTemplate for {rep.id!r} has a duration but no bound "
                    "to determine the number of segments"
                )
            count = math.ceil(bound_seconds * timescale / template.duration)
            entries = [(start + i, i * template.duration) for i in range(count)]
        else:
            raise ParseError(
                f"SegmentTemplate for {rep.id!r} needs duration or SegmentTimeline to expand"
            )

        init = None
        if template.initialization:
            init = urljoin(base, self._substitute(template.initialization, rep, start, 0))
        media = [
            urljoin(base, self._substitute(template.media, rep, number, time))
            for number, time in entries
        ]
        return init, media

    def _effective_template(self, rep: Representation) -> SegmentTemplate | None:
        template = rep.segment_template
        if template is None and rep.adaptation_set is not None:
            template = rep.adaptation_set.segment_template
        if template is None and rep.period is not None:
            template = rep.period.segment_template
        return template

    def _base_for(self, rep: Representation) -> str:
        base = self.url
        candidates = [self.base_url]
        if rep.period is not None:
            candidates.append(rep.period.base_url)
        if rep.adaptation_set is not None:
            candidates.append(rep.adaptation_set.base_url)
        candidates.append(rep.base_url)
        for candidate in candidates:
            if candidate:
                base = urljoin(base, candidate)
        return base

    def _repeat_bound(
        self, rep: Representation, template: SegmentTemplate, index: int, time: int
    ) -> int | None:
        if index + 1 < len(template.timeline):
            following = template.timeline[index + 1]
            if following.t is not None:
                return following.t
        seconds = None
        if rep.period is not None and rep.period.duration is not None:
            seconds = rep.period.duration
        if seconds is None:
            seconds = self.media_presentation_duration
        if seconds is None:
            return None
        return round(seconds * template.timescale)

    @staticmethod
    def _substitute(template: str, rep: Representation, number: int, time: int) -> str:
        values = {
            "RepresentationID": rep.id,
            "Number": str(number),
            "Bandwidth": str(rep.bandwidth),
            "Time": str(time),
        }
        out: list[str] = []
        position = 0
        for match in _IDENTIFIER.finditer(template):
            gap = template[position : match.start()]
            if "$" in gap:
                raise ParseError(f"unresolvable template identifier in {template!r}")
            out.append(gap)
            if match.group(0) == "$$":
                out.append("$")
            else:
                value = values[match.group(1)]
                width = match.group(2)
                if width is not None:
                    value = value.zfill(int(width))
                out.append(value)
            position = match.end()
        tail = template[position:]
        if "$" in tail:
            raise ParseError(f"unresolvable template identifier in {template!r}")
        out.append(tail)
        return "".join(out)


def _parse_segment_template(element: ET.Element) -> SegmentTemplate:
    media = element.get("media")
    if not media:
        raise ParseError("SegmentTemplate requires media")
    timescale = _int_attr(element, "timescale", minimum=1) or 1
    duration = _int_attr(element, "duration", minimum=1)
    start_number = _int_attr(element, "startNumber", minimum=0)
    presentation_time_offset = _int_attr(element, "presentationTimeOffset", minimum=0)

    timeline: list[S] = []
    timeline_element = _child(element, "SegmentTimeline")
    if timeline_element is not None:
        for segment in _children(timeline_element, "S"):
            d = _int_attr(segment, "d", required=True, minimum=1)
            t = _int_attr(segment, "t", minimum=0)
            r_raw = segment.get("r")
            if r_raw is None:
                r = 0
            else:
                try:
                    r = int(r_raw)
                except ValueError:
                    raise ParseError(f"invalid S@r: {r_raw!r}") from None
            timeline.append(S(d=d, t=t, r=r))
        if not timeline:
            raise ParseError("SegmentTimeline must contain at least one S")

    return SegmentTemplate(
        media=media,
        initialization=element.get("initialization"),
        start_number=1 if start_number is None else start_number,
        timescale=timescale,
        duration=duration,
        presentation_time_offset=0 if presentation_time_offset is None else presentation_time_offset,
        timeline=timeline,
    )


def _parse_content_protection(element: ET.Element) -> ContentProtection:
    return ContentProtection(scheme_id_uri=element.get("schemeIdUri"), value=element.get("value"))


def _parse_representation(element: ET.Element) -> Representation:
    rep_id = element.get("id")
    if not rep_id:
        raise ParseError("Representation requires id")
    bandwidth = _int_attr(element, "bandwidth", required=True, minimum=1)
    template_element = _child(element, "SegmentTemplate")
    return Representation(
        id=rep_id,
        bandwidth=bandwidth,
        codecs=element.get("codecs"),
        mime_type=element.get("mimeType"),
        content_type=element.get("contentType"),
        width=_int_attr(element, "width"),
        height=_int_attr(element, "height"),
        frame_rate=element.get("frameRate"),
        audio_sampling_rate=_int_attr(element, "audioSamplingRate"),
        base_url=_text(_child(element, "BaseURL")),
        segment_template=_parse_segment_template(template_element) if template_element is not None else None,
        content_protection=[
            _parse_content_protection(cp) for cp in _children(element, "ContentProtection")
        ],
    )


def _parse_adaptation_set(element: ET.Element) -> AdaptationSet:
    template_element = _child(element, "SegmentTemplate")
    adaptation_set = AdaptationSet(
        id=element.get("id"),
        content_type=element.get("contentType"),
        mime_type=element.get("mimeType"),
        lang=element.get("lang"),
        label=element.get("label"),
        base_url=_text(_child(element, "BaseURL")),
        segment_template=_parse_segment_template(template_element) if template_element is not None else None,
        content_protection=[
            _parse_content_protection(cp) for cp in _children(element, "ContentProtection")
        ],
    )
    for rep_element in _children(element, "Representation"):
        representation = _parse_representation(rep_element)
        representation.adaptation_set = adaptation_set
        adaptation_set.representations.append(representation)
    if not adaptation_set.representations:
        raise ParseError("AdaptationSet requires at least one Representation")
    return adaptation_set


def _parse_period(element: ET.Element) -> Period:
    template_element = _child(element, "SegmentTemplate")
    period = Period(
        id=element.get("id"),
        duration=_attr_duration(element, "duration"),
        start=_attr_duration(element, "start"),
        base_url=_text(_child(element, "BaseURL")),
        segment_template=_parse_segment_template(template_element) if template_element is not None else None,
    )
    for adaptation_element in _children(element, "AdaptationSet"):
        adaptation_set = _parse_adaptation_set(adaptation_element)
        adaptation_set.period = period
        period.adaptation_sets.append(adaptation_set)
    if not period.adaptation_sets:
        raise ParseError("Period requires at least one AdaptationSet")
    return period


def _attr_duration(element: ET.Element, name: str) -> float | None:
    raw = element.get(name)
    if raw is None:
        return None
    try:
        return parse_duration(raw)
    except ParseError as exc:
        raise ParseError(f"invalid {name}: {raw!r}") from exc


def parse(text: str, url: str) -> Mpd:
    """Parse an MPD document fetched from *url*."""
    try:
        root = ET.fromstring(text)
    except ET.ParseError as exc:
        raise ParseError(f"not well-formed XML: {exc}") from exc
    if _local(root.tag) != "MPD":
        raise ParseError(f"root element must be MPD, got {_local(root.tag)!r}")

    duration_raw = root.get("mediaPresentationDuration")
    presentation_duration = None
    if duration_raw is not None:
        try:
            presentation_duration = parse_duration(duration_raw)
        except ParseError as exc:
            raise ParseError(f"invalid mediaPresentationDuration: {duration_raw!r}") from exc

    min_buffer_raw = root.get("minBufferTime")
    min_buffer = None
    if min_buffer_raw is not None:
        try:
            min_buffer = parse_duration(min_buffer_raw)
        except ParseError as exc:
            raise ParseError(f"invalid minBufferTime: {min_buffer_raw!r}") from exc

    mpd = Mpd(
        type=root.get("type"),
        media_presentation_duration=presentation_duration,
        min_buffer_time=min_buffer,
        url=url,
        base_url=_text(_child(root, "BaseURL")),
    )
    for period_element in _children(root, "Period"):
        period = _parse_period(period_element)
        period.mpd = mpd
        mpd.periods.append(period)
    if not mpd.periods:
        raise ParseError("MPD requires at least one Period")

    for period in mpd.periods:
        for adaptation_set in period.adaptation_sets:
            for representation in adaptation_set.representations:
                representation.period = period
                representation.mpd = mpd

    for representation in mpd.representations():
        template = mpd._effective_template(representation)
        if template is None:
            continue
        for index, segment in enumerate(template.timeline):
            if segment.r < 0 and mpd._repeat_bound(
                representation, template, index, segment.t or 0
            ) is None:
                raise ParseError(
                    f"negative repeat in SegmentTimeline for {representation.id!r} "
                    "has no bound"
                )
    return mpd
