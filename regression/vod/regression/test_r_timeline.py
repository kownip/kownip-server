"""Group R -- one timeline across remux and transcode renditions (Lounge L1).

Viewers of one file in a synchronized room may get different renditions. If a
rendition presents a frame at another player time than the remux does, the
viewers sit at a permanent offset. vod starts every presentation at the first
video frame (audio that presents earlier is not output), so the comparison is
``T(frame) = pts_time - origin`` with origin = the first video PTS of the first
segment (for the source file: its first video frame PTS). Raw first PTS is
recorded too (vod's transcodes start at +10 s, remux does not).

Each frame of the generated fixtures carries its index in a bit code
(``harness.timeline``), so frames are matched by index, not by time.

Audio must stay in sync with the picture in each rendition too. The lip-sync
error is the video's offset from the source minus the audio's, where the audio
offset is measured on the first audio sample of the output against the first
source audio packet that presents at or after the first video frame (the ones
before it are not output). It must be within 40 ms for the remux and every
transcode.
"""

from __future__ import annotations

import shutil
import statistics
from urllib.parse import urljoin

import pytest

from regression.harness import ffprobe, m3u8, timeline, transcode
from regression.harness.client import Client
from regression.harness.grammar import Grammar

pytestmark = [pytest.mark.regression, pytest.mark.needs_spawn, pytest.mark.needs_ffmpeg, pytest.mark.slow,
              pytest.mark.timeout(600)]

TOLERANCE = 0.040
TOKENS = ("qh1080r8000", "qh720r4000", "qh480r1500")


@pytest.fixture(scope="module")
def timeline_root(tmp_path_factory, corpus):
    root = tmp_path_factory.mktemp("timeline-root")
    shutil.copyfile(corpus["avc_aac.mp4"], root / "avc_aac.mp4")  # the readiness probe's file
    timeline.make_timeline_fixtures(root)
    return root


def _first_or_none(path, selector):
    try:
        return transcode.first_pts(path, selector)
    except AssertionError:
        return None


def _source_audio_times(path) -> list[float]:
    """Audio packet times ffmpeg presents for ``path``: packets that the edit
    list marks as discarded (flag D, pre-roll before the edit) do not count."""
    out = ffprobe._run(
        ["-select_streams", "a:0", "-show_entries", "packet=pts_time,flags", "-of", "csv=p=0", str(path)], 120)
    times = []
    for line in out.splitlines():
        parts = line.strip().strip(",").split(",")
        if len(parts) >= 2 and parts[0] != "N/A" and "D" not in parts[1]:
            times.append(float(parts[0]))
    assert times, f"no presented audio in {path}"
    return sorted(times)


def _first_video_decode_delay(path) -> float:
    """PTS minus DTS of the first video packet in decode order: the time hls.js
    (which maps a frame to ``PTS - min(first audio PTS, first video DTS)``)
    shows a frame earlier than a player that starts at the first video PTS."""
    out = ffprobe._run(
        ["-select_streams", "v:0", "-show_entries", "packet=pts_time,dts_time", "-of", "csv=p=0", str(path)], 60)
    for line in out.splitlines():
        parts = line.strip().strip(",").split(",")
        if len(parts) >= 2 and "N/A" not in parts[:2]:
            return float(parts[0]) - float(parts[1])
    raise AssertionError(f"no video packet with pts and dts in {path}")


def _origin_and_frames(http: Client, master_url: str, work) -> tuple[float, float, list[tuple[float, int]], float, float, float]:
    """(raw first PTS, origin, frames, A/V skew, first audio PTS, decode delay) of an HLS output reached through its master playlist.

    The origin is the first video PTS of segment 0: vod starts the presentation
    at the first video frame, and a player puts playlist time 0 there. The
    decode delay is PTS minus DTS of segment 0's first video packet."""
    master = http.get(master_url)
    assert master.status == 200, master.curl()
    parsed = m3u8.parse(master.body.decode("utf-8"), master_url)
    assert parsed.variants, master_url
    variant_url = urljoin(master_url, parsed.variants[0].uri)
    variant = http.get(variant_url)
    assert variant.status == 200, variant.curl()
    media = m3u8.parse(variant.body.decode("utf-8"), variant_url)
    seg = http.get(urljoin(variant_url, media.segments[0].uri))
    assert seg.status == 200, seg.curl()
    seg_path = work / f"first-{abs(hash(master_url))}.ts"
    seg_path.write_bytes(seg.body)
    video_first, audio_first = _first_or_none(seg_path, "v:0"), _first_or_none(seg_path, "a:0")
    assert video_first is not None, f"{master_url}: segment 0 has no video (an audio-only lead)"
    assert audio_first is not None, f"{master_url}: segment 0 has no audio"
    fr = timeline.frames(master_url)
    return (min(t for t, _ in fr), video_first, fr, video_first - audio_first, audio_first,
            _first_video_decode_delay(seg_path))


def _padding(frames) -> tuple[int, float]:
    """(frames, seconds) of the leading run of copies of the first frame, not
    counting the last copy: a transcode may freeze its first frame to cover a
    video that starts late."""
    if not frames:
        return 0, 0.0
    k = 1
    while k < len(frames) and frames[k][1] == frames[0][1]:
        k += 1
    return k - 1, frames[k - 1][0] - frames[0][0]


def _rel(frames, origin):
    """index -> time relative to ``origin``. A leading run of copies of the
    first index pairs on its LAST copy; any other repeat pairs on its first."""
    pad, _ = _padding(frames)
    out: dict[int, float] = {}
    for n, (pts, idx) in enumerate(frames):
        if n < pad:
            continue
        out.setdefault(idx, pts - origin)
    return out


def _compare(name, raw_first, origin, frames, ref_rel, ref_set):
    rel = _rel(frames, origin)
    pad, pad_s = _padding(frames)
    common = sorted(set(rel) & set(ref_rel))
    d = [rel[i] - ref_rel[i] for i in common]
    dropped = len(ref_set - set(rel))
    dup = len(frames) - pad - len(rel)
    row = (name, raw_first, origin, statistics.median(d) if d else float("nan"),
           max((abs(x) for x in d), default=float("nan")), len(common), f"{dropped}/{dup}",
           f"{pad}f/{pad_s:.2f}s")
    return row, d


def _lip_sync(frames, origin, audio_first, src_rel, src_audio_rel) -> float:
    """Video offset minus audio offset, both from matched content. c_v is the
    median over paired frame indices of (output player time - source time);
    c_a is the player time of the first audio sample minus the source time of
    the first source audio packet that the output keeps (``src_audio_rel``)."""
    rel = _rel(frames, origin)
    common = [i for i in rel if i in src_rel]
    c_v = statistics.median(rel[i] - src_rel[i] for i in common) if common else float("nan")
    c_a = (audio_first - origin) - src_audio_rel
    return c_v - c_a


def _table(fixture, rows, skews, src_skew, lips) -> str:
    head = (f"{'rendition':<22}{'raw first PTS':>14}{'origin':>9}{'median dT':>11}{'max|dT|':>9}{'frames':>8}"
            f"{'drop/dup':>10}{'padding':>11}{'A/V skew':>10}{'skew-src':>10}{'lip sync':>10}")
    lines = [f"\n== {fixture} (vs remux; remux row is vs source) ==", head]
    for (n, raw, org, med, mx, cnt, dd, pad), skew, lip in zip(rows, skews, lips):
        lines.append(f"{n:<22}{raw:>14.3f}{org:>9.3f}{med:>11.4f}{mx:>9.4f}{cnt:>8}{dd:>10}{pad:>11}"
                     f"{skew:>10.3f}{skew - src_skew:>10.3f}{lip:>10.4f}")
    return "\n".join(lines)


@pytest.mark.parametrize("fixture", timeline.FIXTURE_NAMES)
def test_r1_remux_and_transcodes_share_one_timeline(fixture, spawn_transcode, grammar, timeline_root, tmp_path) -> None:
    """Every rendition presents each frame at the remux's playlist time, within 40 ms.

    Mutation: a transcode that keeps its +10 s base offset in the first
    segment's timestamps while the remux starts at 0 would only be caught here
    if the offset leaks into the playlist-relative time; a per-rendition shift
    (audio priming, B-frame delay, edit-list handling) shows as a non-zero dT.
    """
    server = spawn_transcode(tmp_path, root=timeline_root)
    g = Grammar(grammar.kind, server.base_url)
    rows, skews, lips, failures = [], [], [], []
    with Client(server.base_url, timeout=300.0) as http:
        raw, origin, remux, remux_skew, remux_audio, _ = _origin_and_frames(http, g.manifest("hls", fixture), tmp_path)
        # The source's origin is the first frame the remux presents. vod may
        # start later than the file's first decoded frame (it drops the
        # pre-roll of a file cut at a non-key frame), and then the source's
        # frames before that one are not part of the presentation.
        source = timeline.frames(timeline_root / fixture)
        first_idx = min(remux, key=lambda f: f[0])[1]
        src_origin = min(t for t, i in source if i == first_idx)
        src_audio_times = _source_audio_times(timeline_root / fixture)
        # The output keeps the audio that presents at or after the first video frame.
        src_audio = min(t for t in src_audio_times if t >= src_origin - 0.001)
        src_skew = src_origin - src_audio
        src_rel = _rel(source, src_origin)
        src_set = {i for i, t in src_rel.items() if t >= -0.001}
        src_audio_rel = src_audio - src_origin
        if fixture == "zero_start.mp4":
            indices = [i for _, i in source]
            assert all(b > a for a, b in zip(indices, indices[1:])), "source indices are not strictly increasing"
            assert sum(1 for a, b in zip(indices, indices[1:]) if b - a > 1) <= len(indices) // 25

        row, d = _compare("remux (vs source)", raw, origin, remux, src_rel, src_set)
        rows.append(row)
        skews.append(remux_skew)
        lip = _lip_sync(remux, origin, remux_audio, src_rel, src_audio_rel)
        lips.append(lip)
        if not abs(lip) <= TOLERANCE:
            failures.append("remux lip sync")
        if not d or max(abs(x) for x in d) > TOLERANCE:
            failures.append(row[0])
        remux_rel = _rel(remux, origin)

        for token in TOKENS:
            url = g.url("hls", fixture, f"master-v1-a1-{token}.m3u8")
            raw, origin, fr, skew, fr_audio, _ = _origin_and_frames(http, url, tmp_path)
            if fixture == "zero_start.mp4" and token == "qh480r1500":
                idx = [i for _, i in sorted(fr)]
                assert all(b > a for a, b in zip(idx, idx[1:])), "480p indices are not strictly increasing"
                assert sum(1 for a, b in zip(idx, idx[1:]) if b - a > 1) <= len(idx) // 25
            row, d = _compare(token, raw, origin, fr, remux_rel, set(remux_rel))
            if _padding(fr)[0]:
                failures.append(f"{token} freezes its first frame ({_padding(fr)[0]} frames)")
            rows.append(row)
            skews.append(skew)
            if not d or max(abs(x) for x in d) > TOLERANCE:
                failures.append(token)
            missing = len(set(remux_rel) - set(_rel(fr, origin)))
            if missing:
                failures.append(f"{token} misses {missing} frames of the remux")
            lip = _lip_sync(fr, origin, fr_audio, src_rel, src_audio_rel)
            lips.append(lip)
            if not abs(lip) <= TOLERANCE:
                failures.append(f"{token} lip sync")

    print(_table(fixture, rows, skews, src_skew, lips))
    print(f"source A/V skew {src_skew:.3f} s (first kept audio packet)")
    assert not failures, f"{fixture}: timeline or A/V skew differs beyond {TOLERANCE * 1000:.0f} ms for {failures}"


def _last_segment_frames(server, grammar, fixture, work, sequential: bool):
    """(segment count, [(pts, index)]) of the last segment of ``qh720r4000``.

    With ``sequential`` every earlier segment is fetched first, in order; without
    it the last one is the first request, so the transcoder starts there, as
    after a seek."""
    g = Grammar(grammar.kind, server.base_url)
    with Client(server.base_url, timeout=300.0) as http:
        master_url = g.url("hls", fixture, "master-v1-a1-qh720r4000.m3u8")
        master = http.get(master_url)
        assert master.status == 200, master.curl()
        parsed = m3u8.parse(master.body.decode("utf-8"), master_url)
        variant_url = urljoin(master_url, parsed.variants[0].uri)
        variant = http.get(variant_url)
        assert variant.status == 200, variant.curl()
        segments = m3u8.parse(variant.body.decode("utf-8"), variant_url).segments
        if sequential:
            for seg_ref in segments[:-1]:
                r = http.get(urljoin(variant_url, seg_ref.uri))
                assert r.status == 200, r.curl()
        last = http.get(urljoin(variant_url, segments[-1].uri))
        assert last.status == 200, last.curl()
    path = work / f"last-{'seq' if sequential else 'cold'}.ts"
    path.write_bytes(last.body)
    return len(segments), timeline.frames(path)


@pytest.mark.parametrize("fixture", ("zero_start.mp4", "nonzero_start.mp4"))
def test_r2_cold_start_matches_sequential(fixture, spawn_transcode, grammar, timeline_root, tmp_path) -> None:
    """The last transcode segment, requested first on a fresh server, has the
    same frames at the same times (within 40 ms) as the one reached by playing
    the segments in order."""
    results = {}
    for mode in ("cold", "seq"):
        work = tmp_path / mode
        work.mkdir()
        server = spawn_transcode(work, root=timeline_root)
        results[mode] = _last_segment_frames(server, grammar, fixture, work, mode == "seq")
    (n_cold, cold), (n_seq, seq) = results["cold"], results["seq"]
    print(f"\n{fixture}: {n_cold} segments; last segment {len(cold)} frames cold, {len(seq)} sequential")
    assert n_cold == n_seq
    assert [i for _, i in cold] == [i for _, i in seq], "frame indices differ"
    worst = max(abs(a - b) for (a, _), (b, _) in zip(cold, seq))
    print(f"max |dT| cold vs sequential: {worst:.4f} s")
    assert worst <= TOLERANCE
