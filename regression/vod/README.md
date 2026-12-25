# vod regression suite

Black-box regression suite for the `vod` engine (`crates/vod` of kownip-server).

It talks to a real server over HTTP, never imports server internals, and checks
what a player or an operator can see: status codes and headers, manifest
structure, media validity through ffprobe/ffmpeg, byte-for-byte output,
process lifecycle, the URL grammar, and playback in a real browser. A change
that breaks playback, framing, routing or byte output turns a test red here.

Deliberately not here (they stay in the `vod` crate):

- the in-process snapshot net (`snapshot_test.go`, `testdata/snapshots/`),
  unit/fuzz tests and the library-API tests (the consumer module);
- parity with the retired nginx reference, and performance
  (`docs/plans/perf-test-plan.md` is still a plan).

The design and the full test list are in
[`docs/plans/regression-test-plan.md`](docs/plans/regression-test-plan.md).

## Setup

Requirements:

- Python >= 3.11 and [`uv`](https://docs.astral.sh/uv/);
- a Rust toolchain (spawn mode builds `vod-test-server` in the vod tree);
- `ffmpeg`/`ffprobe` on `PATH` for groups C and H (their tests skip otherwise);
- an installed Google Chrome for group H (the driver uses Playwright
  `channel="chrome"`; Playwright's bundled Chromium has no H.264/AAC);
- `vlc` on `PATH` only for H7 (skips otherwise).

```sh
uv sync                   # pytest, pytest-timeout, httpx
uv sync --extra browser   # + playwright, for group H (without it those tests skip)
```

The corpus is the `vod` crate's `tests/corpus/files`. Its `files.sha256` lock is
verified before any test; a missing, changed or unlocked file is a hard error.

The suite assumes nothing about where it is. Tell it where the engine is with
`--vod-src` (the folder of the vod crate), and if needed `--vod-bin` (a built
server) and `--corpus`.

## Quick start

The whole gate, from the kownip-server root (it restores the corpus, installs the
dependencies and builds the server):

```sh
make vod-check
```

From this folder, in a kownip-server checkout:

```sh
uv run pytest regression -m p0 --grammar v2 --vod-src ../../crates/vod
```

Group H (real Chrome; ~2 minutes):

```sh
uv run pytest regression/test_h_playback.py -q --grammar v2 --vod-src ../../crates/vod
```

One test, with the URL and `curl` line in any failure:

```sh
uv run pytest \
  'regression/test_b_manifests.py::test_b1_hls_master[avc_aac.mp4-hls]' -q \
  --grammar v2 --vod-src ../../crates/vod
```

`make setup`, `make collect`, and `make p0` / `make test` with `VOD_SRC=...`,
wrap the common commands.

## Options

| Option | Default | Meaning |
|---|---|---|
| `--vod-src DIR` | - | source tree to build the vod binary from |
| `--vod-bin PATH` | - | use a prebuilt binary instead of building (process control stays on) |
| `--base-url URL` | - | attach to a running vod; implies no process control |
| `--no-spawn` | off | never start vod; requires `--base-url` |
| `--corpus DIR` | `<vod-src>/tests/corpus/files` | content root; the matching `<dir>.sha256` lock must verify |
| `--ffmpeg PATH` | `ffmpeg` on `PATH` | ffmpeg that group Q/HT start vod with (`-ffmpeg`) |
| `--safari` | off | group R also drives this machine's Safari; never set it on a machine somebody is using |
| `--grammar {legacy,v2}` | `legacy` | URL shape the target understands: `/local/<proto>/content/<id>/<artifact>` or `/<proto>/<id>/<artifact>` |
| `--capture-baseline` | off | rewrite `baselines/regression-<grammar>.json` and its bodies (group D) |
| `--raw-baseline` | off | compare raw manifest bytes instead of normalised ones; the target must use the capture's base URL |

`--capture-baseline` and `--raw-baseline` are declared in
`regression/conftest_d.py`, which `regression/conftest.py` loads as a plugin.

Per-test timeout is 120 s (`pytest-timeout`), and `-ra` is on by default
(pyproject). A corpus mismatch, a spawn/build failure and a missing baseline
are errors, never skips.

## Markers

| Marker | Effect |
|---|---|
| `regression` | every regression test (the suite is also selected by path) |
| `p0` | gate for every change (508 of 824 tests at this commit; target < 2 min) |
| `p1` | per stage / pre-merge |
| `p2` | nightly / manual (H4/H7, soak) |
| `needs_spawn` | skipped automatically in attach mode (`--base-url`) |
| `needs_ffmpeg` | skipped automatically when `ffprobe` is not on `PATH` |
| `slow` | a minute or more (transcode idle reap, pause/resume, long browser playback); run last, one at a time |
| `needs_browser` | group H; skipped cleanly when Playwright or Chrome is unavailable |
| `browser` | group H only (real-client playback) |
| `known_gap` | documents a server defect: `xfail(strict=True)` with a reason, so a fix flips it to a failure until the mark is removed |

## Test groups

| Group | File | Priority | What it guards |
|---|---|---|---|
| A | `test_a_contract.py` | P0 (A10 P1) | HTTP contract over a real socket: content types, HEAD parity, Range/416, conditionals, framing and keep-alive, methods, traversal/bad paths, grammar errors, survives abuse, pinned CORS headers |
| B | `test_b_manifests.py` | P0 (B5-B8 P1) | strict m3u8/MPD parse, every referenced URL crawls 200, target duration, MPD fields/timeline, multi-audio, subtitles, iframe playlists, track selection |
| C | `test_c_media.py` | P0 (C5-C7 P1) | reassemble init+segments and probe them: decode, duration, packet/keyframe counts, segment timeline, codec x protocol table, MKV/MOV/awkward fixtures |
| D | `test_d_baseline.py` | P0 (D3 P1) | 672-cell fixture x shape byte baseline, plus determinism across requests and cold restarts |
| E | `test_e_concurrency.py` | P0 (E2-E6 P1/P2) | 50 concurrent identical requests, cache pressure, atomic replace under load, deleted/unreadable source, aborted clients |
| F | `test_f_lifecycle.py` | P1 `needs_spawn` | bad startup, defaults (one listener, no directory listing) |
| G | `test_g_generation.py` | P0 (G1-G3), P1 (G4-G5), v2 only | new URL grammar on the shipped binary, relative manifests under a foreign Host and a prefix-stripping proxy, bearer authorizer, exact/percent-encoded IDs, mount anywhere |
| Q | `test_q_transcode.py` | P0 (Q1-Q6), P1 `needs_spawn` | on-the-fly transcoding (`-ffmpeg`): off by default, 400/404 token rules, master geometry and codecs, media validity, remux unchanged, cold seek, WebVTT, PGS burn-in, shared runs, cap, failure memo, auth, startup/storage, token scrubbing, idle reap, pause/resume |
| H | `test_h_playback.py` | P1 `browser` | Chrome+hls.js and Chrome+dash.js playback, seek, WebKit/native HLS (H4), audio-track switch, subtitles, VLC (H7), cross-origin CORS; HT1-HT6: hls.js plays the transcode |

Also in the tree:

- `test_harness_smoke.py` (P0): the harness itself -- grammar URLs, HTTP client,
  corpus lock, spawn/stop/restart;
- `unit/` (no server, ~0.1 s): strict parser tests against hand-written and real
  samples. The few tests that compare against the corpus skip without
  `--corpus` or `--vod-src`;
- `selftest/` (P1): proof that the suite can fail (see below).

## Layout

```
regression/
  conftest.py          options, markers, corpus lock, spawned/attached target
  conftest_d.py        group D options (loaded as a pytest plugin)
  harness/             grammar.py (URL adapter), client.py (httpx), crawl.py,
                       m3u8.py, mpd.py, mp4box.py (strict parsers), ffprobe.py,
                       media.py (media oracle), baseline.py, corpus.py,
                       server.py (spawn/attach), contract.py (raw sockets,
                       VodProcess), prefixproxy.py, browser_host.py
  unit/                parser tests + data/ (no server)
  selftest/            proxy.py (fault-injecting reverse proxy) + test_selftest.py
  browser/             page.html, driver.py (Playwright), expectations.json,
                       vendor/ (pinned hls.js 1.7.3 and dash.js 5.2.1, no CDN)
  test_a_contract.py … test_h_playback.py, test_harness_smoke.py
baselines/             regression-<grammar>.json + bodies/ (committed)
docs/plans/            regression-test-plan.md, perf-test-plan.md
```

## How to read a failure

- Every assertion message carries the URL(s), the expected and actual values,
  and usually a `curl -i ...` line that reproduces the request. Start there.
- `--tb=short` and `-x` keep a run readable. The default `-ra` prints skips,
  xfails and the short summary at the end.
- A group-D failure prints a readable diff: status/content-type/length/sha
  changes, plus a unified diff of the normalised manifest. If the change was
  intentional, recapture the baseline in the same change (below).
- A spawn failure includes the build output and the vod stderr log; a corpus
  problem names every missing/changed/unlocked file.
- A group-H failure prints the driver's result dict: `played`, `advance`,
  `readyState`, buffered ranges, every player error event, the measured
  `audioDecodedBytes`/`videoDecodedBytes`, and the attempt log (one retry).
  "refuses" in the expectation table is baselined; a *change* is the failure.
- In attach mode, `needs_spawn` tests are skipped by design: the suite cannot
  restart or inspect a process it does not own.

## How to add a test

1. Pick the group file that owns the question, and reuse its fixtures:
   `client` (HTTP), `grammar` (URLs), `corpus` (verified fixtures),
   `vod_server` (base URL + process control), `crawls` (group B cache).
2. Never hard-code a host, port or route prefix. Build URLs through
   `grammar.manifest(proto, fixture)` / `grammar.url(proto, fixture, artifact)`
   and resolve manifest literals with `urljoin` against the manifest URL.
   `regression.harness.crawl.crawl()` follows every rendition, init and segment.
3. Assert properties first, bytes second. Use the strict parsers and the
   ffprobe/ffmpeg oracle; derive expectations from the source fixture rather
   than writing numbers down.
4. Mark it (`p0`/`p1`/`p2`, plus `needs_spawn`/`needs_ffmpeg`/`needs_browser`)
   and say in the docstring which mutation makes it red. A test that cannot
   fail is worse than none.
5. A new fixture also means: update `MATRIX` in `test_b_manifests.py` (the
   served/refused table), the corpus lock in the vod crate, and, if it changes
   what clients play, `regression/browser/expectations.json` and group D's
   fixture x shape list (recapture the baseline deliberately).

```python
import pytest

from regression.harness.crawl import crawl

pytestmark = [pytest.mark.regression, pytest.mark.p1]


def test_b9_every_variant_crawls(client, grammar):
    response = client.get(grammar.manifest("hls", "avc_aac.mp4"))
    assert response.status == 200, response.curl()
    crawled = crawl(client, response.url)
    assert not crawled.failures(), "\n".join(crawled.failures())
```

## Baselines (group D)

Captured once per grammar from a build the owner declares good, then committed.
A capture is deterministic: running it twice against the same target produces
identical files.

```sh
uv run pytest regression/test_d_baseline.py -q --capture-baseline \
  --grammar v2 \
  --vod-src /path/to/vod \
  --corpus /path/to/vod/tests/corpus/files
git diff --stat baselines/   # review this diff like code
```

Policy:

- an intentional change = a reviewed baseline diff, recaptured in the same
  change (commit the recapture with the server change);
- a baseline diff nobody asked for is a regression; do not "fix" it by
  recapturing;
- property tests (groups A-C, E) are never recaptured -- if one must change,
  that is a decision recorded in the commit;
- manifests are compared normalised by default (URLs resolved against the
  manifest URL), so grammar and relative-vs-absolute changes are not noise;
  `--raw-baseline` compares raw bytes and needs the same base URL as the
  capture.

## Running against a vod you already have

Attach mode works with a local process, a container or a remote host:

```sh
cd /path/to/vod        # the vod crate
make test-server
../../target/release/vod-test-server -root tests/corpus/files -listen 127.0.0.1:8080

cd /path/to/this/suite
uv run pytest regression -q \
  --base-url http://127.0.0.1:8080 --no-spawn \
  --grammar v2 \
  --corpus /path/to/vod/tests/corpus/files
```

`--grammar` must match the build: current vod serves the v2 grammar
natively and also accepts the legacy `/local/<proto>/content/...` shim, so
either value works there. Tests marked `needs_spawn` are skipped in attach
mode; everything else runs unchanged. To keep process control but skip the
build, pass `--vod-bin /tmp/vod`.

## The selftest (proving the suite can fail)

`regression/selftest/` puts a fault-injecting reverse proxy in front of a real
vod and requires named, existing suite tests to go red. First a transparent
run of the same nodes must be green, so a red result is attributable to the
fault, not to the proxy.

```sh
uv run pytest regression/selftest -q \
  --grammar v2 \
  --vod-src /path/to/vod \
  --corpus /path/to/vod/tests/corpus/files
```

It is slow (each fault is a child pytest run against its own proxy). It proves:

- transparency: status, headers (including unknown ones), HEAD, Range,
  conditional requests and streamed bodies pass through unchanged;
- 17 faults from plan §6 and the prototypes each turn their named test red:
  `drop_content_length`, `truncate_body`, `shift_content_range`,
  `status_200_for_416`, `swap_segments`, `flip_ts_payload`,
  `rewrite_manifest_url`, `delay_then_drop`, `hybrid_body`,
  `drop_last_segment`, `mpd_duration`, `strip_codecs`, `no_endlist`,
  `corrupt_ts`, `truncate_segment`, `swap_init`, `drop_audio_rendition`;
- group H catches what parsers can miss: a corrupt TS segment, an fMP4 init
  swapped for HEVC, a dropped audio rendition (plays but silent), and a wrong
  bearer token.

Reproduce one fault by hand:

```sh
python -m regression.selftest.proxy --upstream http://127.0.0.1:8080 \
  --fault corrupt_ts --listen 127.0.0.1:8090
uv run pytest regression/test_c_media.py -q --grammar v2 \
  --base-url http://127.0.0.1:8090 --no-spawn \
  --corpus /path/to/vod/tests/corpus/files
```

## Limits

- ffmpeg is the decode oracle and is more lenient than a browser; group B/C4
  assert structure and timestamps explicitly, and group H adds a real player.
- Browser results depend on the installed Chrome and its hardware decoders.
  `regression/browser/expectations.json` records the browser build it was
  measured on; a browser upgrade means a deliberate re-measure.
- Loopback only: no network faults, no TLS.
- The corpus fixtures are short (~12 s); long-file and soak behaviour is
  performance-test territory.
- E1 (50 concurrent identical large segments) can exhaust macOS loopback
  socket buffers under load; it is green when run on its own.
