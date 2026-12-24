"""Group B: manifest structure over a real socket (B1-B8).

Every playlist and MPD is parsed with the strict parsers, every referenced URL is
fetched through the grammar adapter, and every expectation about durations or
frame counts is computed from the source file with ffprobe.
"""

from __future__ import annotations

import re
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from urllib.parse import urljoin, urlsplit

import pytest

from regression.harness import media, m3u8, mpd
from regression.harness.crawl import Crawl, crawl, crawl_dash, crawl_hls, stream_kinds

pytestmark = pytest.mark.regression

PROTOS = ("hls", "hlsfmp4", "dash")

# Measured 2026-10-21 on vod main c291d1a with tests/corpus/files: the manifest
# status each fixture x protocol answers. 200 = served, 400/404 = refused.
# C5 is the test that pins this table; B uses it to know what is crawlable.
MATRIX: dict[str, dict[str, int]] = {
    "avc_aac.mkv": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_2audio.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_allkey.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_faststart.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_meta.mkv": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_movtext.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_negcts.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_nocues.mkv": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_pgs.mkv": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_subs.mkv": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_aac_vfr.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_ac3.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "avc_flac.mkv": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "bunny_qt.mov": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "hevc_aac.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "subs_en.vtt": {"hls": 400, "hlsfmp4": 400, "dash": 200},
    "tiny_3s.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "vp9_opus.mkv": {"hls": 200, "hlsfmp4": 200, "dash": 200},
    "vp9_opus.mp4": {"hls": 200, "hlsfmp4": 200, "dash": 200},
}

# Fixtures whose /hls/ master advertises an I-frame playlist (measured from the
# masters; the others have no I-FRAME-STREAM-INF line).
IFRAME_FIXTURES = (
    "avc_aac.mp4",
    "avc_aac_2audio.mp4",
    "avc_ac3.mp4",
    "avc_aac_faststart.mp4",
    "avc_aac_negcts.mp4",
    "avc_aac_vfr.mp4",
    "bunny_qt.mov",
    "tiny_3s.mp4",
)

# RFC 6381: a four-character sample-entry code followed by .-separated fields.
CODEC_RE = re.compile(r"^[A-Za-z0-9!-~]{4}(\.[0-9A-Za-z]+)*$")


# Text bandwidth gap (not in the vod backlog; found with the embedded-subtitle fixtures): the DASH MPD of a file
# with subtitle tracks carries one text AdaptationSet per track whose
# Representation says bandwidth="0".  The strict MPD parser rejects it
# (bandwidth must be >= 1), so the crawl and everything built on it fails.
# The A/V renditions themselves are fine; HLS and hlsfmp4 for these files pass.
# Server owner's position: this is deliberate reference parity (internal/dash/mpd.go
# ports nginx-vod-module's dash_packager.c output and the goldens pin it), not a B6
# bug.  Keep the marks unless the server changes.
TEXT_BANDWIDTH_GAP_REASON = (
    'text-bandwidth: the DASH MPD lists text Representations with bandwidth="0" '
    "(reference parity with nginx-vod-module; mpd.parse rejects bandwidth < 1), "
    "so the crawl fails"
)
TEXT_BANDWIDTH_GAP: frozenset[tuple[str, str]] = frozenset(
    {
        ("avc_aac_subs.mkv", "dash"),
        ("avc_aac_movtext.mp4", "dash"),
    }
)


def cell_param(fixture: str, proto: str):
    """A (fixture, proto) parameter set, xfail(strict) for the known text-bandwidth cells."""
    marks = []
    if (fixture, proto) in TEXT_BANDWIDTH_GAP:
        marks = [
            pytest.mark.known_gap,
            pytest.mark.xfail(strict=True, reason=TEXT_BANDWIDTH_GAP_REASON),
        ]
    return pytest.param(fixture, proto, id=f"{fixture}-{proto}", marks=marks)


def _params(protos=PROTOS, statuses=(200,), exclude=()):
    return [
        cell_param(fixture, proto)
        for fixture, row in MATRIX.items()
        for proto in protos
        if row[proto] in statuses and fixture not in exclude
    ]


def _kind(rep: mpd.Representation) -> str:
    mime = (rep.mime_type or "").lower()
    if mime.startswith("video/"):
        return "video"
    if mime.startswith("audio/"):
        return "audio"
    return (rep.content_type or "").lower()


def _audio_ordinal(name: str) -> int:
    return 1 if re.search(r"(?:^|-)a2(?:-|$)", name) else 0


def _segment_length(doc: mpd.Mpd) -> float:
    """Longest declared segment duration in the MPD, in seconds."""
    longest = 0.0
    for rep in doc.representations():
        template = doc._effective_template(rep)
        if template is None:
            continue
        if template.timeline:
            longest = max(longest, max(step.d for step in template.timeline) / template.timescale)
        elif template.duration is not None:
            longest = max(longest, template.duration / template.timescale)
    assert longest > 0, "MPD declares no segment duration"
    return longest


@pytest.fixture(scope="session")
def crawls(client):
    """Crawl each manifest once per session; bodies are reused across tests."""
    cache: dict[str, Crawl] = {}

    def get(url: str) -> Crawl:
        if url not in cache:
            cache[url] = crawl(client, url)
        return cache[url]

    return get


def test_matrix_covers_the_corpus(corpus: dict) -> None:
    assert set(MATRIX) == set(corpus), (
        f"matrix/corpus mismatch: only in matrix {sorted(set(MATRIX) - set(corpus))}, "
        f"only in corpus {sorted(set(corpus) - set(MATRIX))}"
    )


# ---------------------------------------------------------------------------
# B1 - HLS master
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.parametrize("fixture,proto", _params(("hls", "hlsfmp4")))
def test_b1_hls_master(crawls, grammar, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    assert cr.root.body.startswith(b"#EXTM3U"), f"master does not start with #EXTM3U: {cr.root.curl}"
    master = cr.manifest
    assert isinstance(master, m3u8.MasterPlaylist), f"not a master playlist: {cr.root.curl}"
    assert master.variants, f"master lists no variants: {cr.root.curl}"

    for variant in master.variants:
        assert variant.bandwidth > 0, f"{fixture} {proto}: BANDWIDTH missing: {cr.root.curl}"
        assert variant.codecs, (
            f"{fixture} {proto}: line {variant.line} has no CODECS attribute: {cr.root.curl}"
        )
        for codec in variant.codecs:
            assert CODEC_RE.match(codec), (
                f"{fixture} {proto}: {codec!r} is not RFC 6381 shaped: {cr.root.curl}"
            )
        assert variant.resolution is not None, (
            f"{fixture} {proto}: video variant on line {variant.line} has no RESOLUTION: "
            f"{cr.root.curl}"
        )
        width, height = variant.resolution
        assert width > 0 and height > 0

    failures = cr.failures()
    assert not failures, f"{fixture} {proto}: master URI did not resolve:\n" + "\n".join(failures)


# ---------------------------------------------------------------------------
# B2 - HLS media playlists
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture,proto", _params(("hls", "hlsfmp4")))
def test_b2_hls_media_playlist(crawls, grammar, corpus, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    source_duration = media.analyse(corpus[fixture]).duration
    assert source_duration is not None, f"ffprobe reports no duration for {fixture}"
    assert cr.renditions, f"{fixture} {proto}: master led to no media playlist"

    for rendition in cr.renditions:
        playlist = rendition.model
        assert isinstance(playlist, m3u8.MediaPlaylist), (
            f"{fixture} {proto}: {rendition.name} did not parse as a media playlist"
        )
        where = f"{fixture} {proto} {rendition.name}"
        assert playlist.segments, f"{where}: media playlist has no segments"
        assert playlist.endlist, f"{where}: #EXT-X-ENDLIST missing"
        assert playlist.validate() == [], (
            f"{where}: TARGETDURATION/EXTINF mismatch: {playlist.validate()}"
        )
        sequences = [segment.sequence for segment in playlist.segments]
        assert sequences == list(range(playlist.media_sequence, playlist.media_sequence + len(sequences))), (
            f"{where}: media sequence is not contiguous: {sequences} from {playlist.media_sequence}"
        )
        if rendition.container == "mp4":
            assert playlist.map is not None, f"{where}: fMP4 playlist has no #EXT-X-MAP"
            assert rendition.init is not None and rendition.init.status == 200, (
                f"{where}: #EXT-X-MAP URI did not serve: {playlist.map}"
            )

        total = playlist.total_duration()
        tolerance = max(segment.duration for segment in playlist.segments)
        assert abs(total - source_duration) <= tolerance, (
            f"{where}: playlist total {total:.3f}s is more than one segment "
            f"({tolerance:.3f}s) from the source {source_duration:.3f}s"
        )

    failures = cr.failures()
    assert not failures, f"{fixture} {proto}: playlist URL did not resolve:\n" + "\n".join(failures)


# ---------------------------------------------------------------------------
# B3 - DASH MPD
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture,proto", _params(("dash",), exclude=("subs_en.vtt",)))
def test_b3_dash_mpd(crawls, grammar, corpus, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest("dash", fixture))
    doc = cr.manifest
    assert isinstance(doc, mpd.Mpd), f"{fixture}: root is not an MPD: {cr.root.curl}"
    assert doc.type == "static", f"{fixture}: MPD type is {doc.type!r}, expected 'static'"
    assert doc.media_presentation_duration is not None, (
        f"{fixture}: MPD has no mediaPresentationDuration: {cr.root.curl}"
    )

    source = media.analyse(corpus[fixture])
    one_segment = _segment_length(doc)
    assert abs(doc.media_presentation_duration - source.duration) <= one_segment, (
        f"{fixture}: MPD duration {doc.media_presentation_duration:.3f}s vs source "
        f"{source.duration:.3f}s, more than one segment ({one_segment:.3f}s)"
    )

    representations = list(doc.representations())
    assert representations, f"{fixture}: MPD has no Representation"
    for rep in representations:
        assert rep.codecs, f"{fixture} {rep.id}: Representation has no codecs"
        assert rep.bandwidth > 0
        kind = _kind(rep)
        assert kind in ("video", "audio"), f"{fixture} {rep.id}: unknown content kind {kind!r}"
        if kind == "video":
            assert rep.width and rep.height, f"{fixture} {rep.id}: video has no width/height"
        else:
            assert rep.audio_sampling_rate, (
                f"{fixture} {rep.id}: audio has no audioSamplingRate"
            )

        init_url, media_urls = doc.expand_segment_urls(rep)
        assert init_url is not None, f"{fixture} {rep.id}: SegmentTemplate has no initialization"
        assert media_urls, f"{fixture} {rep.id}: SegmentTemplate expanded to no segments"
        assert len(set(media_urls)) == len(media_urls), f"{fixture} {rep.id}: duplicate segment URLs"

        template = doc._effective_template(rep)
        coverage = sum(step.d * (step.r + 1) for step in template.timeline) / template.timescale
        if kind == "video":
            stream = source.first("video")
        else:
            audio = source.by_type("audio")
            stream = audio[_audio_ordinal(rep.id)]
        extent = stream.extent_seconds()
        frame = stream.max_pts_step()
        assert coverage >= extent - frame - 0.002, (
            f"{fixture} {rep.id}: SegmentTimeline covers {coverage:.3f}s, source stream "
            f"needs {extent:.3f}s"
        )
        assert coverage - extent <= one_segment, (
            f"{fixture} {rep.id}: SegmentTimeline covers {coverage:.3f}s vs source "
            f"{extent:.3f}s, more than one segment of padding"
        )

    failures = cr.failures()
    assert not failures, f"{fixture}: MPD URL did not resolve:\n" + "\n".join(failures)


# ---------------------------------------------------------------------------
# B4 - crawl every URL a player would fetch
# ---------------------------------------------------------------------------


@pytest.mark.p0
@pytest.mark.parametrize("fixture,proto", _params(exclude=("subs_en.vtt",)))
def test_b4_crawl_every_url(crawls, grammar, fixture: str, proto: str) -> None:
    cr = crawls(grammar.manifest(proto, fixture))
    assert cr.renditions, f"{fixture} {proto}: manifest references no rendition"
    for rendition in cr.renditions:
        assert rendition.segments, f"{fixture} {proto} {rendition.name}: no segments fetched"
        assert all(resource.content_type for resource in rendition.resources), (
            f"{fixture} {proto} {rendition.name}: a resource has no Content-Type"
        )
    failures = cr.failures()
    assert not failures, f"{fixture} {proto}: crawl contract violation:\n" + "\n".join(failures)


# ---------------------------------------------------------------------------
# B5 - multiple audio tracks
# ---------------------------------------------------------------------------


@pytest.mark.p1
def test_b5_multi_audio_hls(crawls, grammar) -> None:
    cr = crawls(grammar.manifest("hls", "avc_aac_2audio.mp4"))
    master = cr.manifest
    assert isinstance(master, m3u8.MasterPlaylist)
    audio = [r for r in master.renditions if r.type == "AUDIO" and r.uri]
    assert len(audio) == 2, f"expected two audio renditions, got {[(r.name, r.uri) for r in audio]}"
    languages = {rendition.language for rendition in audio}
    assert len(languages) == 2 and None not in languages, (
        f"audio renditions do not have distinct languages: {languages}"
    )

    crawled = {rendition.name: rendition for rendition in cr.renditions}
    for rendition in audio:
        name = urlsplit(urljoin(master.url, rendition.uri)).path.rsplit("/", 1)[-1]
        assert name in crawled, f"audio rendition {rendition.name} -> {name} was not crawled"
        media_playlist = crawled[name].model
        assert isinstance(media_playlist, m3u8.MediaPlaylist) and media_playlist.segments
    assert not cr.failures(), "audio rendition URL did not resolve:\n" + "\n".join(cr.failures())


@pytest.mark.p1
def test_b5_multi_audio_dash(crawls, grammar) -> None:
    cr = crawls(grammar.manifest("dash", "avc_aac_2audio.mp4"))
    doc = cr.manifest
    assert isinstance(doc, mpd.Mpd)
    audio_sets = [
        adaptation
        for adaptation in doc.periods[0].adaptation_sets
        if all(_kind(rep) == "audio" for rep in adaptation.representations)
    ]
    assert len(audio_sets) == 2, f"expected two audio AdaptationSets, got {len(audio_sets)}"
    languages = {adaptation.lang for adaptation in audio_sets}
    assert len(languages) == 2 and None not in languages, (
        f"audio AdaptationSets do not have distinct languages: {languages}"
    )
    ids = {rep.id for adaptation in audio_sets for rep in adaptation.representations}
    assert len(ids) == 2, f"expected one Representation per audio track, got {sorted(ids)}"
    for adaptation in audio_sets:
        for rep in adaptation.representations:
            _init_url, urls = doc.expand_segment_urls(rep)
            assert urls, f"audio Representation {rep.id} expands to no segments"
    assert not cr.failures(), "audio Representation URL did not resolve:\n" + "\n".join(cr.failures())


# ---------------------------------------------------------------------------
# B6 - subtitles
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.parametrize("proto", ["hls", "hlsfmp4"])
def test_b6_hls_subtitles(client, grammar, proto: str) -> None:
    url = grammar.url(proto, "subs_en.vtt", "index.m3u8")
    cr = crawl_hls(client, url)
    playlist = cr.manifest
    assert isinstance(playlist, m3u8.MediaPlaylist)
    assert playlist.segments, f"{proto}: subtitle playlist has no segments"
    assert all(urlsplit(s.uri).path.endswith(".vtt") for s in playlist.segments), (
        f"{proto}: a subtitle segment does not end in .vtt: {[s.uri for s in playlist.segments]}"
    )
    assert not cr.failures(), f"{proto}: subtitle segment did not serve:\n" + "\n".join(cr.failures())

    previous_start = -1.0
    last_end = 0.0
    for segment in cr.renditions[0].segments:
        text = segment.body.decode("utf-8")
        assert text.startswith("WEBVTT"), f"{proto}: {segment.url} does not start with WEBVTT"
        assert media.vtt_timestamp_map(text) is not None, (
            f"{proto}: {segment.url} has no X-TIMESTAMP-MAP header"
        )
        cues = media.vtt_cues(text)
        assert cues, f"{proto}: {segment.url} has no cues"
        for cue in cues:
            assert cue.start >= previous_start - 1e-6, (
                f"{proto}: cue start {cue.start} goes backwards (previous {previous_start})"
            )
            assert cue.end > cue.start, f"{proto}: cue {cue} ends before it starts"
            previous_start = cue.start
            last_end = max(last_end, cue.end)

    total = playlist.total_duration()
    assert last_end <= total + max(s.duration for s in playlist.segments), (
        f"{proto}: last cue ends at {last_end:.3f}s beyond the playlist duration {total:.3f}s"
    )


@dataclass(frozen=True)
class SubtitleMpd:
    """The strict MPD parser rejects vod's text Representation (bandwidth="0"),
    so this manifest is checked field by field with the same ElementTree that
    parser is built on. Everything not listed here stays unasserted."""

    url: str
    curl: str
    duration_raw: str | None
    base_url: str


def _local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def _subtitle_mpd(client, grammar) -> SubtitleMpd:
    resp = client.get(grammar.manifest("dash", "subs_en.vtt"))
    assert resp.status == 200, f"subtitle MPD did not serve: {resp.curl()}"
    try:
        root = ET.fromstring(resp.body)
    except ET.ParseError as exc:
        raise AssertionError(f"subtitle MPD is not well-formed XML: {exc}: {resp.curl()}") from exc
    assert _local(root.tag) == "MPD", f"subtitle MPD root is {_local(root.tag)!r}: {resp.curl()}"
    assert root.get("type") == "static", f"subtitle MPD type is {root.get('type')!r}: {resp.curl()}"

    adaptation_sets = [element for element in root.iter() if _local(element.tag) == "AdaptationSet"]
    assert len(adaptation_sets) == 1, (
        f"subtitle MPD has {len(adaptation_sets)} AdaptationSets, expected 1: {resp.curl()}"
    )
    adaptation = adaptation_sets[0]
    assert adaptation.get("contentType") == "text", (
        f"subtitle AdaptationSet contentType is {adaptation.get('contentType')!r}: {resp.curl()}"
    )
    assert adaptation.get("mimeType") == "text/vtt", (
        f"subtitle AdaptationSet mimeType is {adaptation.get('mimeType')!r}: {resp.curl()}"
    )

    representations = [
        element for element in adaptation.iter() if _local(element.tag) == "Representation"
    ]
    assert len(representations) == 1, (
        f"subtitle AdaptationSet has {len(representations)} Representations: {resp.curl()}"
    )
    representation = representations[0]
    assert representation.get("id"), f"subtitle Representation has no id: {resp.curl()}"
    base_urls = [
        element.text.strip()
        for element in representation.iter()
        if _local(element.tag) == "BaseURL" and element.text
    ]
    assert len(base_urls) == 1, f"subtitle Representation needs one BaseURL: {resp.curl()}"

    return SubtitleMpd(
        url=resp.url,
        curl=resp.curl(),
        duration_raw=root.get("mediaPresentationDuration"),
        base_url=urljoin(resp.url, base_urls[0]),
    )


@pytest.mark.p1
def test_b6_dash_subtitles(client, grammar) -> None:
    subtitle = _subtitle_mpd(client, grammar)
    resp = client.get(subtitle.base_url)
    assert resp.status == 200, f"subtitle BaseURL did not serve: {resp.curl()}"
    text = resp.body.decode("utf-8")
    assert text.startswith("WEBVTT"), f"subtitle body does not start with WEBVTT: {resp.curl()}"
    cues = media.vtt_cues(text)
    assert cues, f"subtitle body has no cues: {resp.curl()}"
    starts = [cue.start for cue in cues]
    assert starts == sorted(starts), f"subtitle cue starts are not monotonic: {starts}"
    for cue in cues:
        assert cue.end > cue.start, f"cue ends before it starts: {cue}"


@pytest.mark.p1
def test_b6_dash_subtitle_duration(client, grammar) -> None:
    subtitle = _subtitle_mpd(client, grammar)
    assert subtitle.duration_raw is not None, f"subtitle MPD has no duration: {subtitle.curl}"
    duration = mpd.parse_duration(subtitle.duration_raw)
    cues = media.vtt_cues(client.get(subtitle.base_url).body.decode("utf-8"))
    last_end = max(cue.end for cue in cues)
    assert duration >= last_end, (
        f"MPD duration {duration:.3f}s does not cover the last cue at {last_end:.3f}s: "
        f"{subtitle.curl}"
    )


@pytest.mark.p1
def test_b6_dash_subtitle_init_is_not_a_server_error(client, grammar) -> None:
    subtitle = _subtitle_mpd(client, grammar)
    directory, name = subtitle.base_url.rsplit("/", 1)
    stem = name.rsplit(".", 1)[0]
    resp = client.get(f"{directory}/init-{stem}.mp4")
    # vod 96e45bc (G8): a text track has no init segment, so the request is
    # refused (400, like every unservable init shape) instead of a 500 from
    # the MP4 writer ('cannot synthesise stsd for media type 2').
    assert resp.status in (200, 400, 404), (
        f"subtitle init artifact answered {resp.status}, a server error: {resp.curl()}"
    )


# ---------------------------------------------------------------------------
# B7 - I-frame playlists
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.needs_ffmpeg
@pytest.mark.parametrize("fixture", IFRAME_FIXTURES)
def test_b7_iframe_playlist(crawls, grammar, corpus, fixture: str) -> None:
    cr = crawls(grammar.manifest("hls", fixture))
    master = cr.manifest
    assert isinstance(master, m3u8.MasterPlaylist)
    assert len(master.iframe_variants) == 1, (
        f"{fixture}: expected one I-FRAME-STREAM-INF, got {len(master.iframe_variants)}"
    )

    iframe = next((r for r in cr.renditions if r.iframes), None)
    assert iframe is not None, f"{fixture}: I-frame playlist was not crawled"
    playlist = iframe.model
    assert isinstance(playlist, m3u8.MediaPlaylist)
    assert playlist.i_frames_only, f"{fixture}: iframe playlist lacks #EXT-X-I-FRAMES-ONLY"
    assert playlist.endlist, f"{fixture}: iframe playlist lacks #EXT-X-ENDLIST"
    assert playlist.validate() == [], f"{fixture}: iframe playlist violates TARGETDURATION"
    assert playlist.segments, f"{fixture}: iframe playlist has no entries"
    assert all(segment.byterange is not None for segment in playlist.segments), (
        f"{fixture}: an I-frame entry has no #EXT-X-BYTERANGE"
    )
    assert not cr.failures(), f"{fixture}: iframe entry did not resolve:\n" + "\n".join(cr.failures())

    keyframes = media.analyse(corpus[fixture]).first("video").packets.keyframes
    assert len(playlist.segments) == keyframes, (
        f"{fixture}: iframe playlist has {len(playlist.segments)} entries, source has "
        f"{keyframes} keyframes (measured tolerance: 0)"
    )


# ---------------------------------------------------------------------------
# B8 - track selection
# ---------------------------------------------------------------------------


@pytest.mark.p1
@pytest.mark.needs_ffmpeg
def test_b8_hls_track_selection(client, grammar, tmp_path) -> None:
    expectations = {
        "index-v1.m3u8": {"video"},
        "index-a1.m3u8": {"audio"},
        "index-v1-a1.m3u8": {"video", "audio"},
    }
    for artifact, expected in expectations.items():
        cr = crawl_hls(client, grammar.url("hls", "avc_aac_2audio.mp4", artifact))
        assert not cr.failures(), f"{artifact}: did not resolve:\n" + "\n".join(cr.failures())
        rendition = cr.renditions[0]
        target = tmp_path / f"{artifact}.seg"
        target.write_bytes(rendition.segments[0].body)
        kinds = {stream.codec_type for stream in media.analyse(target).streams}
        assert kinds & {"video", "audio"} == expected, (
            f"{artifact}: segment carries {sorted(kinds)}, expected exactly {sorted(expected)}"
        )


@pytest.mark.p1
def test_b8_dash_track_selection(client, grammar) -> None:
    expectations = {
        "manifest-v1.mpd": {"video"},
        "manifest-a1.mpd": {"audio"},
        "manifest-v1-a1.mpd": {"video", "audio"},
    }
    for artifact, expected in expectations.items():
        cr = crawl_dash(client, grammar.url("dash", "avc_aac_2audio.mp4", artifact))
        doc = cr.manifest
        assert isinstance(doc, mpd.Mpd)
        kinds = {_kind(rep) for rep in doc.representations()}
        assert kinds == expected, f"{artifact}: MPD lists {sorted(kinds)}, expected {sorted(expected)}"
        assert not cr.failures(), f"{artifact}: did not resolve:\n" + "\n".join(cr.failures())


# ---------------------------------------------------------------------------
# stream_kinds is shared with group C; keep its contract pinned here.
# ---------------------------------------------------------------------------


def test_stream_kinds_reports_selected_tracks(crawls, grammar) -> None:
    cr = crawls(grammar.manifest("hls", "avc_aac_2audio.mp4"))
    by_name = {rendition.name: stream_kinds(rendition) for rendition in cr.renditions}
    assert by_name["index-v1.m3u8"] == (True, ())
    assert by_name["index-a1.m3u8"] == (False, (0,))
    assert by_name["index-a2.m3u8"] == (False, (1,))
