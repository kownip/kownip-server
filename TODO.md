# TODO

Older items that have no GitHub issue yet. **Add nothing here:** new work and every bug is an issue in
`kownip/kownip-server`. When you start on an item, file an issue for it and delete the item in the same pull request
(`.agents/notes/git-and-flow.md`). Nothing here is history; `git log` is.

- [ ] **SV. Titles saved on a device, the server's part: what is left** (owner, 2026-12-26). Files on the disk are done
  (`/api/v1/saves`, PR #159). Left: (1) Usenet titles, one at a time, at most 8 connections, a switch of its own. Branch
  `feat/saved-usenet-titles`, worktree /Users/littlerandom/.worktrees/kownip-server/saved-titles. Do not merge it yet: its
  note says that the limit of 8 connections peaked at 12. (2) The 720p copy. Gate: `make check`, kow's checks, a whole
  Usenet film saved over a server restart that plays.

- [ ] **IB. Faster image builds: what is left** (owner, 2026-12-15). The parallel builds, the registry cache and the joined
  manifest are in `.github/workflows/image.yml`. Left: see the dependency layer `CACHED` in a second run and kn-dev pull
  the image; time `cargo build --release --timings`; check the GPL notice duty for jellyfin-ffmpeg (`docs/backlog.md`, ffmpeg).

- [ ] **SL3. A `folders` table** (owner, 2026-12-14; the rest of SL is merged). A library root lists without reading every
  file; batch `tree::load` and `tree::dirs` (`crates/files/src/tree.rs`). Gate: listing tests; a synthetic 2 M-file
  library timed (root listing, scan, health seed).

- [ ] **Manual checks owed (from merged work, collected 2026-12-10).**
  - CT1: run the series-merge tests on Postgres (`KOWNIP_TEST_POSTGRES_DSN`).
  - M-X5: run the lib tests on Postgres; check kow against the current build.
  - M-X10: a real WebDAV client (Finder) against `/dav` and `/dav/`.
  - M-X11: a browser sign-in and passkeys over HTTPS; HTTPS on Linux; the HTTPS tests on Postgres; a real ACME renewal.
  - M-X4: the event stream checked at home and through the public address.
  - M-N1: a reverse proxy that rewrites `Host` needs `KOWNIP_SERVER_PUBLIC_URL` set, or every write gets 403: check the
    home and public setup.
  - M-N2: the sealing tests of indexer and client secrets on Postgres.
  - Native codecs: each fixed format (AV1, VP9, Opus, MP3, Dolby Vision 8, E-AC-3) played in AVFoundation and Chrome.
  - Library wizard options: a look at 390px and desktop.

- [ ] **DP1. Default port 23976: what is left.** (Decided 2026-12-08: 23.976 fps; 8080 is the default of qBittorrent and
  SABnzbd.) The image and the README use 23976; the program itself still defaults to 8080. (1) Replace the two
  `127.0.0.1:8080` defaults (`crates/config/src/load.rs`, `crates/config/src/registry.rs`) with one constant,
  `DEFAULT_HTTP_ADDR`; update the tests that expect the default. (2) `api/openapi.yaml`: the default host and the examples.
  (3) `dev` and `scripts/dev/`; in the parent folder (not a repo): `AGENTS.md`,
  `.agents/notes/`. A running `./dev` stays on 8080 until it restarts. (4) The SABnzbd and qBittorrent 8080 defaults stay,
  and so does vod's own debug server. Gate: config and settings tests; moss started with no address set answers
  `/healthz` on 23976; `make check`; then the kow item.

- [ ] **L14 (moss). Acknowledged Watch Party commands.** Every client command (`play`, `pause`, `seek`, `set_item`,
  `next_now`, `set_settings`, ...) carries `cid`, a counter per device. moss answers each one: `ack {cid, rev}`, also
  when the command changes nothing, or `error {code, cid}`. moss drops a repeated `cid` from the same device, so a
  resent command applies once. Plan: add a section to `docs/watch-party.md` (4.1) before code. Gate: room tests (ack
  for an applied command, ack for a no-op, error with cid, a duplicate cid applied once, also after a reconnect);
  spec and `crates/playback/src/watch_party/wire_examples.json`; `make check`.

- [ ] **AP1. Capabilities on every gated route, no change in who may do what** (owner, 2026-12-21; part of MC). It was
  written once and not committed, and that work cannot be found any more (2027-01-01): start again. Design:
  `Level::Needs(Capability)` on all gated routes, 14 capabilities (`account` included), `x-kownip-capability` in the spec.
  Gate: a test that the route table's allow/deny for an admin, a user and nobody is the same as before; spec and
  route tests; `verify-sign-in`; `make check`.
- [ ] **MC. MCP server: an AI agent controls kownip** (owner, 2026-12-21). Started 2026-12-21 (units and order:
  "Run" in the plan, local: `docs/mcp-plan.md` in the main checkout). `/mcp` (Streamable HTTP, JSON-RPC) off by
  default; per tool group a role setting (`off`/`granted`/`users`, admin groups `off`/`admins`), a new permission
  `mcp`; the agent never does more than its account. Sign-in by OAuth (scope `mcp`, RFC 9728 metadata, dynamic
  registration) or an access key. Coverage rule (owner, 2026-12-21): every setting declares its MCP mapping (a compile
  error without one) and every route is in a pinned MCP table (a test in `make check`'s Clippy-and-test pass).
  Steps MC1 to MC6, each with its gate in the plan; overall gate: the rules test
  (every group setting × role × permission × tool), `make check`, kow checks, and Claude Code against kn-dev.
  Proposed with it, not decided: one capability model for API routes, users, tokens and MCP (AP1 to AP3 in the plan).

- [ ] **TP1. Seek-bar previews (trickplay) as a background job.** Accepted, not built. Decided 2026-12-09 (owner,
  option C+D of the vod thumbnails decision; vod's item is closed as not vod's job): after scan, moss makes previews
  ahead of time: 1 frame every 10 s, 320 px wide, keyframe-only decode (`-skip_frame nokey`, one seek per frame so
  reads stay bounded), tiled into JPEG sprite sheets (10x10) plus a WebVTT index (time -> sheet `#xywh`). Reuse the
  segments ffmpeg runner (`src/segments/detect/extract.rs`: hwaccel, cancel, timeout) and the task queue; store under
  the metadata dir, never a library root; serve the `.vtt` and sheets per item. From the same frames the same job
  also writes a BIF file (Roku-style and Infuse-style clients; owner added this 2026-12-09), served per item. kow shows them in the seek bar
  (the planned "Seek thumbnails" row, `kow/apps/app/src/preferences/plan.tsx:184`). Estimated cost, to confirm with
  a one-file benchmark first: about 6-10 MB disk (sheets plus BIF) and 10-60 CPU-seconds per hour of 1080p H.264 (more for 4K HEVC).
  Not chosen: per-request JPEG in vod (CPU and reads on every scrub), I-frame playlist. Gate: benchmark recorded; a frame in the sheet at T matches an ffmpeg extract at T within a stated
  tolerance for H.264 and HEVC; a BIF test where a reader parses the file (magic and header, index table,
  frame count, timestamps match the 10 s interval, each entry is a valid JPEG); the job is cancellable and resumes; spec updated; `make check`.

## Media segments (skip intro, recap and credits)

Design: `docs/media-segments.md` (read it first; local file). Client skip buttons: `kow/TODO.md` and
`kownip-apple/TODO.md`, after S4 is in the pinned spec. Decided 2026-11-24: off by default, native detection is the only
default source, community databases opt-in; tune on the starr FUSE mounts against Plex x IntroDB. Deferred parts: `docs/backlog.md` "Media segments". Opt-in
submission to the community databases: GitHub issue #7 (low priority).

- [ ] **S2. Segment evaluation harness: the run on starr.** The dev command is merged (`src/bin/segments-dev.rs`). Gold set =
  Plex markers on `ssh starr` cross-referenced with the IntroDB export (agree within 5 s). Gate: on starr data it
  reproduces the coverage and agreement tables in doc section 3.1.
- [ ] **S3. Native detection: tune and prove it** (doc 5.3). The code is merged (extract, align, snap, governor, daily
  budget). Left: tune on a cached sample from the starr FUSE mounts (pull once). Gate: harness on the gold set: intros at
  least 90% within 5 s, credits reported.
- [ ] **S5. Opt-in community sources: what is left** (doc 5.5). IntroDB, TheIntroDB and AniSkip are merged and off by default.
  Left: tests for the refetch ages, the request budget and the duration group; the harness score per source. Gate:
  those tests; the scores; `make check`.
- [ ] **S7. Credits detection: small CNN frame classifier** (GitHub issue #8). A per-second credits score from a small
  CNN over the end window, as one input to the detector (verifier for the card rule, sole source for movies and
  episodes with their own end music; audio matching stays first). Training code lives outside moss in
  `../kownip-credits-cnn/`; moss gets an ONNX model and a `tract` inference prototype in new files
  (`src/segments/detect/cnn.rs`). Built on a snapshot of feat/media-segments; integration lands after that branch
  merges. Gate: held-out by show (4 Western TV, 3 anime, 2 Asian drama, 30 movies): credits found, start within 2 s
  and 5 s, median error, early starts over 4 s about 0, compared with audio + cards on the same files; Rick and Morty
  S1 E04/E06/E10 at least as good as the card rule; no credits invented in Criminal Minds S2; model size and CPU time;
  results in `docs/credits-cnn.md`. Branch: feat/credits-cnn, worktree: ../kownip-worktrees/credits-cnn/moss
  Waits (owner, 2026-12-09, night question 5): more training data. Training goes on once on-demand Usenet playback works and is
  verified, so that the training agent pulls episodes from Usenet instead of downloads on the owner's Mac. The 14 GB training folder
  is not committed: back it up before anything else touches it. The worktree holds uncommitted code: do not remove it.
  Its migration 0018 is taken on `main`: give it the next free number at the merge.

## Release choice and automation (Sonarr and Radarr style)

Design and reasons: `docs/release-choice.md` (read it first). Sonarr, Radarr and
Prowlarr source for reference: `../reference/` (read only). All three are GPL-3.0
and kownip is AGPL-3.0: learn the rules from them, but copy no regex, code
or test file. Items 1 to 5 (the release name parser, the quality list, profile and upgrade rules, custom formats with per-profile scores, the decision engine with release profile terms and ranking, and the numbering of anime releases, in `src/release/`, with the admin API of items 2 and 3 in `src/admin/quality/`) are done. Request flow and indexer client come last.

- [ ] **8. File naming: left over.** The engine, the settings API (`/admin/naming`, `/admin/naming/test`), the rename preview and apply, and the kow screens (Acquisition → Naming, a library's Rename files) are done. Still to do by hand on a copy of `.content`: `PUT /admin/naming`, `POST /admin/naming/test`, a read-only folder (403 `files_not_writable`), a busy library (409 `library_busy`), and the `too_long` and `missing_metadata` plan statuses. Gate: each shown on the copy.

## Indexers and download clients

Design: `docs/downloaders.md` (read it first). Decided 2026-11-22: indexers are
Newznab and Torznab feeds (Prowlarr feeds included, Prowlarr not embedded);
download clients are outside clients (Sonarr-style adapters) plus two built-in
engines (Usenet on InfiniDysk crates, torrent on librqbit), each with a download
mode and an on-demand mode served through vod's `Source`. SABnzbd, NZBGet and the
torrent clients are GPL: learn from their docs and API, copy no code.

- [ ] **D15. Search like Sonarr: ids and title, both.** Prowlarr's history on starr (2026-11-26) shows that Sonarr sends two
  searches per episode to each indexer and merges them: `tvsearch` with every id the indexer takes (tvdb, tvmaze, imdb, tmdb)
  plus season and episode, and `tvsearch` with the cleaned title (`JoJos Bizarre Adventure 2012`, the year added to tell
  titles apart) plus season and episode. For anime it also sends `search` `Title 2012 10` and `tvsearch` `q=10` with the ids.
  Radarr sends only `movie` with `imdbid`, and never a title. moss sends one search: ids if the indexer takes any, else the
  title. Add the title search beside the id search for episodes and seasons, merge and dedupe by guid, keep tvmaze ids. Do
  not add a title search for films. After D14. Gate: newznab URL tests for each shape, merge and dedupe tests, query-limit
  accounting; `make check`.

## Other apps read the library (Jellyfin, Emby, Kodi, Infuse, Plex)

Design: `docs/other-apps.md` (local file, so a brief must carry what it needs). Planned 2026-11-30. X1 to X4d
are merged.

- [ ] **X5. Other apps: checks by hand** (X1 to X4d are merged; these parts of their gates need a person and real
  apps). (1) Jellyfin plays and seeks an on-demand episode from the `.strm` export. (2) WebDAV in Infuse or VLC, rclone
  and Finder. (3) A media server (Jellyfin or Plex) and Sonarr on the same Mac scan a test library through the mount and
  play a file. (4) A 24-hour soak of the mount with no hang. (5) The macOS mount on a standard (non-admin) account. (6)
  The Linux mount on a real Linux host, with Plex or Jellyfin in a second container through `rslave` (Docker Desktop
  passed 2026-12-01). Gate: each one done and its result written in `docs/other-apps.md`.
- [ ] **X4e. Mount setup docs** (kownip-site later): per platform, with the Plex/Jellyfin advice (no scan on change, no
  thumbnails, intro or credits analysis on this library) and the licence notes. The image (`ghcr.io/kownip/kownip-server:dev`)
  has the mount built in. Left: a try by someone who did not write it; Linux release builds with `--features fuse`; the
  local draft `docs/local-mount-setup.md` still names an old image. Gate: that person gets a mount on clean macOS and
  Ubuntu in under 5 minutes.

## Jellyfin clients: Infuse and Plezy (decided 2026-12-14: built in)

Design: `docs/jellyfin-api.md` (local file, so a brief must carry what it needs: client facts in section 4, route
list in section 5, Silo parity in section 9; Silo's clone is at `../reference/silo/internal/jellycompat`, AGPLv3:
facts only, no code). Built into moss, not a plugin: its own crate (`crates/jellyfin`) and listener (port 8096, off by
default, a live setting like NFS), its own router and auth layer, not in `api/openapi.yaml`. Movies and series, direct
play only; Quick Connect is in the first version. The layer only translates: every rule lives in a moss service.
The core services (playback start, progress, catalog reads, offset paging, shared auth, device sign-in) are in place.

- [ ] **JF11. Owner checks with Infuse and Plezy.** Needs a person and the real apps; moss's Jellyfin port must be
  reachable from the device (`KOWNIP_SERVER_HTTP_ADDR` not on 127.0.0.1). In each app: add the server on port 8096
  and sign in (also as "Name" with a capital letter); Plezy: Quick Connect for a passkey-only user (approve in kow
  Preferences); browse a movie library and a series (all seasons appear; detail pages open); play an HEVC/HDR movie
  and an h264 one, seek anywhere; a text subtitle stays in sync after a seek, a PGS one is drawn by the app; the kow
  streams list shows the Plezy session; stop halfway and the position shows in kow and the other app; mark a movie,
  a season and a series played and unplayed; a watched episode replayed briefly stays watched; download a movie;
  favorite does nothing and breaks nothing; a low bitrate on a remote network. Known gaps: issue #221. Gate: each step
  passes or becomes an issue.

## In-house Usenet engine (decided 2026-11-26: replace InfiniDysk)

Rebuild the built-in Usenet engine in house, both download mode and on-demand (DAV) mode. D17's InfiniDysk patch stays
only as a stopgap until this passes the same tests. Forking InfiniDysk (MIT) as the starting point is allowed, but the
engine must live in moss and be maintained by us; if any InfiniDysk code is used, the docs must say which parts so we
can credit them later (and keep its MIT notice).

Design: `docs/usenet-engine.md` (research: `docs/usenet-engine-research.md`; both local, so a brief must carry what it
needs). Base: InfiniDysk's engine crates copied into `src/usenet/`, credited per section 9 of the design. One item at a
time, after the current title-management and kow work. Each step keeps moss working.

- [ ] **U4. Usenet engine: live checks left** (the planner and the switch-over are merged; `infinidysk/` is gone). By hand,
  on the real servers: the Night of the Living Dead REMUX plays live; on starr one reader does at least 61 MB/s and a seek
  gets its first byte in under 0.3 s (nzbdav's numbers, design section 11); a marker imported through one provider plays
  after that client is replaced by another provider. Gate: each one seen and noted here.
- [ ] **U5. Download mode: what is left.** PAR2 repair and unpacking are merged. Left: a fallback to an external unrar;
  "keep it" from on-demand; on starr at least 95 MB/s on the baseline release (design section 11, SABnzbd did 105).
  Gate: a test for each; the measured speed; `make check`.

## Importer (Sonarr, Radarr, Prowlarr)

Design: `docs/importer.md` (read it first; local file, so a subagent brief must carry what it needs). Decided
2026-11-25: a moss import API (connect, dry run, apply) and a kow wizard (Admin → Settings → Import, in `kow/TODO.md`);
sources by live API and by backup zip; several instances of each app; Prowlarr indexers copied direct (the rest is D11);
imported acquisition starts paused until the admin switches over. Reference source in `../reference/` is GPL-3.0: copy
no code, regex or test. Fixtures come from throwaway containers with no real keys. Migrations: take the next free
number at merge (title management and media segments both claim 0048). Take the phases in order.

- [ ] **I1. Acquisition settings (G5) and rename on import (G7): what is left.** (Retention, minimum age and maximum size are
  merged.) Propers mode and `paused` (design 7.4); `rename_episodes` and `rename_movies` on the naming config, on by
  default (7.1); the import keeps the release file name when off. Automatic searches do nothing while paused; manual
  ones still run. Gate: API tests for each setting and refusal; decision tests for each propers mode; import tests with
  rename on and off; a paused requests sweep grabs nothing; `make check`.
- [ ] **I2. Language on quality profiles (G8).** `language` (`any`, `original` or a language name; default `any`) on
  profiles; the decision refuses a release whose parsed languages lack it (5.2). Check that moss stores a title's
  original language; add it if not. Gate: profile API tests; decision tests for any, original and a named language,
  and a release with no parsed language; `make check`.
- [ ] **I3. Release profiles (was item 9).** Only the matching of terms exists; searches use an empty set. Storage, CRUD under `/api/v1/admin/release-profiles`, spec, and a route
  that tests a release name against a profile. Fields: name, enabled, `applies_to` (`movies`, `shows`, `both`,
  default `both`), required and ignored terms (`src/release/terms.rs`), an indexer list, tags and excluded tags (tags
  wait for T5; until then the fields are refused). Read both apps' release profile code in `../reference/` first.
  Gate: API tests for create, read, change, delete and every refusal; a `shows` profile ignores a film and a `both`
  profile applies to both; a film release meets a `release_type` condition as false and a negated one as true;
  `make check`. kow screen in `kow/TODO.md`.
- [ ] **I4. Delay profiles (G4): what is left.** One default profile, the hold and the bypass rules are merged. Left: an
  ordered list with tags (design 7.3): create, delete and reorder routes, and the tag match. Gate: API tests (order, one
  default, refusals); a decision test for the tag match; `make check`.
- [ ] **I5. Snapshot and readers.** `ArrSnapshot` (design 3), the API reader (Sonarr v3 and v5, Radarr v3,
  Prowlarr v1; timeouts and a 50 MB cap) and the backup reader (zip limits, zip-slip guard, read-only SQLite,
  schema check), several instances. No writes. Gate: reader tests on fixtures from throwaway containers of each
  app and a backup of each; a test per refusal (bad key, wrong app, too big, bad zip, unknown schema); a test that
  no secret reaches a log line; `make check`.
- [ ] **I6. Mapper, plan and apply: qualities, sizes, custom formats, profiles.** The mapping exists for rule files
  (`crates/acquisition/src/rulefile/`); left: plan and apply from a snapshot. Design 5, 9 and the apply
  transaction. Gate: one test per mapping rule in design 15 for this part (quality table, size overrides, each
  specification and negated split, type-change truth table, pattern refusal, merge and suffix); a dry run writes
  nothing; apply is all-or-nothing; `make check`.
- [ ] **I7. Plan and apply: indexers, clients, path mappings, naming, settings, release and delay profiles, tags.**
  Design 6, 7. Gate: matcher tests for each level (same, likely, possible, none) and the typed-key resolution;
  client and path mapping tests; naming, G7 and G5 clash tests; release and delay profile import; tag
  normalization and collision; `make check`.
- [ ] **I8. Import API, sessions and second import.** Routes under `/api/v1/admin/imports` (design 11), sessions
  (24 h), `imports` and `import_links`, the skip, update and decide rules (design 10), spec. Gate: API tests for
  each route and refusal; a second import of an unchanged source changes nothing; an edited item is offered for
  update; nothing is ever deleted; `make check`; then the kow wizard item can start.
- [ ] **I9. Monitored titles (after T1 and T5 merge).** Root folders to libraries, title matching and the monitor
  mapping (design 8.1, 8.2), as a job, with the search spread (8.3, default 24 h). Gate: tests for each row of the
  8.2 table, the scan-before-match rule, a title moss lacks gets a guide row, the spread of `searched_at`;
  `make check`.
- [ ] **I10. Switch-over.** The report's "Switch over" step and the route that turns `paused` off (8.4). Gate: API
  test; a manual run on a copy of `.data` with the owner's backups (keys typed, never stored): import, then switch
  over, and moss searches.

## Optimization report items (agreed 2026-12-04)

Source: `optimizations.md` in this repo (local file; each item's section is the spec). Each item also gets its
entry in `kownip-server/docs/` (README section "Recording decisions, changes and verifications"). One commit per item on
the branch; merge into `main` only when the user asks.

- [ ] **FU1. Follow-ups decided 2026-12-04 (after the merge of the four optimization branches).** Gate per line; `make check`.
  - [ ] **FU1b.** Port the Linux localmount idle sweep to `moss_jobs::timer` (skipped in M-P1-3: it does not compile on macOS).
    Gate: `cargo check --features fuse` and its tests in the local `rust:1.100.0-slim-bookworm` Docker image.
  - [ ] **FU1e.** Run the x86_64 yEnc SIMD tests (SSE2, AVX2) on an x86 host (starr, in a Rust container, no providers) before U4.
    Gate: the yEnc fuzz and golden tests pass there.
- [ ] **One calendar and HTTP-date implementation on `chrono`** (M-P3-4, Sonnet; after the 2026-12-04 merge). Gate: the
  five copies and two formatters replaced by `Timestamp` methods; a table test with the edge dates keeps the output bytes;
  `make check`.
- [ ] **One lock policy: `parking_lot`** (M-P3-3, Sonnet). The last moss cleanup: start after every branch above is
  merged (M-C2, M-C3, M-P3-2 included). One module per commit. Gate: no `std::sync::Mutex`/`RwLock` outside
  `tokio::sync`, no poison helpers, `clippy::await_holding_lock` on; `make check`.
- [ ] **Test-only production functions** (M-C3 groups 1-3, Opus; with M-C2 after the three batches merge). Gate: per
  `optimizations.md` M-C3; each missing wire-up reported; no lost coverage; `make check`.
- [ ] **Remove the lint suppressions that hide problems** (M-P3-2, Sonnet; with M-C2 after the three batches merge).
  Gate: each allow in the M-P3-2 table gone; `make check` (clippy `-D warnings`).
- [ ] **Delete unused pub items; turn on `unreachable_pub`** (M-C2, Sonnet). Start only after fix/security-hardening,
  refactor/background-runtime and fix/moss-small-fixes are merged (it touches files all three edit). Gate: the 24 items
  and their orphaned helpers gone; `unreachable_pub` warns on nothing; `make check`.
- [ ] **A Usenet repair once had 11 requests in flight, the limit is 10** (seen 2026-12-09 under load in
  `a_repair_keeps_at_most_ten_requests_in_flight`; the test is deleted since). A real leak of the limit or a race in the
  counter of the test? Gate: the answer, and a test that holds the limit.

### Agreed 2026-12-08

Spec: the section with the same id in `optimizations-ext.md` (local file). Read the decision line under its heading first.
Take them in this order.

- [ ] **M-X2. One database driver** (Opus). The index part is one change with vod V-X6; that part waits for the VM1 design
  (decided 2026-12-09). Then the file locator and the logs
  database (it stays a separate file). `rusqlite` stays only for reading a Plex database, and the `postgres` crate goes. Gate:
  SQLite and Postgres tests; cold start and seek times before and after; `make check`.
- [ ] **M-X9. Improve how moss reads on-demand videos** (Opus). After U4 and V-X1, with V-X4. Waits for the VM1 design and becomes
  one of its steps (decided 2026-12-09). Measure first, then design to the
  numbers. Gate: time to first byte and blocked threads before and after; never more than the configured connections (the
  account limit is 100 over all clients); the Usenet tests; a manual play test; `make check`.
- [ ] **M-X3. Let each feature bring its own routes** (Sonnet). The features have their own routes; left: the `Option`
  fields of the central `Deps` (`src/server/mod.rs`). After M-X10 and M-X1. One feature per commit. Gate: the route list
  of M-X10 does not change; `make check`.

- [ ] **M-L2a. After the crate split: names that still say "exports"** (Sonnet). Rename `KOWNIP_EXPORT_MOUNT_PATH` and the
  `/api/v1/admin/exports/...` routes to match moss-files (`api/openapi.yaml`, then re-pin kow). Gate: `make check`; kow's
  build and tests.
- [ ] **M-L2b. Move `download/` from moss-files to moss-playback** (Sonnet). Moves only. Gate: `make check`.
- [ ] **M-P3-5. Split the longest files** (Sonnet; Opus for `App::new`). Moves only, one file per commit. `server/mod.rs` is done by
  M-X10 and M-X3; `watch_party/room.rs` waits for Watch Party step L14. Gate: `make check` after each file.
- [ ] **M-X8. Make a wrong start-up order impossible** (Opus). After M-X1, M-X3 and the `App::new` part of M-P3-5. M-X1, M-X3 and M-X8
  all change `app/mod.rs`: never at the same time. Gate: registering a task kind after the scheduler starts does not compile;
  the start-up tests; `make check`.
- [ ] **M-P3-1. Remove needless comments** (Sonnet). Last, after M-P3-5. One module per commit. Gate: `cargo doc --no-deps` has no
  warnings; a review of every change; `make check`.

Not to build: **M-X7** (the "has this page changed?" shortcut). Look again only if a profile shows that browsing is slow.

### Test suite speed (2026-12-09; the owner hands these to another agent)

- [ ] **T2. Migrate once, copy per test.** One migrated in-memory SQLite template, copied into each test DB (backup or
  deserialize API) instead of running the migrations per test (after MB1: one baseline; measure again first; handed to the coordinator with MB1, `moss/docs/mb1-handoff.md`); Postgres test path unchanged or its own template. Measure one
  migration run first. Gate: suite time before and after; `make check`; the Postgres run (`KOWNIP_TEST_POSTGRES_DSN`).
- [ ] **T3. Paused clock, no serial locks.** Partly done; left at least `usenet_repair_tests.rs` (`SERIAL`) and the sleeps in
  `wanted_tests.rs`. Replace "nothing happened after N ms" sleeps with `start_paused` and advance, or an
  explicit notify; remove the `SERIAL` / `SIGNALS` locks that force tests to queue (usenet repair, wanted, fast start, usenet
  health). No new sleeps, no loosened asserts. Gate: those modules' times before and after; `make check`.
- [ ] **T5. cargo-nextest** (owner asked 2026-12-09). Install (download: ask the owner), make the suite pass under it (each test
  in its own process may expose shared-state assumptions; fix the cause), and use it in `make check` if it is faster. Gate:
  suite time with `cargo test` and with nextest; `make check`.

### Then: make vod a native part of moss

- [ ] **VM1. vod inside moss: owner decision, then the move** (Opus; Sonnet for steps 3 and 12). Decided 2026-12-09: vod is its
  own crate in moss's workspace, part of the moss project (same repo and CI, moss's runtime, settings, logs, jobs and caches).
  Research done 2026-12-10 (owner asked): `docs/vm1-vod-crate-report-opus.md`, `docs/vm1-vod-crate-report-fable.md`, merged plan
  in `docs/vm1-vod-crate-comparison.md` (local files). vod V-X2, V-X6 with M-X2's index part, V-X4 with M-X9, and V-X3 are
  steps 7-11 here. Steps 2 and 3 are done (2026-12-10): vod is `crates/vod`. Next is step 1, then steps 4 to 12.
  Owner answers 2026-12-10 to the comparison's questions: (1) the vod engine depends on moss's shared crates **directly**
  (Cargo dependency on moss-platform and the others it needs), not through injection; (2) vod may be two or three crates;
  (3) `make check` may require the 63 MB corpus cache and ffmpeg; (4) `tests/corpus/real` stays local only, never committed;
  (5) the move happens **before** the core-repo migration; (6) the 49 stale October branches are archived as a bundle
  without review.
  Layers: `vod-core` (parsers and packagers, no moss dependency, so fuzz builds stay small), a small interface crate (types,
  `Source`/`File`, `Engine`; what the middle crates may name), `vod` (engine; depends on moss-platform directly and absorbs
  moss-vodengine's adapter over steps 7-12; only the top crate and `moss-mock` depend on it).
  Playback gate: snapshots byte-identical, `make vod-check`, `make check`, a manual play.
  - Step 1. In `crates/vod`: retire the nginx reference targets, repoint or drop check-goldens/-grammar/-http, rename the goldens
    as vod snapshots, one corpus helper, the test server as its own bin crate. Measured 2026-12-10: vod's 825 unit tests take 86 s. Gate: `make -C tests ci` green with no Docker; snapshots byte-identical.
  - Step 4. moss CI: workspace job, vod job on `crates/vod*`, fuzz job. Gate: all green on a no-op change.
  - Step 5. Cut the catalog → vodengine edge (`crates/catalog/src/lib.rs:73`); add the interface crate.
    Gate: `--timings` shows that a vod touch no longer rebuilds catalog; `make check`.
  - Step 6. Split `vod-core`; point fuzz at it. Gate: the fuzz lockfile does not grow; snapshots identical.
  - Steps 7-11. One per merge: logs to `tracing`; V-X6 with M-X2's index part; V-X2; V-X3 (supervisor in a leaf crate);
    V-X4 with M-X9. Gate: the item's own gate and the playback gate.
  - Step 12. vod V-C2 and V-P3-1; fold what is left of moss-vodengine into `vod`; replace `scripts/check-vod-boundary.sh`
    with the Cargo rule (only the top crate and moss-mock depend on `vod`; nothing depends on it from below). Gate: clippy `-D warnings` with no crate-wide allows.
