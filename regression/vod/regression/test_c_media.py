"""Group C: media validity, with ffprobe/ffmpeg as the independent oracle (C1-C7).

Served bytes are reassembled exactly as a player would (initialization segment
plus media segments, or the MPEG-TS segments) under pytest's tmp directory, then
probed. Durations, packet counts and frame intervals are always derived from the
source fixture, never hard-coded.
"""

from __future__ import annotations

import itertools
from dataclasses import dataclass
from pathlib import Path

import pytest

from regression.harness import ffprobe, media
from regression.harness.crawl import Crawl, Rendition, crawl, crawl_dash, crawl_hls, stream_kinds
from regression.test_b_manifests import MATRIX, cell_param

pytestmark = pytest.mark.regression

PROTOS = ("hls", "hlsfmp4", "dash")
VIDEO_CONTAINERS = ("mp4", "webm")
VTT_FIXTURES = ("subs_en.vtt",)

# Measured 2026-10-21 over every servable cell of the corpus (AAC, AC-3, FLAC,
# Opus; MPEG-TS, fMP4 and WebM): served audio packet count equals the source
# packet count exactly, so the encoder-priming allowance is 0 packets.
AUDIO_PACKET_ALLOWANCE = 0

# Timestamp comparisons tolerate two ticks of the served timebase (1/90000 for
# MP4/TS, 1/1000 for WebM) with a 1.5 ms floor for MKV's millisecond grid.
TICK_SLACK_FLOOR = 0.0015



@dataclass(frozen=True)
class ServedStream:
    """A reassembled rendition and its ffprobe analysis."""

    path: Path
    info: media.MediaInfo


def _av_cells(protos=PROTOS, exclude=VTT_FIXTURES):
    return [
        (fixture, proto)
        for fixture, row in MATRIX.items()
        if fixture not in exclude
        for proto in protos
        if row[proto] == 200
    ]


def _params(cells):
    return [cell_param(fixture, proto) for fixture, proto in cells]


def _known_gap(fixture: str, proto: str, reason: str):
    return pytest.param(
        fixture,
        proto,
        id=f"{fixture}-{proto}",
        marks=[pytest.mark.known_gap, pytest.mark.xfail(strict=True, reason=reason)],
    )


def _packet_params():
    return [cell_param(fixture, proto) for fixture, proto in _av_cells()]


def _timing_params():
    return [cell_param(fixture, proto) for fixture, proto in _av_cells()]


@pytest.fixture(scope="session")
def crawls(client):
    cache: dict[str, Crawl] = {}

    def get(url: str) -> Crawl:
        if url not in cache:
            cache[url] = crawl(client, url)
        return cache[url]

    return get


@pytest.fixture(scope="session")
def served(tmp_path_factory, crawls):
    """Reassemble each crawled rendition once and reuse its ffprobe analysis."""
    root = tmp_path_factory.mktemp("served")
    counter = itertools.count()
    cache: dict[tuple, ServedStream] = {}

    def get(rendition: Rendition) -> ServedStream:
        key = (
            rendition.kind,
            rendition.name,
            tuple(resource.url for resource in rendition.resources),
        )
        if key not in cache:
            path = root / f"stream-{next(counter):03d}.bin"
            media.segment_file(
                path,
                rendition.init.body if rendition.init is not None else None,
                [segment.body for segment in rendition.segments],
                with_init=rendition.container in VIDEO_CONTAINERS,
            )
            cache[key] = ServedStream(path=path, info=media.analyse(path))
        return cache[key]

    return get


# vod starts a presentation at its first video frame: source audio that
# presents before that frame is not served. 1 ms is the tolerance it applies.
LEADING_AUDIO_TOLERANCE = 0.001


def _audio_cutoff(source: media.MediaInfo, fixture: str) -> float | None:
    """Presentation time before which source audio is not served; None without video.

    Only MP4 family sources: for Matroska vod raises every pts by the B-frame
    delay itself, so no audio is dropped (measured on the corpus .mkv files);
    ffprobe's own start for those files is not vod's.
    """
    if fixture.endswith((".mkv", ".webm")):
        return None
    videos = source.by_type("video")
    if not videos or not videos[0].packets.pts:
        return None
    return min(videos[0].pts_seconds()) - LEADING_AUDIO_TOLERANCE


def _leading_audio(source: media.MediaInfo, audio: media.Stream, fixture: str) -> int:
    """How many packets of `audio` present before the first video frame."""
    cutoff = _audio_cutoff(source, fixture)
    if cutoff is None:
        return 0
    return sum(1 for pts in audio.pts_seconds() if pts < cutoff)


def _source_audio(source: media.MediaInfo, ordinal: int) -> media.Stream:
    audio = source.by_type("audio")
    assert ordinal < len(audio), f"source has no audio track {ordinal + 1}"
    return audio[ordinal]


def _check_segments(fixture: str, proto: str, cr: Crawl, source: media.MediaInfo, tmp_path: Path) -> None:
    failures = cr.failures()
    assert not failures, f"{fixture} {proto}: crawl failed:\n" + "\n".join(failures)

    video_codecs = {stream.codec_name for stream in source.by_type("video")}
    audio_codecs = {stream.codec_name for stream in source.by_type("audio")}
    checked = 0
    for rendition in cr.renditions:
        if rendition.iframes or rendition.container == "vtt":
            continue
        where = f"{fixture} {proto} {rendition.name}"
        if rendition.container == "mp4":
            assert rendition.init is not None, f"{where}: no initialization segment"
            problems = media.check_fragmented_mp4(
                rendition.init.body, [segment.body for segment in rendition.segments]
            )
            assert not problems, f"{where}: {problems}"
        elif rendition.container == "webm":
            assert rendition.init is not None, f"{where}: no initialization segment"
            problems = media.check_webm(
                rendition.init.body, [segment.body for segment in rendition.segments]
            )
            assert not problems, f"{where}: {problems}"
        elif rendition.container == "mpegts":
            for segment in rendition.segments:
                media.check_ts_framing(segment.body, label=segment.url)

        has_video, audio_ordinals = stream_kinds(rendition)
        for index, segment in enumerate(rendition.segments):
            target = tmp_path / f"segment-{checked}-{index}.bin"
            media.segment_file(
                target,
                rendition.init.body if rendition.init is not None else None,
                [segment.body],
                with_init=rendition.container in VIDEO_CONTAINERS,
            )
            try:
                payload = ffprobe.probe(target)
            except ffprobe.ProbeError as exc:
                raise AssertionError(f"{where} segment {index + 1} does not probe: {exc}") from exc
            streams = payload.get("streams", [])
            videos = [stream for stream in streams if stream.get("codec_type") == "video"]
            audios = [stream for stream in streams if stream.get("codec_type") == "audio"]
            for stream in videos:
                assert stream.get("codec_name") in video_codecs, (
                    f"{where} segment {index + 1}: video codec {stream.get('codec_name')!r} "
                    f"not in source {sorted(video_codecs)}: {segment.curl}"
                )
            for stream in audios:
                assert stream.get("codec_name") in audio_codecs, (
                    f"{where} segment {index + 1}: audio codec {stream.get('codec_name')!r} "
                    f"not in source {sorted(audio_codecs)}: {segment.curl}"
                )
            if has_video:
                assert videos, f"{where} segment {index + 1}: expected video, found none: {segment.curl}"
            elif audio_ordinals:
                assert audios, f"{where} segment {index + 1}: expected audio, found none: {segment.curl}"
            checked += 1
    assert checked, f"{fixture} {proto}: no media segment was checked"


def _check_duration(fixture: str, proto: str, cr: Crawl, source: media.MediaInfo) -> None:
    assert source.duration is not None, f"ffprobe reports no duration for {fixture}"
    if proto != "dash":
        assert cr.renditions, f"{fixture} {proto}: no media playlist"
        for rendition in cr.renditions:
            playlist = rendition.model
            total = playlist.total_duration()
            tolerance = max(segment.duration for segment in playlist.segments)
            assert abs(total - source.duration) <= tolerance, (
                f"{fixture} {proto} {rendition.name}: playlist total {total:.3f}s is beyond "
                f"one segment ({tolerance:.3f}s) from the source {source.duration:.3f}s"
            )
        return

    doc = cr.manifest
    longest = max(
        step.d / template.timescale
        for rep in doc.representations()
        for template in [doc._effective_template(rep)]
        if template is not None
        for step in template.timeline
    )
    assert abs(doc.media_presentation_duration - source.duration) <= longest, (
        f"{fixture}: MPD duration {doc.media_presentation_duration:.3f}s is beyond one "
        f"segment ({longest:.3f}s) from the source {source.duration:.3f}s"
    )


def _check_decode(fixture: str, proto: str, cr: Crawl, served, grammar) -> None:
    warnings = ("non monotonically increasing dts",) if fixture == "hevc_aac.mp4" else ()
    if proto != "dash":
        url = grammar.manifest(proto, fixture)
        media.ffmpeg_decode(url, copy=True, allowed_warnings=warnings)
        media.ffmpeg_decode(url, copy=False, seconds=5, allowed_warnings=warnings)
        return
    assert cr.renditions, f"{fixture}: MPD listed no representation"
    for rendition in cr.renditions:
        if rendition.container not in VIDEO_CONTAINERS:
            continue
        stream = served(rendition)
        media.ffmpeg_decode(stream.path, copy=True, allowed_warnings=warnings)
        media.ffmpeg_decode(stream.path, copy=False, seconds=5, allowed_warnings=warnings)


def _check_packets(fixture: str, proto: str, cr: Crawl, source: media.MediaInfo, served) -> None:
    source_video = source.first("video")
    source_audio = source.by_type("audio")
    covered_video = False
    covered_audio: set[int] = set()

    for rendition in cr.renditions:
        if rendition.iframes or rendition.container == "vtt":
            continue
        where = f"{fixture} {proto} {rendition.name}"
        has_video, audio_ordinals = stream_kinds(rendition)
        info = served(rendition).info
        videos = info.by_type("video")
        audios = info.by_type("audio")

        assert bool(videos) is has_video, (
            f"{where}: served video={bool(videos)}, manifest selects video={has_video}"
        )
        if has_video:
            assert len(videos) == 1, f"{where}: {len(videos)} video streams"
            assert videos[0].codec_name == source_video.codec_name, (
                f"{where}: video codec {videos[0].codec_name!r} != source "
                f"{source_video.codec_name!r}"
            )
            assert videos[0].packets.count == source_video.packets.count, (
                f"{where}: {videos[0].packets.count} video packets, source has "
                f"{source_video.packets.count}"
            )
            assert videos[0].packets.keyframes == source_video.packets.keyframes, (
                f"{where}: {videos[0].packets.keyframes} keyframes, source has "
                f"{source_video.packets.keyframes}"
            )
            covered_video = True

        assert len(audios) == len(audio_ordinals), (
            f"{where}: served {len(audios)} audio streams, manifest selects "
            f"{sorted(ordinal + 1 for ordinal in audio_ordinals)}"
        )
        for ordinal, stream in zip(sorted(audio_ordinals), audios):
            expected = _source_audio(source, ordinal)
            assert stream.codec_name == expected.codec_name, (
                f"{where}: audio codec {stream.codec_name!r} != source {expected.codec_name!r}"
            )
            leading = _leading_audio(source, expected, fixture)
            wanted = expected.packets.count - leading
            difference = abs(stream.packets.count - wanted)
            assert difference <= AUDIO_PACKET_ALLOWANCE, (
                f"{where}: {stream.packets.count} audio packets, source has "
                f"{expected.packets.count} of which {leading} present before the first "
                f"video frame (allowance {AUDIO_PACKET_ALLOWANCE})"
            )
            covered_audio.add(ordinal)

    assert covered_video, f"{fixture} {proto}: no rendition carried video"
    assert covered_audio == set(range(len(source_audio))), (
        f"{fixture} {proto}: served audio tracks {sorted(ordinal + 1 for ordinal in covered_audio)}, "
        f"source has {len(source_audio)}"
    )


def _assert_contiguous(
    stream: media.Stream, source: media.Stream, where: str, cutoff: float | None = None
) -> None:
    slack = max(TICK_SLACK_FLOOR, 2 * stream.time_base)
    dts = stream.dts_seconds()
    assert len(dts) == stream.packets.count, (
        f"{where}: {len(dts)} decode timestamps for {stream.packets.count} packets"
    )
    dts_deltas = [later - earlier for earlier, later in zip(dts, dts[1:])]
    assert dts_deltas, f"{where}: fewer than two packets"
    overlaps = [index for index, delta in enumerate(dts_deltas) if delta <= 0]
    assert not overlaps, (
        f"{where}: decode timestamps overlap at packet indices {overlaps[:5]} "
        f"(DTS must strictly increase)"
    )
    dts_limit = source.max_dts_step() + slack
    assert max(dts_deltas) <= dts_limit, (
        f"{where}: decode-timestamp gap {max(dts_deltas):.4f}s exceeds the source's "
        f"largest frame interval {source.max_dts_step():.4f}s (+{slack:.4f}s)"
    )

    pts = sorted(stream.pts_seconds())
    assert len(pts) == stream.packets.count, (
        f"{where}: {len(pts)} presentation timestamps for {stream.packets.count} packets"
    )
    pts_deltas = [later - earlier for earlier, later in zip(pts, pts[1:])]
    pts_limit = source.max_pts_step() + slack
    assert max(pts_deltas) <= pts_limit, (
        f"{where}: presentation-timestamp gap {max(pts_deltas):.4f}s exceeds the source's "
        f"largest frame interval {source.max_pts_step():.4f}s (+{slack:.4f}s)"
    )
    # Source audio before the first video frame is not served (see _audio_cutoff).
    source_pts = [p for p in source.pts_seconds() if cutoff is None or p >= cutoff]
    source_span = max(source_pts) - min(source_pts)
    served_span = pts[-1] - pts[0]
    assert abs(served_span - source_span) <= source.max_pts_step() + slack, (
        f"{where}: served presentation span {served_span:.4f}s vs source "
        f"{source_span:.4f}s, beyond one frame"
    )


def _check_timestamps(fixture: str, proto: str, cr: Crawl, source: media.MediaInfo, served) -> None:
    source_video = source.first("video")
    source_audio = source.by_type("audio")
    checked = 0
    for rendition in cr.renditions:
        if rendition.iframes or rendition.container == "vtt":
            continue
        has_video, audio_ordinals = stream_kinds(rendition)
        info = served(rendition).info
        pairs: list[tuple[media.Stream, media.Stream]] = []
        if has_video:
            pairs.extend((stream, source_video) for stream in info.by_type("video"))
        for ordinal, stream in zip(sorted(audio_ordinals), info.by_type("audio")):
            pairs.append((stream, _source_audio(source, ordinal)))
        for stream, expected in pairs:
            _assert_contiguous(
                stream,
                expected,
                f"{fixture} {proto} {rendition.name} {stream.codec_type}",
                _audio_cutoff(source, fixture) if stream.codec_type == "audio" else None,
            )
            checked += 1
    assert checked, f"{fixture} {proto}: no stream was checked"


# ---------------------------------------------------------------------------
# C1 - every initialization segment and media segment parses
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture,proto", _params(_av_cells()))
def test_c1_segments_parse(crawls, grammar, corpus, tmp_path, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    source = media.analyse(corpus[fixture])
    _check_segments(fixture, proto, cr, source, tmp_path)


# ---------------------------------------------------------------------------
# C2 - whole-stream decode
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture,proto", _params(_av_cells()))
def test_c2_whole_stream_decode(crawls, grammar, served, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    _check_decode(fixture, proto, cr, served, grammar)


# ---------------------------------------------------------------------------
# C3 - duration
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture,proto", _params(_av_cells()))
def test_c3_duration(crawls, grammar, corpus, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    _check_duration(fixture, proto, cr, media.analyse(corpus[fixture]))


# ---------------------------------------------------------------------------
# C4 - packet fidelity and the segment timeline
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture,proto", _packet_params())
def test_c4_packet_counts(crawls, grammar, corpus, served, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    _check_packets(fixture, proto, cr, media.analyse(corpus[fixture]), served)


@pytest.mark.p0
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture,proto", _timing_params())
def test_c4_segment_timeline(crawls, grammar, corpus, served, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    _check_timestamps(fixture, proto, cr, media.analyse(corpus[fixture]), served)


# ---------------------------------------------------------------------------
# C5 - codec x protocol table (the black-box twin of CanServe)
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.parametrize(
    "fixture,proto",
    [
        pytest.param(fixture, proto, id=f"{fixture}-{proto}")
        for fixture, row in MATRIX.items()
        for proto in PROTOS
    ],
)
def test_c5_status_matrix(client, grammar, fixture: str, proto: str) -> None:
    expected = MATRIX[fixture][proto]
    resp = client.get(grammar.manifest(proto, fixture))
    assert resp.status == expected, (
        f"{fixture} {proto}: expected {expected}, got {resp.status}: {resp.curl()}"
    )


CONTAINERS = {
    ("avc_aac.mp4", "hls"): "mpegts",
    ("avc_aac.mp4", "hlsfmp4"): "mp4",
    ("avc_aac.mp4", "dash"): "mp4",
    ("hevc_aac.mp4", "hls"): "mp4",
    ("hevc_aac.mp4", "hlsfmp4"): "mp4",
    ("hevc_aac.mp4", "dash"): "mp4",
    ("vp9_opus.mkv", "hls"): "mp4",
    ("vp9_opus.mp4", "hls"): "mp4",
    ("vp9_opus.mkv", "dash"): "webm",
    ("vp9_opus.mp4", "dash"): "webm",
}


@pytest.mark.p1
@pytest.mark.parametrize(
    "fixture,proto",
    [pytest.param(fixture, proto, id=f"{fixture}-{proto}") for fixture, proto in CONTAINERS],
)
def test_c5_container(crawls, grammar, fixture: str, proto: str) -> None:
    expected = CONTAINERS[(fixture, proto)]
    cr = crawls(grammar.manifest(proto, fixture))
    assert not cr.failures(), f"{fixture} {proto}: crawl failed:\n" + "\n".join(cr.failures())
    media_renditions = [
        rendition
        for rendition in cr.renditions
        if not rendition.iframes and rendition.container != "vtt"
    ]
    assert media_renditions, f"{fixture} {proto}: no media rendition"
    for rendition in media_renditions:
        where = f"{fixture} {proto} {rendition.name}"
        assert rendition.container == expected, (
            f"{where}: container is {rendition.container!r}, expected {expected!r}"
        )
        if expected == "webm":
            urls = [resource.url for resource in rendition.resources]
            assert all(url.rstrip("/").split("?")[0].endswith(".webm") for url in urls), (
                f"{where}: WebM rendition uses non-.webm URLs: {urls}"
            )
            content_types = set(rendition.content_types)
            assert content_types <= {"video/webm", "audio/webm"}, (
                f"{where}: content types {sorted(content_types)} are not WebM"
            )
        elif expected == "mpegts":
            assert set(rendition.content_types) == {"video/MP2T"}, (
                f"{where}: content types {sorted(rendition.content_types)} are not video/MP2T"
            )
        else:
            assert set(rendition.content_types) <= {"video/mp4", "audio/mp4"}, (
                f"{where}: content types {sorted(rendition.content_types)} are not MP4"
            )


# ---------------------------------------------------------------------------
# C6 - MKV inputs
# ---------------------------------------------------------------------------


MKV_VALID = [
    ("avc_aac.mkv", "hls"),
    ("avc_aac.mkv", "hlsfmp4"),
    ("avc_aac.mkv", "dash"),
    ("avc_aac_nocues.mkv", "hls"),
    ("avc_aac_nocues.mkv", "hlsfmp4"),
    ("avc_aac_nocues.mkv", "dash"),
    ("avc_flac.mkv", "hlsfmp4"),
    ("vp9_opus.mkv", "dash"),
]


@pytest.mark.p1
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize(
    "fixture,proto",
    [
        *[pytest.param(fixture, proto, id=f"{fixture}-{proto}") for fixture, proto in MKV_VALID],
        pytest.param("avc_flac.mkv", "hls", id="avc_flac.mkv-hls"),  # G1 fixed (A1): fMP4 on AUTO
        pytest.param("avc_flac.mkv", "dash", id="avc_flac.mkv-dash"),  # G2 fixed (A1)
    ],
)
def test_c6_mkv_serve_and_decode(crawls, grammar, corpus, served, tmp_path, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    source = media.analyse(corpus[fixture])
    _check_segments(fixture, proto, cr, source, tmp_path)
    _check_duration(fixture, proto, cr, source)
    _check_decode(fixture, proto, cr, served, grammar)
    _check_packets(fixture, proto, cr, source, served)
    _check_timestamps(fixture, proto, cr, source, served)


@pytest.mark.p1
def test_c6_flac_hls_audio_rendition(client, grammar) -> None:
    cr = crawl_hls(client, grammar.url("hls", "avc_flac.mkv", "index-a1.m3u8"))
    playlist = cr.manifest
    assert playlist.segments, "the FLAC audio media playlist lists no segments"
    failures = cr.failures()
    assert not failures, "FLAC audio segment did not serve:\n" + "\n".join(failures)


@pytest.mark.p1
def test_c6_flac_dash_audio_track(client, grammar) -> None:
    cr = crawl_dash(client, grammar.manifest("dash", "avc_flac.mkv"))
    codecs = {(rep.codecs or "").lower() for rep in cr.manifest.representations()}
    assert any("flac" in codec for codec in codecs), (
        f"the MPD dropped the FLAC audio track; it lists codecs {sorted(codecs)}"
    )


# ---------------------------------------------------------------------------
# C7 - container variety
# ---------------------------------------------------------------------------


VARIETY = ("bunny_qt.mov", "tiny_3s.mp4", "avc_aac_negcts.mp4", "avc_aac_vfr.mp4", "avc_aac_allkey.mp4")


@pytest.mark.p1
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize(
    "fixture,proto",
    [
        pytest.param(fixture, proto, id=f"{fixture}-{proto}")
        for fixture in VARIETY
        for proto in PROTOS
    ],
)
def test_c7_container_variety(crawls, grammar, corpus, served, tmp_path, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    source = media.analyse(corpus[fixture])
    _check_segments(fixture, proto, cr, source, tmp_path)
    _check_duration(fixture, proto, cr, source)
    _check_decode(fixture, proto, cr, served, grammar)
    _check_packets(fixture, proto, cr, source, served)
    _check_timestamps(fixture, proto, cr, source, served)
