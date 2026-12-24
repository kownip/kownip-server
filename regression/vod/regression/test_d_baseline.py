"""D1-D3: byte baseline, determinism and cross-process sampling.

D1 replays the fixture x shape matrix copied from ``vod/snapshot_test.go`` and
compares every cell with ``baselines/regression-<grammar>.json``.  In the
default mode manifests are compared by their normalised hash (so the stage 2b
grammar cutover and stage 6 relative URLs do not rewrite the baseline);
``--raw-baseline`` compares raw bytes and requires the target to have the same
base URL as the capture (manifest bodies embed host and port).

D2 proves the same URL returns identical bytes twice and after a cold restart.
D3 compares ten seeded random cells between two freshly spawned processes.

Capture only happens with ``--capture-baseline`` (registered by
``regression/conftest_d.py``; see that module for how to load it).
"""

from __future__ import annotations

import random
from pathlib import Path
from urllib.parse import urlsplit

import pytest

from regression.harness import baseline
from regression.harness.client import Client
from regression.harness.grammar import Grammar
from regression.harness.server import VodServer

pytestmark = pytest.mark.regression

# Copied from snapshot_test.go in the old Go vod
# (snapshotMatrix).  Keep in sync by copy: this list must stay reviewable in
# one place, exactly like the Go suite's.
MATRIX: dict[str, tuple[str, ...]] = {
    "hls": (
        "master.m3u8",
        "index.m3u8",
        "index-v1.m3u8",
        "index-a1.m3u8",
        "index-v1-a1.m3u8",
        "iframes.m3u8",
        "iframes-v1-a1.m3u8",
        "seg-1-v1-a1.ts",
        "seg-2-v1-a1.ts",
        "encryption.key",
        "thumb-1.jpg",
        "index-c1.m3u8",
        "seg-0-v1-a1.ts",
        "seg-1-s2-v1-a1.ts",
        "index-s2-v1-a1.m3u8",
        "index-v9.m3u8",
        "unknown.m3u8",
    ),
    "hlsfmp4": (
        "master.m3u8",
        "index.m3u8",
        "init-v1-a1.mp4",
        "init-v1.mp4",
        "seg-1-v1-a1.m4s",
        "iframes.m3u8",
        "seg-1-s2-v1-a1.m4s",
        "init-s2-v1-a1.mp4",
        "encryption.key",
    ),
    "dash": (
        "manifest.mpd",
        "manifest-v1.mpd",
        "manifest-a1.mpd",
        "init-v1.mp4",
        "init-a1.mp4",
        "init-v1-x3.mp4",
        "fragment-1-v1-x3.m4s",
        "fragment-1-a1-x3.m4s",
        "fragment-0-v1-x3.m4s",
        "fragment-1-f2-v1-x3.m4s",
        "fragment-1-s2-v1-x3.m4s",
        "fragment-1-f0-v1-x3.m4s",
        "fragment-1-i1-v1-x3.m4s",
        "fragment-1-i0-v1-x3.m4s",
        "init-s2-v1-x3.mp4",
        "encryption.key",
    ),
}

# Copied from snapshot_test.go (snapshotFixtures).
FIXTURES: tuple[str, ...] = (
    "avc_aac.mp4",
    "avc_aac_2audio.mp4",
    "avc_aac_allkey.mp4",
    "avc_aac_faststart.mp4",
    "avc_aac_negcts.mp4",
    "avc_aac_vfr.mp4",
    "avc_ac3.mp4",
    "hevc_aac.mp4",
    "tiny_3s.mp4",
    "vp9_opus.mp4",
    "bunny_qt.mov",
    "avc_aac.mkv",
    "avc_aac_nocues.mkv",
    "avc_aac_subs.mkv",
    "avc_flac.mkv",
    "vp9_opus.mkv",
    "subs_en.vtt",
)

CELLS: tuple[tuple[str, str, str], ...] = tuple(
    (proto, fixture, artifact)
    for proto, shapes in MATRIX.items()
    for fixture in FIXTURES
    for artifact in shapes
)


def _flag(config: pytest.Config, name: str) -> bool:
    """Read an optional CLI flag even when conftest_d.py is not loaded."""
    return bool(getattr(config.option, name, False))


# ---------------------------------------------------------------------------
# Normalisation and comparison units (no server needed)
# ---------------------------------------------------------------------------

LEGACY_MASTER = """#EXTM3U
#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=2129327,RESOLUTION=640x360,FRAME-RATE=30.000,CODECS="avc1.42c01e,mp4a.40.2"
http://127.0.0.1:54321/local/hls/content/avc_aac.mp4/index-v1-a1.m3u8

#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=154187,RESOLUTION=640x360,CODECS="avc1.42c01e",URI="http://127.0.0.1:54321/local/hls/content/avc_aac.mp4/iframes-v1-a1.m3u8"
"""

V2_MASTER = """#EXTM3U
#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=2129327,RESOLUTION=640x360,FRAME-RATE=30.000,CODECS="avc1.42c01e,mp4a.40.2"
index-v1-a1.m3u8

#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=154187,RESOLUTION=640x360,CODECS="avc1.42c01e",URI="iframes-v1-a1.m3u8"
"""

LEGACY_MEDIA = """#EXTM3U
#EXT-X-TARGETDURATION:4
#EXT-X-VERSION:6
#EXT-X-MAP:URI="http://127.0.0.1:54321/local/hlsfmp4/content/avc_aac.mp4/init-v1-a1.mp4"
#EXTINF:4.000,
http://127.0.0.1:54321/local/hlsfmp4/content/avc_aac.mp4/seg-1-v1-a1.m4s
#EXT-X-ENDLIST
"""

RELATIVE_MEDIA = """#EXTM3U
#EXT-X-TARGETDURATION:4
#EXT-X-VERSION:6
#EXT-X-MAP:URI="init-v1-a1.mp4"
#EXTINF:4.000,
seg-1-v1-a1.m4s
#EXT-X-ENDLIST
"""

ABSOLUTE_MPD = """<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"
     mediaPresentationDuration="PT4S" minBufferTime="PT1S">
  <Period>
    <AdaptationSet id="1">
      <SegmentTemplate timescale="1000"
          media="http://127.0.0.1:54321/local/dash/content/avc_aac.mp4/fragment-$Number$-$RepresentationID$.m4s"
          initialization="http://127.0.0.1:54321/local/dash/content/avc_aac.mp4/init-$RepresentationID$.mp4"
          startNumber="1">
        <SegmentTimeline><S d="4000" r="0"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v1-x3" bandwidth="2001238" mimeType="video/mp4"
          codecs="avc1.42c01e" width="640" height="360"/>
    </AdaptationSet>
  </Period>
</MPD>
"""

RELATIVE_MPD = """<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"
     mediaPresentationDuration="PT4S" minBufferTime="PT1S">
  <Period>
    <AdaptationSet id="1">
      <SegmentTemplate timescale="1000"
          media="fragment-$Number$-$RepresentationID$.m4s"
          initialization="init-$RepresentationID$.mp4"
          startNumber="1">
        <SegmentTimeline><S d="4000" r="0"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v1-x3" bandwidth="2001238" mimeType="video/mp4"
          codecs="avc1.42c01e" width="640" height="360"/>
    </AdaptationSet>
  </Period>
</MPD>
"""


def test_normalise_hls_master_survives_grammar_and_url_style() -> None:
    legacy_url = "http://127.0.0.1:54321/local/hls/content/avc_aac.mp4/master.m3u8"
    v2_url = "http://127.0.0.1:9999/hls/avc_aac.mp4/master.m3u8"

    legacy = baseline.normalize_manifest(LEGACY_MASTER, legacy_url, "master.m3u8")
    modern = baseline.normalize_manifest(V2_MASTER, v2_url, "master.m3u8")

    assert legacy == modern
    assert legacy.count("{item}/") == 2
    assert "127.0.0.1" not in legacy
    assert "/local/" not in legacy
    assert "{item}/index-v1-a1.m3u8" in legacy
    assert "{item}/iframes-v1-a1.m3u8" in legacy


def test_normalise_hls_media_absolute_and_relative_agree() -> None:
    legacy_url = "http://127.0.0.1:54321/local/hlsfmp4/content/avc_aac.mp4/index.m3u8"
    relative_url = "http://127.0.0.1:9999/hlsfmp4/avc_aac.mp4/index.m3u8"

    absolute = baseline.normalize_manifest(LEGACY_MEDIA, legacy_url, "index.m3u8")
    relative = baseline.normalize_manifest(RELATIVE_MEDIA, relative_url, "index.m3u8")

    assert absolute == relative
    assert "{item}/init-v1-a1.mp4" in absolute
    assert "{item}/seg-1-v1-a1.m4s" in absolute


def test_normalise_mpd_absolute_and_relative_agree() -> None:
    legacy_url = "http://127.0.0.1:54321/local/dash/content/avc_aac.mp4/manifest.mpd"
    relative_url = "http://127.0.0.1:9999/dash/avc_aac.mp4/manifest.mpd"

    absolute = baseline.normalize_manifest(ABSOLUTE_MPD, legacy_url, "manifest.mpd")
    relative = baseline.normalize_manifest(RELATIVE_MPD, relative_url, "manifest.mpd")

    assert absolute == relative
    assert "{item}/fragment-$Number$-$RepresentationID$.m4s" in absolute
    assert "{item}/init-$RepresentationID$.mp4" in absolute
    assert "127.0.0.1" not in absolute


def test_normalise_mpd_baseurl_absolute_and_relative_agree() -> None:
    absolute = """<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT0.000S">
  <Period><AdaptationSet contentType="text" mimeType="text/vtt">
    <Representation id="text" bandwidth="0">
      <BaseURL>http://127.0.0.1:54321/local/dash/content/subs_en.vtt/sub-.vtt</BaseURL>
    </Representation>
  </AdaptationSet></Period>
</MPD>"""
    relative = """<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT0.000S">
  <Period><AdaptationSet contentType="text" mimeType="text/vtt">
    <Representation id="text" bandwidth="0">
      <BaseURL>sub-.vtt</BaseURL>
    </Representation>
  </AdaptationSet></Period>
</MPD>"""
    first = baseline.normalize_manifest(
        absolute, "http://127.0.0.1:54321/local/dash/content/subs_en.vtt/manifest.mpd", "manifest.mpd"
    )
    second = baseline.normalize_manifest(
        relative, "http://127.0.0.1:9999/dash/subs_en.vtt/manifest.mpd", "manifest.mpd"
    )
    assert first == second
    assert "{item}/sub-.vtt" in first


def test_normalise_rejects_non_manifest() -> None:
    with pytest.raises(baseline.BaselineError, match="not a manifest"):
        baseline.normalize_manifest("WEBVTT\n", "http://127.0.0.1/a/sub.vtt", "sub.vtt")


def test_cell_mapping_round_trip_and_body_policy() -> None:
    cell = baseline.Cell(
        proto="hls",
        fixture="avc_aac.mp4",
        artifact="master.m3u8",
        status=200,
        content_type="application/vnd.apple.mpegurl",
        content_length=42,
        sha256="a" * 64,
        normalized_sha256="b" * 64,
    )
    assert baseline.Cell.from_mapping(cell.to_mapping()) == cell
    assert cell.key == "hls/avc_aac.mp4/master.m3u8"
    assert baseline.stores_body(200, "master.m3u8")
    assert baseline.stores_body(200, "subs_en.vtt")
    assert not baseline.stores_body(400, "master.m3u8")
    assert not baseline.stores_body(200, "seg-1.ts")
    assert baseline.is_manifest("manifest.mpd")
    assert not baseline.is_manifest("init-v1.mp4")


def test_compare_normalised_ignores_port_but_reports_content(tmp_path: Path) -> None:
    index_path = tmp_path / "regression-legacy.json"
    stored_bodies = tmp_path / "bodies"
    legacy = baseline.LiveResponse(
        proto="hls",
        fixture="avc_aac.mp4",
        artifact="master.m3u8",
        url="http://127.0.0.1:54321/local/hls/content/avc_aac.mp4/master.m3u8",
        status=200,
        content_type="application/vnd.apple.mpegurl",
        body=LEGACY_MASTER.encode(),
    )
    baseline.capture([legacy], index_path, stored_bodies, "legacy")
    recorded = baseline.load(index_path)

    modern = baseline.LiveResponse(
        proto="hls",
        fixture="avc_aac.mp4",
        artifact="master.m3u8",
        url="http://127.0.0.1:9999/hls/avc_aac.mp4/master.m3u8",
        status=200,
        content_type="application/vnd.apple.mpegurl",
        body=V2_MASTER.encode(),
    )
    diffs, differing = baseline.compare(recorded, [modern], raw=False, bodies=stored_bodies)
    assert differing == 0, "\n".join(diffs)

    changed = baseline.LiveResponse(
        proto=modern.proto,
        fixture=modern.fixture,
        artifact=modern.artifact,
        url=modern.url,
        status=modern.status,
        content_type=modern.content_type,
        body=V2_MASTER.replace("BANDWIDTH=2129327", "BANDWIDTH=9999999").encode(),
    )
    diffs, differing = baseline.compare(recorded, [changed], raw=False, bodies=stored_bodies)
    assert differing == 1
    message = "\n".join(diffs)
    assert "normalized_sha256" in message
    assert "curl -i" in message
    assert "BANDWIDTH=9999999" in message

    diffs, differing = baseline.compare(recorded, [changed], raw=True, bodies=stored_bodies)
    assert differing == 1
    raw_message = "\n".join(diffs)
    assert "content_length" in raw_message
    assert "sha256" in raw_message


@pytest.mark.p0
@pytest.mark.timeout(600)
def test_d1_matrix_replay(client: Client, grammar: Grammar, corpus, request: pytest.FixtureRequest) -> None:
    """Every matrix cell matches the committed baseline (or is recorded)."""
    live = [baseline.fetch(client, grammar, *cell) for cell in CELLS]

    index_path = baseline.json_path(baseline.REPO_ROOT, grammar.kind)
    stored_bodies = baseline.bodies_dir(baseline.REPO_ROOT, grammar.kind)

    if _flag(request.config, "capture_baseline"):
        baseline.capture(live, index_path, stored_bodies, grammar.kind)
        print(f"D1 captured {len(live)} cells -> {index_path}", flush=True)
        return

    recorded = baseline.load(index_path)
    diffs, differing = baseline.compare(
        recorded,
        live,
        raw=_flag(request.config, "raw_baseline"),
        bodies=stored_bodies,
    )
    if differing:
        shown = "\n".join(diffs) if diffs else "(no details available)"
        pytest.fail(
            f"{differing} of {len(live)} cells differ from {index_path} "
            f"(at most {baseline.DIFF_BUDGET} shown)\n{shown}\n"
            "If the change is intentional: rerun with --capture-baseline and review the diff. "
            "For a raw manifest comparison: --raw-baseline against the capture's base URL."
        )


def _d2_sample() -> list[tuple[str, str, str]]:
    """A deterministic sample of at least 40 cells with the required coverage."""
    required = [
        # every protocol
        ("hls", "avc_aac.mp4", "master.m3u8"),
        ("hlsfmp4", "avc_aac.mp4", "master.m3u8"),
        ("dash", "avc_aac.mp4", "manifest.mpd"),
        # an MKV in every protocol
        ("hls", "avc_aac.mkv", "master.m3u8"),
        ("hlsfmp4", "avc_aac.mkv", "master.m3u8"),
        ("dash", "avc_aac.mkv", "manifest.mpd"),
        # WebVTT: the playlist/MPD and a subtitle segment
        ("hls", "subs_en.vtt", "index.m3u8"),
        ("hls", "subs_en.vtt", "seg-1.vtt"),
        ("hlsfmp4", "subs_en.vtt", "index.m3u8"),
        ("dash", "subs_en.vtt", "manifest.mpd"),
    ]
    wanted = 48
    spread = [CELLS[index * len(CELLS) // wanted] for index in range(wanted)]
    sample: list[tuple[str, str, str]] = []
    for cell in required + spread:
        if cell not in sample:
            sample.append(cell)
    assert len(sample) >= 40, f"D2 sample has only {len(sample)} cells"
    assert {proto for proto, _, _ in sample} == set(MATRIX), "sample misses a protocol"
    assert any(fixture.endswith(".mkv") for _, fixture, _ in sample), "sample misses an MKV"
    assert any(artifact.endswith(".vtt") for _, _, artifact in sample), "sample misses a WebVTT"
    return sample


def _assert_identical(
    first: list[baseline.LiveResponse],
    other: list[baseline.LiveResponse],
    label: str,
) -> None:
    assert len(first) == len(other)
    for want, got in zip(first, other):
        assert got.status == want.status, (
            f"{want.key}: status changed {want.status} -> {got.status} {label} [{got.curl()}]"
        )
        assert got.content_type == want.content_type, (
            f"{want.key}: content type changed {want.content_type!r} -> {got.content_type!r} "
            f"{label} [{got.curl()}]"
        )
        assert got.body == want.body, (
            f"{want.key}: bytes changed {label} "
            f"(sha256 {want.sha256} -> {got.sha256}) [{got.curl()}]"
        )


@pytest.mark.p0
@pytest.mark.needs_spawn
def test_d2_determinism(vod_server: VodServer, client: Client, grammar: Grammar) -> None:
    """Same URL twice, and after a cold restart, returns identical bytes."""
    sample = _d2_sample()

    first = [baseline.fetch(client, grammar, *cell) for cell in sample]
    second = [baseline.fetch(client, grammar, *cell) for cell in sample]
    _assert_identical(first, second, "on the second request")

    vod_server.restart()
    with Client(vod_server.base_url) as restarted:
        third = [baseline.fetch(restarted, grammar, *cell) for cell in sample]
    _assert_identical(first, third, "after a process restart")


D3_SEED = 20261021


@pytest.mark.p1
@pytest.mark.needs_spawn
def test_d3_sampling_across_restarts(
    vod_server: VodServer, grammar: Grammar, corpus
) -> None:
    """Ten seeded random cells match between two freshly spawned processes."""
    seed = D3_SEED
    sample = random.Random(seed).sample(list(CELLS), 10)
    print(f"D3 seed={seed} cells={sample}", flush=True)

    ready_path = urlsplit(grammar.manifest("hls", "avc_aac.mp4")).path
    servers = [
        VodServer(
            vod_bin=vod_server.binary_path,
            root=vod_server.root,
            ready_path=ready_path,
            ready_timeout=15,
        )
        for _ in range(2)
    ]
    try:
        for server in servers:
            server.start()
        with Client(servers[0].base_url) as first_client, Client(servers[1].base_url) as second_client:
            first_grammar = Grammar(grammar.kind, servers[0].base_url)
            second_grammar = Grammar(grammar.kind, servers[1].base_url)
            first = [baseline.fetch(first_client, first_grammar, *cell) for cell in sample]
            # Different request order exercises a different cache history.
            second = [
                baseline.fetch(second_client, second_grammar, *cell) for cell in reversed(sample)
            ]
    finally:
        for server in servers:
            server.close()

    diffs, differing = baseline.compare_samples(first, second)
    if differing:
        pytest.fail(
            f"{differing} of {len(sample)} cells differ between two fresh processes "
            f"(seed {seed})\n" + "\n".join(diffs)
        )
