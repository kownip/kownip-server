"""Strict ISO-BMFF (MP4) box parsing for init segments and fragments.

``boxes`` rejects truncated or impossible boxes instead of silently stopping;
the summaries expose exactly the fields the regression suite asserts on.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass, field
from typing import Iterator

VIDEO_ENTRIES = {"avc1", "avc3", "hvc1", "hev1", "vp09", "av01"}
AUDIO_ENTRIES = {"mp4a", "ac-3", "ec-3", "fLaC", "Opus", "opus"}


class ParseError(ValueError):
    """Malformed box structure or inconsistent fragment data."""


@dataclass(frozen=True)
class Box:
    type: str
    offset: int
    size: int
    header_size: int

    @property
    def payload_offset(self) -> int:
        return self.offset + self.header_size

    @property
    def end(self) -> int:
        return self.offset + self.size


def boxes(data: bytes, start: int = 0, end: int | None = None) -> Iterator[Box]:
    """Iterate boxes in ``data[start:end]``, raising on a truncated or invalid box."""
    if end is None:
        end = len(data)
    offset = start
    while offset < end:
        remaining = end - offset
        if remaining < 8:
            raise ParseError(f"truncated box header at offset {offset}: {remaining} bytes left")
        size, fourcc = struct.unpack_from(">I4s", data, offset)
        header_size = 8
        if size == 0:
            size = remaining
        elif size == 1:
            if remaining < 16:
                raise ParseError(f"truncated 64-bit box header at offset {offset}")
            size = struct.unpack_from(">Q", data, offset + 8)[0]
            header_size = 16
        box_type = fourcc.decode("latin-1")
        if size < header_size:
            raise ParseError(
                f"invalid size {size} for box {box_type!r} at offset {offset}"
            )
        if size > remaining:
            raise ParseError(
                f"truncated {box_type!r} box at offset {offset}: "
                f"declared {size}, only {remaining} bytes remain"
            )
        if box_type == "uuid":
            header_size += 16
            if size < header_size:
                raise ParseError(f"truncated uuid box at offset {offset}")
        yield Box(box_type, offset, size, header_size)
        offset += size


def _first_child(data: bytes, parent: Box, wanted: str) -> Box | None:
    for child in boxes(data, parent.payload_offset, parent.end):
        if child.type == wanted:
            return child
    return None


def _all_children(data: bytes, parent: Box, wanted: str) -> list[Box]:
    return [child for child in boxes(data, parent.payload_offset, parent.end) if child.type == wanted]


def find(data: bytes, path: str) -> Box | None:
    """Return the first box matching a slash-separated path, or None."""
    current = Box("", 0, len(data), 0)
    for component in path.split("/"):
        if not component:
            continue
        found = _first_child(data, current, component)
        if found is None:
            return None
        current = found
    return current


def _u16(data: bytes, offset: int, limit: int) -> int:
    if offset + 2 > limit:
        raise ParseError(f"truncated field at offset {offset}")
    return struct.unpack_from(">H", data, offset)[0]


def _u32(data: bytes, offset: int, limit: int) -> int:
    if offset + 4 > limit:
        raise ParseError(f"truncated field at offset {offset}")
    return struct.unpack_from(">I", data, offset)[0]


def _i32(data: bytes, offset: int, limit: int) -> int:
    if offset + 4 > limit:
        raise ParseError(f"truncated field at offset {offset}")
    return struct.unpack_from(">i", data, offset)[0]


def _u64(data: bytes, offset: int, limit: int) -> int:
    if offset + 8 > limit:
        raise ParseError(f"truncated field at offset {offset}")
    return struct.unpack_from(">Q", data, offset)[0]


@dataclass
class Ftyp:
    major_brand: str
    minor_version: int
    compatible_brands: list[str]


@dataclass
class Track:
    track_id: int
    handler: str
    timescale: int
    sample_entry: str | None = None
    width: int | None = None
    height: int | None = None
    channels: int | None = None
    sample_rate: int | None = None
    codec: str | None = None


@dataclass
class Init:
    ftyp: Ftyp
    tracks: list[Track] = field(default_factory=list)


@dataclass
class Sample:
    duration: int | None = None
    size: int | None = None
    flags: int | None = None
    composition_time_offset: int | None = None


@dataclass
class Traf:
    track_id: int
    base_media_decode_time: int | None
    samples: list[Sample]
    data_offset: int | None


@dataclass
class Fragment:
    moof_offset: int
    mdat_offset: int
    mdat_size: int
    trafs: list[Traf] = field(default_factory=list)


@dataclass
class SidxReference:
    reference_type: int
    referenced_size: int
    subsegment_duration: int
    starts_with_sap: bool
    sap_type: int
    sap_delta_time: int


@dataclass
class Sidx:
    version: int
    reference_id: int
    timescale: int
    earliest_presentation_time: int
    first_offset: int
    references: list[SidxReference] = field(default_factory=list)


def _parse_ftyp(data: bytes, box: Box) -> Ftyp:
    payload = box.payload_offset
    if box.size - box.header_size < 8:
        raise ParseError("ftyp box is too small")
    major = data[payload : payload + 4].decode("latin-1")
    minor = _u32(data, payload + 4, box.end)
    brands = [
        data[offset : offset + 4].decode("latin-1")
        for offset in range(payload + 8, box.end, 4)
        if offset + 4 <= box.end
    ]
    if (box.end - (payload + 8)) % 4:
        raise ParseError("ftyp compatible brand list is not a multiple of 4 bytes")
    return Ftyp(major_brand=major, minor_version=minor, compatible_brands=brands)


def _parse_tkhd_track_id(data: bytes, box: Box) -> int:
    payload = box.payload_offset
    version = data[payload]
    if version == 1:
        return _u32(data, payload + 20, box.end)
    return _u32(data, payload + 12, box.end)


def _parse_mdhd_timescale(data: bytes, box: Box) -> int:
    payload = box.payload_offset
    version = data[payload]
    if version == 1:
        return _u32(data, payload + 20, box.end)
    return _u32(data, payload + 12, box.end)


def _parse_hdlr(data: bytes, box: Box) -> str:
    return data[box.payload_offset + 8 : box.payload_offset + 12].decode("latin-1")


def _parse_stsd(data: bytes, box: Box) -> tuple[str | None, int, int]:
    """Return (sample entry fourcc, entry offset, entry end) for the first entry."""
    entry_count = _u32(data, box.payload_offset + 4, box.end)
    if entry_count <= 0:
        return None, 0, 0
    entries_start = box.payload_offset + 8
    for entry in boxes(data, entries_start, box.end):
        return entry.type, entry.offset, entry.end
    return None, 0, 0


def _avcc_codec(data: bytes, entry_type: str, entry_offset: int, entry_end: int) -> str | None:
    children_start = entry_offset + 8 + 78
    if children_start > entry_end:
        return None
    for child in boxes(data, children_start, entry_end):
        if child.type == "avcC" and child.size - child.header_size >= 4:
            payload = child.payload_offset
            return (
                f"{entry_type}."
                f"{data[payload + 1]:02x}{data[payload + 2]:02x}{data[payload + 3]:02x}"
            )
    return None


def _parse_trak(data: bytes, trak: Box) -> Track:
    tkhd = _first_child(data, trak, "tkhd")
    if tkhd is None:
        raise ParseError("trak is missing tkhd")
    track_id = _parse_tkhd_track_id(data, tkhd)

    mdia = _first_child(data, trak, "mdia")
    if mdia is None:
        raise ParseError("trak is missing mdia")
    hdlr = _first_child(data, mdia, "hdlr")
    if hdlr is None:
        raise ParseError("trak is missing hdlr")
    handler = _parse_hdlr(data, hdlr)
    mdhd = _first_child(data, mdia, "mdhd")
    if mdhd is None:
        raise ParseError("trak is missing mdhd")
    timescale = _parse_mdhd_timescale(data, mdhd)

    track = Track(track_id=track_id, handler=handler, timescale=timescale)
    minf = _first_child(data, mdia, "minf")
    stbl = _first_child(data, minf, "stbl") if minf is not None else None
    stsd = _first_child(data, stbl, "stsd") if stbl is not None else None
    if stsd is not None:
        entry_type, entry_offset, entry_end = _parse_stsd(data, stsd)
        track.sample_entry = entry_type
        if entry_type in VIDEO_ENTRIES:
            track.width = _u16(data, entry_offset + 32, entry_end)
            track.height = _u16(data, entry_offset + 34, entry_end)
            track.codec = _avcc_codec(data, entry_type, entry_offset, entry_end)
        elif entry_type in AUDIO_ENTRIES:
            track.channels = _u16(data, entry_offset + 24, entry_end)
            track.sample_rate = _u32(data, entry_offset + 32, entry_end) >> 16
    return track


def parse_init(data: bytes) -> Init:
    """Summarise an initialization segment (ftyp + moov/trak)."""
    top = list(boxes(data))
    ftyp_box = next((box for box in top if box.type == "ftyp"), None)
    if ftyp_box is None:
        raise ParseError("init segment is missing ftyp")
    moov = next((box for box in top if box.type == "moov"), None)
    if moov is None:
        raise ParseError("init segment is missing moov")
    tracks = [_parse_trak(data, trak) for trak in _all_children(data, moov, "trak")]
    if not tracks:
        raise ParseError("moov has no trak")
    return Init(ftyp=_parse_ftyp(data, ftyp_box), tracks=tracks)


def _parse_tfhd(data: bytes, box: Box) -> tuple[int, int | None, int | None, int | None, int | None]:
    payload = box.payload_offset
    flags = _u32(data, payload, box.end) & 0xFFFFFF
    offset = payload + 4
    track_id = _u32(data, offset, box.end)
    offset += 4
    base_data_offset = None
    if flags & 0x000001:
        base_data_offset = _u64(data, offset, box.end)
        offset += 8
    if flags & 0x000002:
        offset += 4  # sample_description_index
    default_duration = None
    if flags & 0x000008:
        default_duration = _u32(data, offset, box.end)
        offset += 4
    default_size = None
    if flags & 0x000010:
        default_size = _u32(data, offset, box.end)
        offset += 4
    default_flags = None
    if flags & 0x000020:
        default_flags = _u32(data, offset, box.end)
    return track_id, base_data_offset, default_duration, default_size, default_flags


def _parse_tfdt(data: bytes, box: Box) -> int:
    payload = box.payload_offset
    version = data[payload]
    if version == 1:
        return _u64(data, payload + 4, box.end)
    return _u32(data, payload + 4, box.end)


def _parse_trun(
    data: bytes, box: Box, default_duration: int | None, default_size: int | None,
    default_flags: int | None, base: int, current_offset: int | None, fallback_offset: int,
) -> tuple[list[Sample], int, int]:
    payload = box.payload_offset
    flags = _u32(data, payload, box.end) & 0xFFFFFF
    sample_count = _u32(data, payload + 4, box.end)
    offset = payload + 8
    data_offset = None
    if flags & 0x000001:
        data_offset = _i32(data, offset, box.end)
        offset += 4
    first_sample_flags = None
    if flags & 0x000004:
        first_sample_flags = _u32(data, offset, box.end)
        offset += 4

    entry_size = 4 * sum(
        1 for bit in (0x000100, 0x000200, 0x000400, 0x000800) if flags & bit
    )
    if offset + sample_count * entry_size > box.end:
        raise ParseError(f"trun declares {sample_count} samples but the box is too small")

    if data_offset is not None:
        start_offset = base + data_offset
    elif current_offset is not None:
        start_offset = current_offset
    else:
        start_offset = fallback_offset

    samples: list[Sample] = []
    cursor = start_offset
    for index in range(sample_count):
        duration = default_duration
        if flags & 0x000100:
            duration = _u32(data, offset, box.end)
            offset += 4
        size = default_size
        if flags & 0x000200:
            size = _u32(data, offset, box.end)
            offset += 4
        sample_flags = default_flags
        if flags & 0x000400:
            sample_flags = _u32(data, offset, box.end)
            offset += 4
        elif index == 0 and first_sample_flags is not None:
            sample_flags = first_sample_flags
        cto = None
        if flags & 0x000800:
            cto = _i32(data, offset, box.end)
            offset += 4
        samples.append(Sample(duration, size, sample_flags, cto))
        if size is not None:
            cursor += size
    return samples, start_offset, cursor


def parse_fragment(data: bytes) -> Fragment:
    """Parse a media fragment (moof + mdat) and validate its data offsets."""
    top = list(boxes(data))
    moof = next((box for box in top if box.type == "moof"), None)
    if moof is None:
        raise ParseError("fragment is missing moof")
    mdat = next((box for box in top if box.type == "mdat"), None)
    if mdat is None:
        raise ParseError("fragment is missing mdat")

    mdat_payload = mdat.payload_offset
    mdat_end = mdat.end
    trafs: list[Traf] = []
    for traf_box in _all_children(data, moof, "traf"):
        tfhd = _first_child(data, traf_box, "tfhd")
        if tfhd is None:
            raise ParseError("traf is missing tfhd")
        track_id, base_data_offset, default_duration, default_size, default_flags = _parse_tfhd(
            data, tfhd
        )
        tfdt = _first_child(data, traf_box, "tfdt")
        decode_time = _parse_tfdt(data, tfdt) if tfdt is not None else None

        base = moof.offset if base_data_offset is None else base_data_offset
        current_offset: int | None = None
        samples: list[Sample] = []
        first_offset: int | None = None
        truns = _all_children(data, traf_box, "trun")
        if not truns:
            raise ParseError(f"traf for track {track_id} has no trun")
        for trun in truns:
            parsed, start_offset, current_offset = _parse_trun(
                data,
                trun,
                default_duration,
                default_size,
                default_flags,
                base,
                current_offset,
                mdat_payload,
            )
            if first_offset is None:
                first_offset = start_offset
            samples.extend(parsed)

        if first_offset is not None and not (mdat_payload <= first_offset < mdat_end):
            raise ParseError(
                f"track {track_id} data offset {first_offset} points outside mdat "
                f"(payload {mdat_payload}..{mdat_end})"
            )
        trafs.append(
            Traf(
                track_id=track_id,
                base_media_decode_time=decode_time,
                samples=samples,
                data_offset=first_offset,
            )
        )
    if not trafs:
        raise ParseError("moof has no traf")
    return Fragment(moof_offset=moof.offset, mdat_offset=mdat.offset, mdat_size=mdat.size, trafs=trafs)


def parse_sidx(data: bytes) -> Sidx | None:
    """Parse the first top-level ``sidx`` box, or return None when absent."""
    sidx_box = next((box for box in boxes(data) if box.type == "sidx"), None)
    if sidx_box is None:
        return None
    payload = sidx_box.payload_offset
    end = sidx_box.end
    version = data[payload]
    offset = payload + 4
    reference_id = _u32(data, offset, end)
    timescale = _u32(data, offset + 4, end)
    offset += 8
    if version == 1:
        earliest = _u64(data, offset, end)
        offset += 8
    else:
        earliest = _u32(data, offset, end)
        offset += 4
    first_offset = _u32(data, offset, end)
    offset += 4
    offset += 2  # reserved
    reference_count = _u16(data, offset, end)
    offset += 2

    references: list[SidxReference] = []
    for _ in range(reference_count):
        word = _u32(data, offset, end)
        duration = _u32(data, offset + 4, end)
        sap = _u32(data, offset + 8, end)
        offset += 12
        references.append(
            SidxReference(
                reference_type=(word >> 31) & 1,
                referenced_size=word & 0x7FFFFFFF,
                subsegment_duration=duration,
                starts_with_sap=bool((sap >> 31) & 1),
                sap_type=(sap >> 28) & 0x7,
                sap_delta_time=sap & 0x0FFFFFFF,
            )
        )
    return Sidx(
        version=version,
        reference_id=reference_id,
        timescale=timescale,
        earliest_presentation_time=earliest,
        first_offset=first_offset,
        references=references,
    )
