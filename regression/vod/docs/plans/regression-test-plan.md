# Regression test plan — black-box checks against a running vod

Status: drafted 2026-10-21, not yet reviewed by the owner. Built: all work items below are ticked.
Companion to `perf-test-plan.md` (shares the scaffold, W1 there).

## Progress (tick when a work item lands and is reviewed)

- [x] RW1 scaffold: options, corpus lock check, spawn/attach server, grammar adapter, client (16 smoke tests)
- [x] RW2 strict m3u8 / MPD / MP4-box / ffprobe parsers (126 unit tests with real samples)
- [x] RW3 contract (A) + lifecycle (F): 87 tests; mutation-checked against 9 injected server faults (7 caught, 2 equivalent)
- [x] RW4 manifests (B) + media validity (C): 379 passed + 11 known_gap xfails on both grammars; 7 injected faults all caught
- [x] RW5 byte baseline (D): 672 cells captured from vod c291d1a, compare passes on the post-2b build
- [x] RW6 concurrency / replace (E)
- [x] RW7 fault-injecting proxy selftest: 16 faults (9 §6 + 7 prototype), each caught by a named existing test; transparent run passes on both grammars
- [x] RW10 real-client playback (H): page + Playwright driver + expectation table; H1-H3, H5, H6, H8 green in headless Chrome (3 consecutive runs), H7 green with VLC, H4 skips (no Playwright WebKit build installed). 2026-10-22: table extended with `avc_aac_nocues.mkv` (`plays` for hls.js and dash.js, measured on vod cc9cd8c; H1/H2 green, 28 passed)
- [x] RW8 API-generation tests (G), as vod stages land. Green on vod cc9cd8c under `--grammar v2` (G1-G5; the module skips under legacy by design)
- [x] RW9 docs: README.md rewritten (purpose, layout, setup, options, markers, groups A-H, reading a failure, adding a test, baseline recapture, attach mode, selftest). Short documented commands re-run on 2026-10-22

## 0. Goal, and what this suite is not

**Goal.** After any change to `vod` (the library refactor stages 2a-8, new codecs,
cache work), answer: *do the major functions still work, over a real socket, against a
real process?* A change that breaks playback, framing, status codes, or byte output must
turn a test red here.

**Not this suite's job** (the server repo already has them; do not duplicate):
- in-process snapshot net: `vod/snapshot_test.go` (672 cells, `testdata/snapshots/`),
  `replace_test.go`, unit/fuzz tests, the Phase I tests from `vod/docs/plans/test-plan.md` §6;
- library-API behaviour (`Probe`, `CanServe`, `Capabilities`, `Source`): covered by the
  consumer test module in the server repo (stage 8), because they are Go calls, not HTTP;
- parity with the nginx reference (retired), and performance (`perf/`).

**What only a black-box suite can see:** real HTTP framing (keep-alive, HEAD, Range,
aborted clients), process lifecycle (cold restart, SIGTERM, bad flags), behaviour of the
shipped binary rather than a test-constructed handler, and whether the bytes actually
*decode* in an independent tool (ffprobe/ffmpeg).

## 1. Principles

- HTTP only. A target is a base URL (plus, optionally, a way to spawn/restart it).
  Never import vod internals.
- **Assert properties first, bytes second.** Property tests (status, headers, parse-ability,
  decode, durations, frame counts) survive intentional changes; byte baselines catch
  everything else but need a review step when they legitimately change.
- **Grammar-agnostic.** Stage 2b changes `/local/<proto>/content/<file>/<artifact>` to
  `/<proto>/<id>/<artifact>`, and stage 6 turns absolute manifest URLs into relative ones.
  Tests build URLs through one adapter (`--grammar legacy|v2`) and always resolve manifest
  URLs with `urljoin` against the manifest's own URL. No test hard-codes a host or prefix.
- Every comparison states what it proves. A test that cannot fail is worse than none:
  the suite is validated by a fault-injecting proxy (section 6).
- stdlib parsers for m3u8/MPD/MP4 boxes, written strictly; no m3u8/dash libraries (they
  are lenient, and leniency hides regressions). `ffprobe`/`ffmpeg` are the independent
  oracle for media validity.

## 2. Inputs

- **Target:** `--base-url http://127.0.0.1:8080` (default: spawn vod from `--vod-src`
  on a free port, root = corpus; `--no-spawn` for an already-running server or container).
- **Corpus:** `--corpus DIR` pointing at `vod/tests/corpus/files` (16 files: MP4 incl. awkward
  cases negcts/allkey/vfr/2audio/ac3/hevc/vp9, MOV, 4 MKV, one WebVTT). Verified against
  its `files.sha256` before any test runs; a missing or changed file fails loudly (a skipped
  safety net is not a safety net). Own generator in this repo is a later work item.
- **Baseline:** `baselines/regression-<grammar>.json`, captured with `--capture-baseline`
  from a build the owner declares good; committed; diff-reviewed.

## 3. Test list

IDs are pytest IDs. Priority: P0 must pass for every change (target < 2 min total),
P1 per stage, P2 nightly/manual.

### A. HTTP contract (a few representative files; corpus-independent logic)

| ID | Pri | Test | Asserts |
|---|---|---|---|
| A1 | P0 | Content types | master/manifest/media playlists, init, segments, vtt: `Content-Type` per artifact kind (values captured at baseline, then exact) |
| A2 | P0 | HEAD parity | HEAD returns the same status and headers as GET, empty body, `Content-Length` equals the GET body length |
| A3 | P0 | Range | `bytes=a-b`, `a-`, `-n` on segments and manifests: 206, exact `Content-Range`, bytes equal the slice of the full body fetched in the same run; `416` with `bytes */len` past EOF |
| A4 | P0 | Conditional | `If-None-Match` current ETag -> 304 empty; bogus -> 200; `If-Range` match -> 206, stale -> 200 full |
| A5 | P0 | Framing | `Content-Length` equals bytes actually received for every non-HEAD 2xx; no truncated bodies; 20 requests on one keep-alive connection all correct |
| A6 | P0 | Methods | POST/PUT/DELETE/PATCH -> 405; OPTIONS documented; only GET/HEAD serve |
| A7 | P0 | Traversal and bad paths | `../`, `%2e%2e`, `%2f`, `//`, backslash, NUL, 5000-char name, unknown file, directory name -> 404 or 400 as baselined; the response body never contains file content (`root:`) |
| A8 | P0 | Grammar errors | `seg-0-*` -> 400; unknown extension -> 400; `-v9`/`-a9` nonexistent track -> 404; baselined per shape |
| A9 | P0 | Survives abuse | after a battery of A6-A8 requests plus aborted connections, a normal request still returns 200 and the process is alive |
| A10 | P1 | Headers pinned | CORS `Access-Control-Allow-Origin: *` on 2xx/206/304, no `Cache-Control`/`Expires` (current behaviour; fails loudly if it changes, owner decides) |

### B. Manifest structure (strict parse, then crawl every URL)

| ID | Pri | Test | Asserts |
|---|---|---|---|
| B1 | P0 | HLS master | `#EXTM3U` first line; each `STREAM-INF` has BANDWIDTH, CODECS (RFC 6381 shape), RESOLUTION for video; every URI resolves (urljoin) to 200 |
| B2 | P0 | HLS media playlist | `TARGETDURATION` >= every `EXTINF` rounded up; segment count x duration within one segment of source duration; `ENDLIST` present; fMP4 has `EXT-X-MAP` that resolves; media sequence consistent |
| B3 | P0 | DASH MPD | well-formed XML; `type=static`; `mediaPresentationDuration` within tolerance of ffprobe duration; each Representation has codecs/bandwidth/width/height (video) or audioSamplingRate (audio); `SegmentTemplate` expands to the right count |
| B4 | P0 | Crawl | fetch every URL a player would (init + all segments, all renditions): all 200, non-empty, `Content-Length` correct |
| B5 | P1 | Multi-audio | `avc_aac_2audio.mp4`: both audio renditions listed, each media playlist/representation resolves, languages distinct |
| B6 | P1 | Subtitles | `subs_en.vtt`: playlist/MPD references resolve; every `.vtt` segment starts `WEBVTT`; HLS segments carry `X-TIMESTAMP-MAP`; cue times monotonic |
| B7 | P1 | I-frame playlist | `iframes.m3u8` valid, `BYTERANGE`/entries resolve, count matches keyframes in ffprobe within tolerance |
| B8 | P1 | Track selection | `index-v1`, `index-a1`, `index-v1-a1`, `manifest-v1.mpd`, `manifest-a1.mpd` list exactly the selected tracks |

### C. Media validity (independent decode)

| ID | Pri | Test | Asserts |
|---|---|---|---|
| C1 | P0 | Segments parse | every init + segment (fMP4) / TS segment passes `ffprobe` with the expected codec, no errors |
| C2 | P0 | Whole-stream decode | `ffmpeg -i <master or mpd> -c copy -f null -` exits 0 with no decode errors; decoding also succeeds (`-f null` without `-c copy`) for the first 5 s |
| C3 | P0 | Duration | served total duration within one segment of the source's ffprobe duration, per file and protocol |
| C4 | P0 | Packet fidelity | packet counts per stream and keyframe count of the served stream equal the source's (audio within the encoder-priming allowance); presentation timestamps contiguous across segment boundaries (no gap > 1 frame, no overlap beyond the known first-sample cts offset) |
| C5 | P1 | Codec x protocol table | for each fixture x {hls, hlsfmp4, dash}: served (200) or refused (400/404) exactly as the baseline table says; this is the black-box twin of `CanServe` |
| C6 | P1 | MKV inputs | `avc_aac.mkv`, `_nocues`, `avc_flac`, `vp9_opus.mkv` serve and pass C1-C4 |
| C7 | P1 | Container variety | `bunny_qt.mov` (QuickTime), `tiny_3s.mp4` (shorter than one segment), `avc_aac_negcts`, `avc_aac_vfr`, `avc_aac_allkey` pass C1-C4 |

### D. Byte baseline (change detector)

| ID | Pri | Test | Asserts |
|---|---|---|---|
| D1 | P0 | Matrix replay | 16 fixtures x 42 shapes (same list as `snapshot_test.go`): status, content type, length, sha256 equal `baselines/regression-<grammar>.json`; text bodies stored so a diff is readable. Manifests compared in normalised form (URLs resolved against the manifest URL, host stripped) so absolute -> relative is not noise; a flag compares raw |
| D2 | P0 | Determinism | the same URL twice, and after a cold restart of the process, returns identical bytes (needs spawn) |
| D3 | P1 | Sampling across restarts | 10 random cells compared between two fresh processes with different cache sizes/ordering |

### E. Behaviour under concurrency and change

| ID | Pri | Test | Asserts |
|---|---|---|---|
| E1 | P0 | Parallel identical | 50 concurrent requests for one cold manifest/segment: all identical bytes, all 200 |
| E2 | P1 | Cache pressure | serve >64 distinct files (corpus copies/hardlinks under distinct names) interleaved with repeated hot files; every response correct (eviction never corrupts or mixes) |
| E3 | P1 | Replace under load | atomically swap file A for B while 20 clients fetch segments in a loop; classify each response as A, B, or hybrid by whole-body sha against precomputed A/B segments. Today `known gap` (xfail strict=False, documented); after stage 3 hybrids must be 0 |
| E4 | P1 | Deleted/unreadable source | remove or `chmod 000` a file mid-run: clean 4xx/5xx, no hang, no panic, process alive, other files unaffected |
| E5 | P1 | Client aborts | 200 connections opened and dropped mid-body: no crash, FD count returns to baseline |
| E6 | P2 | Soak | 5 min of mixed playback-like traffic at 20 viewers: zero non-2xx, flat RSS |

### F. Process lifecycle (spawn mode only)

| ID | Pri | Test | Asserts |
|---|---|---|---|
| F1 | P1 | Bad startup | missing root, root is a file, port in use: non-zero exit, message on stderr, no listener |
| F3 | P1 | Defaults safe | only the content port listens; `/` and the content directory listing are 404 |

### G. API-generation tests (skipped until the feature exists; detected, not configured)

| ID | Pri | Test | Asserts |
|---|---|---|---|
| G1 | P0 after 2b | New grammar | `/<proto>/<id>/<artifact>` works for the corpus; old `/local/.../content/...` is 404 unless the shim is enabled |
| G2 | P0 after 6 | Relative manifests | no `http://`/`https://` in any manifest; crawl succeeds when the client reaches the server under a different Host and under a path prefix mounted by a front proxy (the suite ships a tiny prefix-stripping proxy) |
| G3 | P0 after 6 | Auth | with the test server in token mode: missing/invalid token -> 401/403 for manifest, segment, Range and HEAD alike; valid token passes; error bodies carry no token or storage URL |
| G4 | P1 after 2a | IDs | UUID IDs (lower-case), percent-encoded IDs, upper-case spelling is a distinct item (404), empty ID 404 |
| G5 | P1 after 8 | Mount anywhere | handler behind `StripPrefix("/video")`: playlists crawl cleanly |

G3 and G5 need a purpose-built test server (the consumer module in the server repo builds
one); vod-test consumes its binary via `--base-url` plus `--auth-token`.

### H. Real-client playback (P1; browsers and players, not just parsers)

ffmpeg proves bytes decode; only a real player enforces MSE rules, the segment
timeline, codec strings, CORS and byte-range behaviour. Driven from a tiny static test
page served by the harness (pinned local copies of hls.js and dash.js, no CDN) on a
different origin than vod, so cross-origin behaviour is exercised too.

| ID | Pri | Test | Asserts |
|---|---|---|---|
| H1 | P1 | Chrome + hls.js | for each HLS fixture the target should play: `currentTime` advances >= 5 s, no `error` event, buffered ranges contiguous, `readyState` >= 3 |
| H2 | P1 | Chrome + dash.js | same for MPD (fMP4 and WebM where served) |
| H3 | P1 | Seek | after start, seek to 50% and 90%; playback resumes within a timeout; no gap > 1 frame at the seek target |
| H4 | P1 | Safari native HLS | `<video src=master.m3u8>` plays on Safari (via `safaridriver`, or Playwright WebKit if it matches Safari's HLS behaviour; check first) |
| H5 | P1 | Track switching | multi-audio fixture: select the second audio track in the player, audio continues, no stall |
| H6 | P1 | Subtitles | `subs_en.vtt` / a text track: cues appear at the right times in the browser's `TextTrack` |
| H7 | P2 | VLC | `vlc --intf dummy` plays the master for N s and exits cleanly (second independent demuxer) |
| H8 | P1 | CORS in a browser | page on origin A fetches manifest and segments from vod on origin B with no CORS error |

Expectations are per client: a table of fixture x client -> {plays, refuses} (e.g. HEVC,
AC-3, FLAC and Opus depend on the browser build and hardware), so "does not play in this
browser" is baselined, not a failure; a change in the table is. Use installed Chrome
(Playwright `channel="chrome"`): Playwright's bundled Chromium lacks H.264/AAC (to verify
on this machine). Player tests are timing-sensitive: generous timeouts, one retry, and
they stay out of the P0 gate.

## 4. Layout

```
regression/
  conftest.py          options, markers, target fixture (spawn/attach), corpus lock check
  harness/             grammar.py (URL adapter), client.py (sync httpx), m3u8.py, mpd.py,
                       mp4box.py, ffprobe.py, baseline.py (capture/compare/normalise)
  test_a_contract.py   test_b_manifests.py   test_c_media.py
  test_d_baseline.py   test_e_concurrency.py test_f_lifecycle.py   test_g_generation.py
  test_h_players.py    player/ (test page, pinned hls.js/dash.js, Playwright driver)
  selftest/            fault-injecting proxy + tests that the suite catches each fault
baselines/             regression-legacy.json, regression-v2.json (committed)
```

Markers: `regression`, `p0/p1/p2`, `needs_spawn`, `needs_ffmpeg`, `needs_browser`, `known_gap`.
Run: `uv run pytest regression -m "p0"`; a failure prints the URL, the expectation and a
`curl` line to reproduce.

## 5. Baseline policy

Captured once per grammar from a build the owner marks good, stored with the vod git
describe and corpus hash. A red D1 shows a readable diff (status/type/length/sha plus the
text body). Intentional change (e.g. stage 6 relative URLs) = reviewed diff, recapture in
the same change. Property tests (A-C, E) are never recaptured; if one must change, the
change is a decision recorded in the commit.

## 6. Proving the tests can fail (suite self-test)

`selftest/` runs a small reverse proxy in front of a real vod and injects faults; the
suite must go red for each: drop `Content-Length`; truncate a body by 1 byte; shift a
`Content-Range` by 1; return 200 for a 416; swap two segments; flip one byte in a TS
payload; rewrite a manifest URL to a dead path; delay then drop a connection; return a
hybrid (first half of A, second half of B). Each fault maps to named tests; a fault no
test catches is a hole to fix before the suite is trusted.

## 7. Work items

| ID | Item | Acceptance |
|---|---|---|
| RW1 | Scaffold (shared with perf W1): `pyproject.toml` (uv, Python >= 3.11, pytest, httpx), conftest options, markers, corpus lock check, spawn/attach target fixture | `uv run pytest regression --collect-only` works; spawn builds and stops vod; a missing corpus file fails |
| RW2 | Harness: grammar adapter, client, strict m3u8/MPD/MP4-box parsers, ffprobe wrapper, with unit tests against hand-written good/bad inputs | parsers reject malformed inputs they must reject |
| RW3 | A (contract) + F (lifecycle) | green against current `vod`; each test fails under the matching selftest fault |
| RW4 | B (manifests) + C (media) | green on the whole corpus; C4 numbers explained for the awkward fixtures |
| RW5 | D (baseline) capture/compare/normalise | capture twice = identical file; a one-byte server change is reported readably |
| RW6 | E (concurrency/replace) | E3 reports hybrids today as a documented known gap; E2/E5 stable over 5 runs |
| RW7 | Selftest proxy and fault list | every fault in section 6 caught by at least one named test |
| RW8 | G (generation tests), added as stages 2a-8 land | skipped cleanly before, green after |
| RW10 | Real-client playback (group H): test page, Playwright (Python, in `uv`) driver, client expectation tables, Chrome first then Safari | H1-H3 and H8 green on Chrome for the baseline fixtures; table recorded; a corrupted segment from the selftest proxy makes H1 fail |
| RW9 | Docs: run guide, how to read a failure, how to recapture | a fresh clone reproduces a P0 run |

Order: RW1 -> RW2 -> (RW3, RW4, RW5 in parallel) -> RW6, RW7, RW10 -> RW9; RW8 per stage.

## 8. Known limits

- ffmpeg is the decode oracle; ffmpeg being lenient can accept a stream a strict player
  rejects. Mitigation: B and C4 check structure and timestamps explicitly, not just exit codes.
- Browser/player results depend on the installed browser versions and hardware codecs;
  the expectation tables carry the browser version they were recorded with.
- Loopback only: no network faults, no TLS (the suite notes that `X-Forwarded-Proto` is
  ignored by design).
- Corpus is the server repo's 12 s fixtures; long-file behaviour (multi-hour tables, many
  segments) is perf/soak territory.
- E3/E5 hybrid and leak detection are statistical: a pass is "none seen in N runs".

## 9. Open questions for the owner

1. Corpus: depend on `vod/tests/corpus/files` for now (recommended), or generate our own
   from ffmpeg in this repo first?
2. Target: spawn the local binary by default (recommended, needed for D2/F), with container
   targets added by perf W3 later?
3. Python test deps: `httpx` only (recommended) for the HTTP tests, no `m3u8`/`mpegdash` libraries; `playwright` added only for group H?
4. Should P0 be a CI gate (every commit) or a manual pre-merge command for now?
