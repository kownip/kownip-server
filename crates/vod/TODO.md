# TODO

Older items that have no GitHub issue yet. **Add nothing here:** new work and every bug is an issue in
`kownip/kownip-server`. When you start on an item, file an issue for it and delete the item in the same pull request
(`.agents/notes/git-and-flow.md`). Nothing here is history; `git log` is.

## 1. Failing or unproven gates

- [ ] **Manual checks owed (from merged work, collected 2026-12-10).**
  - MKV open-GOP window lead: the owner checks Night of the Living Dead in Safari by hand. The old `fix/mkv-open-gop-lead`
    worktree stays until the owner says it may go (its `frames.rs` part was taken over; V09 still waits on the check).
  - V-C1, V-P1-1, V-P1-2, V-P1-3, V-P1-4 (first part), V-P2-2 (with V-P2-6): `make -C tests ci` with the Docker reference
    servers, a Linux build, and moss `make check` against the merged branch.
  - V-L1: a real 24 h file, Linux, Postgres.
  - V-L2: the checks of V-P1-4, and a compressed file from a real library in a browser.
  - V-X7: one green `make -C tests ci` on a quiet machine (`test_orphan_holding_stderr_ends_after_wait_delay` has a 2 s limit and
    fails at a load of 50 or more, also before this change); the 4 Safari timeline tests; a Linux build.
  - V-X5: moss built against it; Linux.
  - V-C3: the checks of V-P1-4.

- [ ] **`make ci-server` still needs the nginx containers.** `check-server` runs the same sweep without them and is what
  `make vod-check` uses; VM1 step 1 retires the rest. Gate: `ci-server` is gone or runs with no Docker.
- [ ] **AV1 transcode URLs have no regression test.** The 400 is fixed (4bdf4ec2b). Gate: a router test with an AV1 token, and
  vod-test q cases for AV1.
- [ ] **Postgres index store**: run the contract test with `VOD_TEST_POSTGRES_DSN`
  locally; assess the single mutexed connection against moss's workloads.
- [ ] **Corpus reproducibility**: run `corpus-verify`, `corpus-restore` and
  `make ci` from a fresh worktree.
- **Parity with nginx-vod-module is no longer a goal** (owner, 2026-12-09), for TS or anything else. What is left of that
  change is P1 to P5.
- [ ] **P1. Goldens become vod's own snapshots** (proposal from the 2026-12-09 parity decision). Today
  `tests/goldens/reference/` is captured from nginx (`tests/capture_goldens.sh`) and read by
  `src/hls/golden_tests.rs` and `src/dash/golden_tests.rs`. Re-capture them from vod, keep the frame-level
  form (per frame: dts, pts, size, key flag, payload hash; TS framing, PCR, counters and filler stay
  unchecked), rename to `tests/goldens/vod/`, and allow updates only on purpose: a capture command run
  from vod, with the reason in the commit. `check-goldens` (the reference against its own goldens) leaves
  `ci`. Gate: goldens captured from vod, `make -C tests ci` green with no reference container.
- [ ] **P2. Retire the vod-vs-reference differential as a gate.** `tests/differential/compare_servers.py`,
  `make check-parity`/`record-parity` (`tests/parity/`) and `make scoreboard` become optional and
  informative (run by hand, never in `ci`, never red-or-green for vod), or are deleted. `ci-guard` stops
  requiring the reference containers. Gate: `make -C tests ci` runs without docker.
- [ ] **P3. Fold the two deviation registers.** `tests/differential/allow.json` and `ALLOWED_DEVIATIONS` /
  `TIMING_TOLERANT_INPUTS` in `tests/verifier/verify_goldens.py` excuse differences from nginx; with P1
  there is nothing to excuse. Retire them, and keep the D-numbered reasons (D1, D4, D7, D9/D10, the AC-3
  PES grouping) as a short "why vod differs from nginx" history in `docs/`. Gate: neither file is read by
  any gate.
- [ ] **P4. What replaces parity as the gate** (write each gate first). (a) Frame-level goldens of vod's
  own output (P1). (b) A spec structure check for TS: continuity counters run in order per PID, PCR present
  and rising, PAT/PMT valid, PES headers parse; and for fMP4/WebM the box/EBML grammar check
  (`verify_grammar.py`) on every fixture. (c) Decoder validation: ffmpeg decodes every fixture's output
  with frame accounting (`tests/player/validate_playback.py`), plus `verify_timing.py`. (d) vod-test's
  byte baseline (`test_d_baseline.py`), which already snapshots vod's own output. Gate: `make -C tests ci`
  runs (a)-(c).
- [ ] **P5. Re-scope the parity-shaped items and text.** Item "`make ci-server`
  still needs the nginx containers" (section 1) and section 3 "Missing reference features" were framed as matching nginx: re-word
  each as a vod feature or bug, or drop it. `reference/` stays pinned and read-only as a source to read
  when porting or checking behaviour; nothing runs it in a gate. README, AGENTS.md, `CONTEXT.md`,
  `docs/parity-report.md`, `tests/README.md` and `tests/differential/README.md` lose the parity claims
  (AGENTS.md wording needs the owner's OK). Gate: no doc states parity as a rule.

- [ ] **Port the transcode end-to-end gates to Rust**: the Go `tests/api`
  gates TG2-TG11 and HG11 (real ffmpeg, `check-transcode`, `check-transcode-hw`)
  were deleted with the Go code; they were the only real-ffmpeg end-to-end
  transcode tests. Source at git tag `go-final`. Gate: Rust integration tests
  with the same assertions, run by `make -C tests check-transcode`.

## 2. Known defects

- [ ] **K2 Capability table drift**: a test walks the capability matrix; every
  "ok" cell is served, every refusal refused.
- [ ] **K3 Hooks do not fire for a malformed route.**
- [ ] **Probe empty fields H4, H6**: every MKV track gets the file's duration (`src/mkv/reader.rs`); VP9 is named "vp9" and not
  with its RFC 6381 string (`src/codec/mod.rs`).

## 3. Missing reference features

Each is optional and each needs its gate written first. Neither the Go code nor
the Rust port has them. Do these after sections 1-3.

- [ ] **TTML (`smpte-tt`)**: the reference serves
  `dash/subs_en.vtt/fragment-N-x3.ttml` as 200 `video/mp4`; the port answers 404
  (`crates/vod/src/httpx/server.rs:472`, route `KindDASHTTML`). Gate: cue timing
  from the verifier and byte-identical to the reference (9 rows in
  `SUBTITLE_SHAPES`, `tests/parity/probe_matrix.py`; H2 stops skipping the form).
- [ ] **AES-128 HLS**: key route and TS encryption (`hls/index.rs:28` refuses
  today). Gate: decrypt-and-compare against the reference, which first needs a
  reference container configured with a key.

## 4. Optimization report items (agreed 2026-12-08)

Spec: the section with the same id in `optimizations.md`, or in `optimizations-ext.md` for the `-X` ids (local files). Read
the decision line under its heading first. Each item also gets its entry in `kownip-server/docs/`. Take the items in this order.
"Playback gate": goldens byte-identical, `make -C tests ci`, and moss `make check` when the API that moss uses changes.

**After these items, vod becomes part of moss.** How is decided in a design review first: item **VM1** in `moss/TODO.md`. Until
then vod stays its own repo. Do not add features for stand-alone use.

- [ ] **V-X1 (second part). Retire the Go-emulation layer** (Opus). `gotime` with `localtime`, then `context`, with paired moss
  commits, when the moss worktree is free. Plan: `docs/vod-engine-library.md` and the agent's report. Pin the version string and the
  transcode cache keys with tests first (a wrong zero time would re-index every file). vod's log lines go through `tracing`, like
  moss's own, so `localtime` can go. Gate: the gate of each step in the report; playback gate.
- [ ] **V-S2 (rest). DASH `frameRate` for MKV** comes from the shortest frame (`src/dash/mpd.rs`), not from DefaultDuration
  (Sonnet).
- [ ] **V-S1 (rest). Small findings from V-X5** (Sonnet). `Asset.frame_window` looks unused (`src/httpx/cache.rs`);
  docs/request-flow.md says the iframe playlist returns 404; check that the last audio-only tail segment answers the same on
  a whole load and a Cues load.
- [ ] **V-X2. Use moss's background threads, and pass the request explicitly** (Opus). After V-X1. Waits for the VM1 design in
  `moss/TODO.md` and becomes one of its steps (decided 2026-12-09). Includes V-P2-5 (no
  thread-local) and the second part of V-P1-4 (the loopback server for ffmpeg runs on moss's runtime). Parsers stay
  synchronous. Gate: the cancel and source-failure tests; a viewer that closes in the middle of a read stops the read;
  playback gate.
- [ ] **V-X6. moss stores the MKV indexes** (Opus). One change with the index part of moss M-X2. After V-X1. Waits for the VM1
  design and becomes one of its steps (decided 2026-12-09). Implement `IndexStore`
  on moss's `Db`, delete `database.rs` and vod's own SQLite and Postgres code, use standard compression, and remove the indexes
  of deleted files. Gate: the index store tests on SQLite and Postgres; cold start and seek times before and after; playback
  gate.
- [ ] **V-X4. Send a segment while it is still being built** (Opus). After V-P2-7, paired with moss M-X9. Waits for the VM1 design
  and becomes one of its steps (decided 2026-12-09). For every video that plays
  without conversion, not only Usenet. An error after the first bytes ends the connection. Gate: playback gate; range requests
  still work; time to the first byte before and after.
- [ ] **V-C3 (rest). Copy-protected tracks: moss and kow.** vod refuses protected video and audio (merged). Still to do in moss
  and kow: step 6 of the plan in `optimizations.md` (clear error text, and a new probe for files that moss already probed).
- [ ] **V-C2. Delete the unused parts** (Sonnet). With **V-P3-1** (compiler warnings back on). After V-X1 and V-C4; count the
  77 again first, because earlier items delete some. Gate: clippy with `-D warnings` and no allows for all of vod; playback
  gate.
- [ ] **V-P3-4. Small tidy-ups** (Sonnet). Its `database.rs` point is done by V-X6. Gate: playback gate.
- [ ] **V-P3-3. Split the longest files** (Sonnet). Only three are left: `transcode/session.rs`, `httpx/bodies.rs` and
  `transcode/loopback.rs`. Moves only. Gate: playback gate after each file.
- [ ] **V-P3-2. Remove needless comments** (Sonnet). Last. Gate: `cargo doc --no-deps` has no broken links; a review of every change;
  playback gate.
- [ ] **V-X3. One supervisor for helper programs** (Opus). Waits for the design of VM1, which decides where the shared code
  lives, and becomes one of its steps (decided 2026-12-09). Also after moss M-X1, V-P1-1 and V-P1-2. vod and intro detection both use it. Keep one long-lived thread that starts
  the programs (Linux `PDEATHSIG`). Gate: tests with a program that hangs, one that ignores a stop, one that starts others and
  one that prints a lot; playback gate.
