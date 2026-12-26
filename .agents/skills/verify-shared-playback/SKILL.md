---
name: verify-shared-playback
description: "Formally verify what several clients that watch the same video at the same time share, with TLA+ and /statechart: ffmpeg runs, the transcode segment cache, encoder pins, the metadata load, and the stream pool of an on-demand (Usenet) file. Covers transcoding, remux and direct play. Use before finishing any change to crates/vod/src/transcode/{session,store}.rs, Engine::flight in crates/vod/src/httpx/engine.rs, or crates/vodengine/src/storage/stream.rs."
---

# Verify shared playback

Viewers of one video share almost everything below their HTTP request. That makes a second viewer cheap, and it means one viewer's failure, seek or disconnect can reach the others. These models check that it does not.

**Sync commit:** `78b7902b`, plus the changes that were committed together with this skill. `SharedTranscode` is compared up to `a1002741`, plus the change that lets a viewer stop (`release` and `leave`) the one that ends the run a seek leaves (`move_locked`), and the one that lets the run for an init make the next segment (`init`). The use of the machine that a run counts (`Turn`, `lap`) decides only what its time says about the cost, so it is no step of the model. `expected_speed` only tells selection what a conversion would cost and changes no state, so it is no step either. At the first use after that commit, replace the hash here with it.

## When this applies

```sh
git diff --name-only <sync commit>..HEAD; git status --short
```

If a file of the coverage record is listed, follow this skill before you call the change done. A change to a listed file that touches none of the listed functions needs no new run; say so.

## How the parts share

1. A request opens the file through `Engine::flight`: one load per file, and one open `File` for all clients.
2. An on-demand file reads through one `BlockingReader`: at most `POOL_STREAMS` streams for all clients, then the shared memory of decoded articles, then the providers.
3. Direct play and remux read that `File` for each request. ffmpeg reads it through the loopback server.
4. Transcoding adds `session::Manager`: viewers at one position share one ffmpeg run, and all runs write to one segment cache.

## Coverage record

Models are in `docs/tla/<Model>.tla` with `<Model>.cfg`.

| Model | Code | States |
| --- | --- | --- |
| `SharedTranscode` | `crates/vod/src/transcode/session.rs`: `segment`, `plan_locked`, `start_locked`, `reaching_locked`, `launch`, `abandon`, `await_segment`, `segment_upload`, `store_segment`, `segment_done_locked`, `stop_locked`, `pause_locked` and `resume_locked` (the pause of a run that a seek leaves), `release` and `leave` (a viewer stops), `move_locked` and `RunUse` (a viewer moves to another run), `init`, `init_plan_locked`, `await_init`, `init_upload` and `only_made_init` (the init segment, with `Inits`), `supervise`, `SourceHealth`, `WatchedFile`<br>`crates/vod/src/transcode/store.rs`: `stage`, `commit`, `open`, `has` | 2,283,548 |
| `EncoderPin` | `crates/vod/src/transcode/session.rs`: `pin`, `pin_hash`, `downgrade`, `reap`, and the init path of `init` | 203 |
| `SharedAssetLoad` | `crates/vod/src/httpx/engine.rs`: `Flight`, `Lead`, `Waiter`, `Engine::flight` | 36,337 |
| `StreamPool` | `crates/vodengine/src/storage/stream.rs`: `Pool` (`take_stale`, `next_close`), `Busy`, `spawn_idle_close`, `BlockingReader::{pick,read_on}` (`stop_others` takes no step of its own) | 12,483 |

The memory of decoded articles (`reader/cache.rs`) and the NNTP connections have their own models in the skill `verify-usenet`.

## Run it

Needs Java 11+ and `tla2tools.jar` (at `~/.local/lib/tla/tla2tools.jar`, or set `JAVA` and `TLA2TOOLS`). Checked with TLC 1.7.4 and 1.8.0. The head of `check.sh` says how long it takes:

```sh
bash .agents/skills/verify-shared-playback/scripts/check.sh            # or add one model's name
```

TLC takes `WORKERS` threads (default 4). When others use the machine: `WORKERS=3 taskpolicy -b nice -n 19 bash …`.

Each line is one check, and every line must be `ok`:

- `(the code)` must pass.
- `Bug = "..."` puts one fault back and must break the named property. If it passes, the model no longer sees that fault.
- `(open finding N)` must still fail. See below.

Then run the tests that hold the models to the real code. The first needs ffmpeg and takes some seconds:

```sh
cargo test -p vod --locked --lib -- --include-ignored transcode
cargo test -p moss-download --locked --lib engine_viewers_tests
cargo test -p moss-vodengine --locked --lib storage::stream
```

**Read every TLC result with the pstack `/statechart` skill**, the passing ones too. It needs a spec and a config; make the config of a fault or a finding with `check.sh --cfg EncoderPin 'LateFail = TRUE'`. `/statechart` works with TLC 1.7.4, not with 1.8.0.

## What is checked, and who is hurt when it breaks

| Property | Harm |
| --- | --- |
| `NoCutSegmentCached` | ffmpeg ends its output early and exits 0 when its input breaks off. The short segment in the cache gives every viewer a jump, until it is evicted. |
| `NoFalsePastEnd` | The other viewers get 404, which players do not retry: the film ends in the middle. |
| `SeekSparesWaiters` | One viewer's seek, or another's stop, stops the picture of a viewer. (`Seeker` names the requests that one viewer sends. A seek also pauses the runs of an on-demand file that nobody waits on; a pause that would hit a viewer breaks `EveryRequestEnds`.) |
| `ReleaseSparesUsers` | One viewer closes the player, and a viewer of the same run loses it: the next segment waits for a new ffmpeg. |
| `NobodysRunStops` | A run whose viewers all left, or that its only viewer left with a seek, encodes on for `idle_timeout`, also while somebody else plays another variant or position of the file. |
| `InitRunServes` | The run that made the init is thrown away, and a second one makes the first segment again. On a slow server the first picture comes after two waits. |
| `InitWaitMoves` | AVPlayer asks for the init and a later segment at once. Its wait for the init keeps a second ffmpeg at the beginning, and both take twice as long. |
| `OneRunPerPosition` | Each viewer costs its own ffmpeg. |
| `SegmentsMatchInit` | A player keeps its first init segment. Segments of another encoder do not decode under it. |
| `LiveClientNeverCancelled` | One client closes its tab, and the others get its cancel as an error. |
| `OneLoadAtATime` | Each viewer opens and parses the file again; for an on-demand file, from the provider. |
| `AtMostMaxStreams` | Many viewers of one file take all provider connections. |
| `BusyCountsReads` | Each client that leaves makes a stream look taken for ever. |
| `StreamInUseStaysOpen` | A viewer's read fails because the pool closed its stream. |
| `IdlePoolLetsGo` | A file vod keeps open after the player left holds a stream: the downloader shows it as playing and stays busy, so the background repairs wait for ever. |
| `EveryRequestEnds`, `EveryReadEnds` | A viewer waits for ever. |

## Bounds, and what is left out

- `SharedTranscode`: one stream, 2 viewers with one request each, 3 segments, 3 runs, 1 source or launch failure, 1 replan. Once also without `EveryRequestEnds` for 3 viewers, 2 segments and 2 runs (15,339,512 states). With `Seeker = {v1, v2}` the two requests are one viewer who seeks. The source is on demand or not. A viewer stops at any time, also while its request waits; one that stops asks no more. Left out: a viewer that went silent without a stop (it stops counting after `idle_timeout`; test `release_does_not_count_a_viewer_who_went_silent`), eviction, the pause of a run at the end of its lead, the idle reaper, `close`, and the concurrency cap against other files. With `Inits` those viewers ask for the init first, then for a segment anywhere, or go away. The passes with `Inits` have 2 segments and 2 runs (2,256,043 states, and 1,025,709 with `Seeker`): with 3 of each they do not end in a useful time. `ReapInit` assumes that a player that wants a segment of the run asks within `INIT_GRACE`; that the run ends when nobody asks is a matter of time (test `an_init_run_ends_soon_when_nobody_asks_for_a_segment`). An init that differs from the pinned one is left out. All uploads of a run are assumed to arrive before `supervise` ends it (`unregister` waits for them).
- `EncoderPin`: 3 viewers, 2 encoders. A viewer's stream counts as in use until it pauses for `idle_timeout`.
- `SharedAssetLoad`: 3 requests, 4 loads, 1 load error. Left out: revalidation and eviction of the cached entry.
- `StreamPool`: 3 readers with 2 reads each on 2 streams. "Nearest" and "least recently used" are any choice. Time is not modelled: any idle stream may close (the idle timer), and it does close in the end. The pool has a reopen (on-demand files always do), so its last stream closes too. Left out: the stream for small reads, a failed reopen, and `close`.
- None of the models covers timing: how long a viewer waits, or whether the providers are fast enough. `Leaves` stands for a client that goes away and for a request that gives up (`Patience`: no progress of the conversion for 30 s), at any time. What counts as progress (`Advance`) is tested in `httpx/slow_conversion_tests.rs`.

Known limits that are by design: a whole segment that ffmpeg finishes while the source is broken waits until ffmpeg's retries end, a few seconds; with more than `POOL_STREAMS` distant positions in one on-demand file the readers take turns, so playback can stall; a read that gets no bytes holds its stream for up to `READ_TIMEOUT`.

## Open findings

`check.sh` expects these to fail. When one is fixed in the code, change the model with it, and change its line in `check.sh` to `pass`.

1. **Long pause, other encoder** (`EncoderPin`, `AllowIdle = TRUE`). After `idle_timeout` without requests `reap` drops the pin. If the policy then answers differently (`max_sessions` reached, backend degraded), a viewer that resumes gets segments of the other encoder under its old init. Only with hardware encoding and fMP4. Keeping the pin longer would also keep a broken encoder longer, so the fix is a product choice.
2. **Hardware fails between init and first segment** (`EncoderPin`, `LateFail = TRUE`). `downgrade` checks only `served` segments, so a client that has the hardware init gets software segments. Same condition as 1.

## Findings fixed with this skill

1. A failed source read put a cut segment in the shared cache and ended the film for the others with 404. Now `segment_upload` holds a segment that ends while the source is broken, and the run ends with the reason `source`, so waiters start again. Tests `a_failed_source_read_is_not_the_end_of_the_file`, `a_source_that_recovers_keeps_the_run`, `real_ffmpeg_never_caches_a_segment_cut_by_a_failed_read`.
2. `reap` dropped the software pin together with the failed hardware stream while viewers used the software stream. Now only the pinned stream takes its pin along. HDR pins were never dropped and counted against `max_sessions` for ever; `pin_hash` fixes that too. Tests `reaping_a_failed_hardware_stream_keeps_the_software_pin`, `reaping_an_hdr_stream_drops_its_pin`.
3. A file that vod kept open after the player left kept its streams: the pool always kept one, and closed the others only at the next read. The downloader listed them as playing and stayed busy (kn-dev, 2026-12-17). Now a timer closes every idle stream `IDLE_CLOSE` after its last read (`Bug = "keeplast"` puts the old rule back). Tests `idle_streams_close_all_and_a_later_read_opens_one`, `a_file_left_open_unread_frees_the_downloader`.

4. A stop kept the viewer's run while any other session played the same file, whatever run that session used, so a film encoded on for nobody for `idle_timeout`. Now the requests name their viewer and `release` stops the runs that only this viewer used; a request in flight ends the run itself (`leave`). `Bug = "releasefile"` puts the old rule back. Tests `release_stops_only_the_viewers_own_runs`, `release_keeps_a_run_another_viewer_uses`, `release_ends_a_waited_run_with_its_last_wait`.
5. A seek or a jump left the viewer's old run encoding until `idle_timeout`, so one viewer could keep several ffmpeg processes. Now `move_locked` stops the runs that only this viewer used when its new run starts. `Bug = "seekkeeps"` puts the old rule back, and `Bug = "seekshared"` also stops a run that somebody else uses. Tests `a_seek_ends_the_run_only_its_viewer_used`, `a_seek_keeps_a_run_another_viewer_uses`, `a_seek_ends_the_run_of_a_cancelled_request`.
6. The run for an init stopped as soon as the init was there, some milliseconds before its first segment was. The next request started ffmpeg again, so the first picture of a slow conversion took two waits. Now the run goes on, starts where the viewer begins to play, and stops `INIT_GRACE` after the init when nobody asks for a segment of it. `Bug = "initstops"` puts the old rule back, and with `Bug = "initholds"` the wait for the init keeps the run of a place the viewer left. Tests `the_run_that_made_the_init_makes_the_first_segment`, `a_waiting_init_moves_to_the_run_of_its_viewers_segment`.

## When code or a check changes

1. Compare each changed lock scope, guard and wait with its action in the model. One action is one hold of a lock or one step of ffmpeg, the provider or a client. If the code splits a lock, split the action. If it drops a guard, drop it in the model.
2. A check fails: walk the shortest path against the code, step by step.
   - Each step can happen in the code: it is a **bug**. Write a test that fails, then fix the code or report it. Do not weaken the property, shrink the bounds or guard the action.
   - A step cannot happen: name the lock or the owner that prevents it, put that in the model, and check that every `Bug` line still fails.
3. The behavior changed on purpose: change the property only if what viewers need changed. Add a `Bug` value that breaks the new property, and its line in `check.sh`.
4. Update the coverage record and the state counts. Set the sync commit to the checked commit only after you compared the models with the code, not because `check.sh` is green: it does not read the Rust code.
