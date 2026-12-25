"""Unit tests for the strict DASH MPD parser."""

from pathlib import Path

import pytest

from regression.harness import corpus
from regression.harness.mpd import ParseError, parse, parse_duration

DATA = Path(__file__).with_name("data")
BASE = "http://vod.test"
MANIFEST_URL = f"{BASE}/local/dash/content/avc_aac.mp4/manifest.mpd"
NS = 'xmlns="urn:mpeg:dash:schema:mpd:2011"'

CORPUS = corpus.DIRECTORY or Path("no-corpus-configured")

needs_ffmpeg = pytest.mark.skipif(
    not __import__("shutil").which("ffprobe") or not CORPUS.is_dir(),
    reason="ffprobe and the vod corpus are needed for the computed expectations",
)


def read(name: str) -> str:
    return (DATA / name).read_text(encoding="utf-8")


# ---------------------------------------------------------------------------
# durations
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(
    "text, seconds",
    [
        ("PT12S", 12.0),
        ("PT12.021S", 12.021),
        ("PT0.5S", 0.5),
        ("PT10M", 600.0),
        ("PT1H2M3.5S", 3723.5),
    ],
)
def test_parse_duration(text, seconds):
    assert parse_duration(text) == pytest.approx(seconds)


@pytest.mark.parametrize("text", ["12S", "PT", "PT1D", "P1DT1S", "PT1.2.3S", "PT-1S"])
def test_parse_duration_rejects_invalid(text):
    with pytest.raises(ParseError):
        parse_duration(text)


# ---------------------------------------------------------------------------
# good hand-written inputs
# ---------------------------------------------------------------------------

GOOD = f"""<?xml version="1.0"?>
<MPD {NS} type="static" mediaPresentationDuration="PT12S" minBufferTime="PT2S">
  <BaseURL>http://cdn.test/v/</BaseURL>
  <Period id="p0">
    <AdaptationSet id="1" contentType="video" mimeType="video/mp4" lang="en">
      <BaseURL>video/</BaseURL>
      <SegmentTemplate timescale="1000" duration="2000" startNumber="5"
          initialization="init-$RepresentationID$.mp4"
          media="seg-$Number%05d$-$RepresentationID$-$Bandwidth$.m4s"/>
      <Representation id="v1" bandwidth="800000" codecs="avc1.42c01e"
          width="640" height="360" frameRate="30" audioSamplingRate="48000"/>
    </AdaptationSet>
    <AdaptationSet id="2" contentType="audio" lang="de">
      <ContentProtection schemeIdUri="urn:mpeg:dash:mp4protection:2011" value="cenc"/>
      <Representation id="a1" bandwidth="128000" codecs="mp4a.40.2"
          audioSamplingRate="48000"/>
    </AdaptationSet>
  </Period>
</MPD>
"""


def test_parse_good_mpd():
    mpd = parse(GOOD, MANIFEST_URL)
    assert mpd.type == "static"
    assert mpd.media_presentation_duration == pytest.approx(12.0)
    assert mpd.min_buffer_time == pytest.approx(2.0)
    assert len(mpd.periods) == 1
    period = mpd.periods[0]
    assert period.id == "p0"
    assert len(period.adaptation_sets) == 2
    as_video, as_audio = period.adaptation_sets
    assert (as_video.id, as_video.content_type, as_video.mime_type, as_video.lang) == (
        "1",
        "video",
        "video/mp4",
        "en",
    )
    assert as_audio.lang == "de"
    assert len(as_audio.content_protection) == 1
    assert as_audio.content_protection[0].scheme_id_uri == "urn:mpeg:dash:mp4protection:2011"
    reps = list(mpd.representations())
    assert [r.id for r in reps] == ["v1", "a1"]
    v = reps[0]
    assert v.bandwidth == 800000
    assert v.codecs == "avc1.42c01e"
    assert (v.width, v.height) == (640, 360)
    assert v.frame_rate == "30"
    assert v.audio_sampling_rate == 48000
    assert v.mime_type is None  # inherited from the AdaptationSet

    init, media = mpd.expand_segment_urls(v)
    assert init == "http://cdn.test/v/video/init-v1.mp4"
    assert len(media) == 6
    assert media[0] == "http://cdn.test/v/video/seg-00005-v1-800000.m4s"
    assert media[-1] == "http://cdn.test/v/video/seg-00010-v1-800000.m4s"


def test_expand_without_template_raises():
    mpd = parse(GOOD, MANIFEST_URL)
    audio = list(mpd.representations())[1]
    with pytest.raises(ParseError) as excinfo:
        mpd.expand_segment_urls(audio)
    assert "SegmentTemplate" in str(excinfo.value)


TIMELINE = f"""<MPD {NS} type="static" mediaPresentationDuration="PT4S">
  <Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <SegmentTemplate timescale="90000" startNumber="1"
          initialization="init-$RepresentationID$.mp4"
          media="seg-$Number$-$Time$-$Bandwidth$.m4s">
        <SegmentTimeline>
          <S t="0" d="90000" r="2"/>
          <S d="45000"/>
        </SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v1" bandwidth="500000" codecs="avc1.42c01e"/>
    </AdaptationSet>
  </Period>
</MPD>
"""


def test_expand_timeline():
    mpd = parse(TIMELINE, MANIFEST_URL)
    rep = list(mpd.representations())[0]
    init, media = mpd.expand_segment_urls(rep)
    assert init == f"{BASE}/local/dash/content/avc_aac.mp4/init-v1.mp4"
    assert media == [
        f"{BASE}/local/dash/content/avc_aac.mp4/seg-1-0-500000.m4s",
        f"{BASE}/local/dash/content/avc_aac.mp4/seg-2-90000-500000.m4s",
        f"{BASE}/local/dash/content/avc_aac.mp4/seg-3-180000-500000.m4s",
        f"{BASE}/local/dash/content/avc_aac.mp4/seg-4-270000-500000.m4s",
    ]


def test_expand_literal_dollar():
    text = TIMELINE.replace(
        'media="seg-$Number$-$Time$-$Bandwidth$.m4s"',
        'media="a$$b-$Number$-$Time$.m4s"',
    )
    mpd = parse(text, MANIFEST_URL)
    rep = list(mpd.representations())[0]
    _, media = mpd.expand_segment_urls(rep)
    assert media[0].endswith("/a$b-1-0.m4s")


def test_expand_negative_repeat_bounded_by_next_segment():
    text = f"""<MPD {NS} type="static" mediaPresentationDuration="PT2S">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate timescale="1000" media="s-$Number$.m4s">
        <SegmentTimeline>
          <S t="0" d="100" r="-1"/>
          <S t="1000" d="100"/>
        </SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v1" bandwidth="1"/>
    </AdaptationSet>
  </Period>
</MPD>
"""
    mpd = parse(text, MANIFEST_URL)
    rep = list(mpd.representations())[0]
    _, media = mpd.expand_segment_urls(rep)
    assert len(media) == 11
    assert media[0].endswith("/s-1.m4s")
    assert media[-1].endswith("/s-11.m4s")


# ---------------------------------------------------------------------------
# bad inputs
# ---------------------------------------------------------------------------


def test_rejects_malformed_xml():
    with pytest.raises(ParseError):
        parse("<MPD><Period></MPD>", MANIFEST_URL)


def test_rejects_wrong_root():
    with pytest.raises(ParseError) as excinfo:
        parse("<foo/>", MANIFEST_URL)
    assert "MPD" in str(excinfo.value)


BAD = [
    pytest.param(
        f'<MPD {NS} type="static"/>',
        "Period",
        id="no-period",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period/></MPD>',
        "AdaptationSet",
        id="period-without-adaptationset",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet contentType="video"/></Period></MPD>',
        "Representation",
        id="adaptationset-without-representation",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<SegmentTemplate timescale="1" initialization="i.mp4"/>'
        '<Representation id="v1" bandwidth="1"/>'
        "</AdaptationSet></Period></MPD>",
        "media",
        id="template-without-media",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<SegmentTemplate timescale="0" media="s-$Number$.m4s"/>'
        '<Representation id="v1" bandwidth="1"/>'
        "</AdaptationSet></Period></MPD>",
        "timescale",
        id="template-zero-timescale",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<SegmentTemplate timescale="1000" duration="0" media="s-$Number$.m4s"/>'
        '<Representation id="v1" bandwidth="1"/>'
        "</AdaptationSet></Period></MPD>",
        "duration",
        id="template-zero-duration",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<SegmentTemplate timescale="1000" media="s-$Number$.m4s">'
        "<SegmentTimeline><S t=\"0\"/></SegmentTimeline>"
        "</SegmentTemplate>"
        '<Representation id="v1" bandwidth="1"/>'
        "</AdaptationSet></Period></MPD>",
        "requires d",
        id="segment-timeline-missing-d",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<SegmentTemplate timescale="1000" media="s-$Number$.m4s">'
        "<SegmentTimeline><S t=\"0\" d=\"-1\"/></SegmentTimeline>"
        "</SegmentTemplate>"
        '<Representation id="v1" bandwidth="1"/>'
        "</AdaptationSet></Period></MPD>",
        "invalid d",
        id="segment-timeline-negative-d",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<SegmentTemplate timescale="1000" media="s-$Number$.m4s">'
        "<SegmentTimeline></SegmentTimeline>"
        "</SegmentTemplate>"
        '<Representation id="v1" bandwidth="1"/>'
        "</AdaptationSet></Period></MPD>",
        "SegmentTimeline",
        id="empty-segment-timeline",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<Representation bandwidth="1"/>'
        "</AdaptationSet></Period></MPD>",
        "id",
        id="representation-without-id",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<Representation id="v1"/>'
        "</AdaptationSet></Period></MPD>",
        "bandwidth",
        id="representation-without-bandwidth",
    ),
    pytest.param(
        f'<MPD {NS} type="static"><Period><AdaptationSet>'
        '<Representation id="v1" bandwidth="many"/>'
        "</AdaptationSet></Period></MPD>",
        "bandwidth",
        id="representation-bad-bandwidth",
    ),
    pytest.param(
        f'<MPD {NS} type="static" mediaPresentationDuration="12s"><Period>'
        '<AdaptationSet><Representation id="v1" bandwidth="1"/></AdaptationSet>'
        "</Period></MPD>",
        "mediaPresentationDuration",
        id="bad-mpd-duration",
    ),
]


@pytest.mark.parametrize("text, needle", BAD)
def test_rejects_bad_mpd(text, needle):
    with pytest.raises(ParseError) as excinfo:
        parse(text, MANIFEST_URL)
    assert needle in str(excinfo.value)


def test_expand_rejects_unknown_identifier():
    text = TIMELINE.replace("seg-$Number$-$Time$-$Bandwidth$.m4s", "seg-$Foo$.m4s")
    mpd = parse(text, MANIFEST_URL)
    rep = list(mpd.representations())[0]
    with pytest.raises(ParseError) as excinfo:
        mpd.expand_segment_urls(rep)
    assert "$Foo$" in str(excinfo.value)


def test_expand_rejects_unterminated_identifier():
    text = TIMELINE.replace("seg-$Number$-$Time$-$Bandwidth$.m4s", "seg-$Number.m4s")
    mpd = parse(text, MANIFEST_URL)
    rep = list(mpd.representations())[0]
    with pytest.raises(ParseError):
        mpd.expand_segment_urls(rep)


def test_parse_rejects_negative_repeat_without_bound():
    text = f"""<MPD {NS} type="static">
  <Period>
    <AdaptationSet mimeType="video/mp4">
      <SegmentTemplate timescale="1000" media="s-$Number$.m4s">
        <SegmentTimeline><S t="0" d="100" r="-1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v1" bandwidth="1"/>
    </AdaptationSet>
  </Period>
</MPD>
"""
    with pytest.raises(ParseError) as excinfo:
        parse(text, MANIFEST_URL)
    assert "repeat" in str(excinfo.value).lower()


def test_expand_rejects_template_without_timing():
    text = f"""<MPD {NS} type="static"><Period><AdaptationSet>
      <SegmentTemplate timescale="1000" media="s-$Number$.m4s"/>
      <Representation id="v1" bandwidth="1"/>
    </AdaptationSet></Period></MPD>
"""
    mpd = parse(text, MANIFEST_URL)
    rep = list(mpd.representations())[0]
    with pytest.raises(ParseError) as excinfo:
        mpd.expand_segment_urls(rep)
    assert "duration" in str(excinfo.value)


# ---------------------------------------------------------------------------
# real samples captured from vod
# ---------------------------------------------------------------------------


def test_real_mpd_structure_and_expansion():
    mpd = parse(read("dash_avc_aac_manifest.mpd"), MANIFEST_URL)
    assert mpd.type == "static"
    assert mpd.media_presentation_duration == pytest.approx(12.021)
    assert mpd.min_buffer_time == pytest.approx(4.0)
    assert len(mpd.periods) == 1
    assert len(mpd.periods[0].adaptation_sets) == 2
    reps = list(mpd.representations())
    assert [r.id for r in reps] == ["v1-x3", "a1-x3"]
    video, audio = reps
    assert (video.mime_type, video.codecs, video.width, video.height) == (
        "video/mp4",
        "avc1.42c01e",
        640,
        360,
    )
    assert (audio.mime_type, audio.codecs, audio.audio_sampling_rate) == (
        "audio/mp4",
        "mp4a.40.2",
        48000,
    )

    init, media = mpd.expand_segment_urls(video)
    assert init == f"{BASE}/local/dash/content/avc_aac.mp4/init-v1-x3.mp4"
    assert len(media) == 3
    assert [u.rsplit("/", 1)[-1] for u in media] == [
        "fragment-1-v1-x3.m4s",
        "fragment-2-v1-x3.m4s",
        "fragment-3-v1-x3.m4s",
    ]
    assert all(u.startswith(f"{BASE}/local/dash/content/avc_aac.mp4/") for u in media)

    init, media = mpd.expand_segment_urls(audio)
    assert init == f"{BASE}/local/dash/content/avc_aac.mp4/init-a1-x3.mp4"
    assert len(media) == 4
    assert media[-1].endswith("/fragment-4-a1-x3.m4s")


def test_real_mpd_v1_selection():
    mpd = parse(read("dash_avc_aac_manifest_v1.mpd"), MANIFEST_URL)
    reps = list(mpd.representations())
    assert [r.id for r in reps] == ["v1-x3"]
    _, media = mpd.expand_segment_urls(reps[0])
    assert len(media) == 3


def test_real_multi_audio_mpd():
    mpd = parse(read("dash_2audio_manifest.mpd"), f"{BASE}/local/dash/content/avc_aac_2audio.mp4/manifest.mpd")
    reps = list(mpd.representations())
    assert [r.id for r in reps] == ["v1-x3", "a1-x3", "a2-x3"]
    audio_sets = [
        as_
        for as_ in mpd.periods[0].adaptation_sets
        if as_.representations and as_.representations[0].mime_type == "audio/mp4"
    ]
    assert len(audio_sets) == 2
    assert {a.lang for a in audio_sets} == {"en", "de"}
    for rep in reps:
        init, media = mpd.expand_segment_urls(rep)
        assert init is not None and init.startswith(f"{BASE}/local/dash/content/avc_aac_2audio.mp4/")
        assert len(media) in (3, 4)
        assert all(u.startswith(f"{BASE}/local/dash/content/avc_aac_2audio.mp4/") for u in media)


@needs_ffmpeg
def test_real_mpd_duration_matches_ffprobe():
    from regression.harness.ffprobe import duration

    mpd = parse(read("dash_avc_aac_manifest.mpd"), MANIFEST_URL)
    source = duration(CORPUS / "avc_aac.mp4")
    assert abs(mpd.media_presentation_duration - source) < 0.5
