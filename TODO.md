# TODO

The queue of work that needs doing, in the order to take it. When an item is
done, verified (its gate passes), committed and merged, **delete it from this
file**. Nothing here is history; `git log` is. Not-yet-important work lives in
`docs/backlog.md`. An item needs its gate written before it starts.

- [ ] BR1. Bug reports for testers, only in the `:dev` images (an official release image is built without them; there the Issues
  feature, refined, covers problems with files and titles). An admin writes a report as in a chat: text and pasted screenshots,
  saved as they type. A ticket keeps its messages, and an agent can read the list and turn it into tasks. A round bug button opens
  it from every page: bottom right, above the tab bar on a phone, left of the keyboard shortcuts button on a computer (in its
  place where a page has none). The Bug reports page in the admin shell has a switch that hides the button. Kept as files in the
  data folder, so the release database has no table for it. Gate: cargo and kow tests; a build without the feature has no route,
  page or button; write, paste, reload and go back in a browser at 390px and 1440px with nothing lost. Branch: feat/bug-reports.
- [ ] **KF. kow fixes from the owner, live list** (owner, from 2026-12-19). One sub-item for each ask, added as it arrives;
  subagents implement, the parent session reviews. Gate: each sub-item's own gate, then the kow checks before the commit.
  Branch: kow/nav-bar-active-pill, worktree: /Users/littlerandom/.worktrees/kownip-server/t3-2595f315-239054380879e092
  - [x] KF1. Top nav: the capsule rests beside its button in Safari. The zoomed `<nav>` had `display: contents`, so WebKit
    gave the buttons' offsets in screen pixels. Gate: the capsule is on its button in Chrome, WebKit and Firefox in a window
    that scales the bar. Done, not committed.
  - [x] KF2. An episode in the calendar opens its title page with that episode selected in the episode list. The link is right;
    a kept Table view hides the selection (KF3). Gate: a test that a calendar arrival shows the list with the episode selected
    for an administrator who used the table before, and that a search for another episode on the open page selects it. Done, not committed.
  - [x] KF3. The episode list is the view that a title page opens with. The table shows only after the user switches to it on that
    page; it is no longer kept in storage. Gate: tests for the switch, and for a new page that opens with the list. Done, not committed.
  - [x] KF4. Watch Party page, wide: Leave Room is at the foot of the right sidebar and the page never scrolls. In WebKit a
    container unit (`cqh`, `cqw`, `cqi`) inside `zoom` is too large by the zoom, so the room was higher than the window; the same
    units in the title dialogs and the request card get the same correction. Gate: at 1440x900, 2000x755, 2560x1300 and 3440x1440
    in WebKit and Chrome the document is as high as the window and Leave Room is inside the sidebar. Done, not committed.
  - [x] KF5. Watch Party queue: no scrollbar at rest; the faded last card shows that the row scrolls, and the scrollbar shows
    only while it scrolls. Gate: a test for the scrolling state, screenshots in Chrome. Done, not committed. Owed: a look in real Safari, because
    Playwright's WebKit draws no scrollbar.
  - [x] KF6. Home hero in Safari: after a change of title, scrolling showed the previous title's backdrop through the new one.
    The covered layer stayed under the new one, and the scroll dims each picture on its own. Gate: in WebKit a scrolled hero
    shows only the current art after each change. Done, not committed.
  - [x] KF7. A click on an episode's title opens its information at once, in the list and in the table; the rest of the row
    keeps its click (select, mark) and the double click. Gate: tests for both views, also with shift and cmd. Done, not committed.
  - [x] KF8. Watch Party room view: the player's dropdown is like the phone drawer, no Now Playing card while the room's video
    is open, whole queue cards, Invite under the people card. Came from thread 9259c5da, coded and merged here. Gate: the
    verify-watch-party check and a look in WebKit. Done, not committed.
  - [x] KF9. Previous and Next episode show their preview at once on hover. Came from thread 9259c5da, with a test. Not committed.
  - [x] KF10. Watch Party page, wide: player and queue set the height, the sidebar has the same height, and the three are centred.
    Came from thread 9259c5da, coded. Gate: the KF4 check again in WebKit and Chrome. Done, not committed.
  - [x] KF11. The room page's player has the regular player's controls: Back, Play and Forward in the middle, and Cast. Full screen
    opens the full player, then full screen. Gate: stage tests in PlayerHost.test.tsx, a check in WebKit and Chrome. Done, not committed.
  - [x] KF12. Title page, wide: the episode list scrolls only while the page is at its end, for wheel, touch and keys, and on
    ultrawide too (asked for on 2026-12-17). A page at its end stays there after a resize, a change of view or season, and a
    list does not stay part way down when the header unfolds. Gate: tests for each, and a drive in WebKit and Chrome. Done, not committed.
  - [x] KF13. Title information: the directors and writers come right after the row of people. The Cast fold that was over them is
    gone with KF14. Gate: a test of the order. Done, not committed.
  - [x] KF14. Cast and guest stars are one row that scrolls sideways: the main cast first, then the guest stars under their own
    label, which starts at the first guest star. Gate: tests, and a look in Chrome and WebKit at phone and desktop width. Done, not committed.
  - [x] KF15. Title information: each season in the list unfolds and shows more about it. Gate: tests, and a look in Chrome and WebKit. Done, not committed.
  - [x] KF16. The glass of the selected item no longer slides or turns into a lens, in any bar (side rail, top nav, phone tab bar,
    tabs, line tabs, segmented controls, swatches). After a click it fades in on the chosen item, as that item's own
    background. `useMagnifier` is deleted. Gate: tests, the kow checks, a look in WebKit and Chrome at 390, 1400 and 3440. Done, not committed.
  - [x] KF17. Dashboard, Now playing with no stream: the hint no longer lies over the title. It took all the height from the
    section with the title; it is now inside that section. Gate: a test, a look in WebKit and Chrome. Done, not committed.
  - [x] KF18. The brand in every top bar squeezes while pressed and springs back. Gate: a look in WebKit and Chrome. Done, not committed.
  - [x] KF19. Top nav: no item is marked on the Watch Party page, and Home works on every page but Home (its button did nothing
    where Home was marked: Watch Party and title pages). Gate: a test. Done, not committed.
  - [x] KF20. Admin, requests: every title opens its page, or its card when no library holds it (the Requests page's sections and
    table, the Dashboard widget, a user's requests). Gate: tests, a look in WebKit and Chrome. Done, not committed.
  - [x] KF21. Profiles and Formats: the view switch is the last tool and stays at one place when the view changes. Gate: a
    test, a measurement in both views. Done, not committed.
  - [x] KF23. Import dialogs (rules and the Dashboard layout): an example of the JSON shows in the empty box and goes away when the
    box has focus. Gate: tests, a look in WebKit and Chrome. Done, not committed.
  - [x] KF24. Search: a common word ("from", "the", "in") must not find a title by its description. It still finds titles that
    have it in their name (the show "From"). Root cause in moss's search. Gate: tests on SQLite and Postgres.
    Done, not committed; `make check` runs before the commit. The search index rebuilds itself once at the next start.
  - [x] KF22. WebKit: no more 15 s "Getting in sync with the room…" when the player page opens. WebKit loses 250-300 ms at each
    change of the playback rate, so it gets no nudge, and a device with no nudge that stays 0.5-2 s off seeks once. `in_sync` sends
    whole milliseconds (moss refused fractions). Stale e2e specs and the dead `MemberStrip` too. Done, not committed.
  - [x] KF25. Watch Party, moss: a member who joins while a title starts is set aside as "Catching up on your own", because a new
    device needs about 4 s for its clock and the room waits 5 s; a member alone in that state never becomes the room's reference.
    With the stale `presence.spec.ts`. Gate: tests, the verify-watch-party check. Done, not committed.
  - [x] KF26. Phone: a tap on a Continue watching card opens the title's sheet and, for a series, the episode's sheet over it.
    Coming back from the player does not open it again. Gate: a Home test, the tap checked at 390px in Chrome and WebKit.
  - [x] KF27. moss: the settings check of the `.strm` folder refused the export's own marker when the job claimed the folder
    during the check (`spec_gate::exports` failed on it). Gate: a test that checks while the job claims, `make check`.
  - [x] KF28. Phone: text stays large after a turn to landscape and back (iOS text autosizing; `text-size-adjust` was never set).
    Set once for every page. Gate: text sizes the same before and after a turn on ten pages; the owner's iPhone.
  - [x] KF29. iPhone, app on the Home Screen: the bottom bar sits too low, because the insets are 0 without `viewport-fit=cover`.
    Only the installed app asks for them; Safari's own window does not change. Gate: a unit test; the owner's iPhone.
  - [x] KF30. Phone: a tap on a bottom bar tab, and on the profile button at the top right, presses it in and springs it back, as the
    brand does. Gate: the scale recorded through a short tap, with the page change, in Chrome and WebKit.
  - [x] KF31. Phone: the profile button takes taps in the whole corner of the top bar, larger than it looks. Gate: hit test.
  - [x] KF32. Phone: two quick taps do not zoom the page; a pinch still does. Gate: the computed style; the owner's iPhone.
  - [x] KF33. Phone, episode table: no check boxes on the rows (the fill shows the selection), and more room between the fill's edge
    and the menu button. Gate: a screenshot at 390px with rows marked; a tap still marks.
  - [x] KF34. Phone, Home hero: it stayed part way between two pages when the end of a touch never came. Every sign that the touch
    is over now settles it. Gate: tests with each lost ending; a swipe cut off in a browser.
  - [x] KF35. Phone, More: Preferences, System and the rows in them slide in from the right, and Back slides out, as the profile
    button does. The profile button springs back during its slide. Gate: pictures taken during the slide, Chrome and WebKit.
  - [x] KF36. Phone, a film on the way: one row of actions, with the status under it; no "★ 0.0" for a film nobody rated.
    Gate: tests; a picture at 390px.

- [ ] **LW. Add library: more options, and a status column that fits** (owner, 2026-12-15). (1) The Options step of the
  wizard gets checkboxes: scan right away (single libraries too; now only a folder of libraries), look up metadata
  (`auto_metadata`), detect intros and outros (the library's segment scope, `off` when unchecked); applied to each library
  right after it is created, before its scan. (2) The library list's status column is 120px and "Not scanned yet" runs into
  the menu button; widen it and keep a pill inside its column. Gate: kow tests for each option and for what is sent,
  kow checks, a check in the app at 390px and desktop. Branch: kow/library-wizard-options,
  worktree: /Users/littlerandom/.worktrees/kownip/library-wizard-options

- [ ] **IB. Faster image builds** (owner, 2026-12-15). `.github/workflows/image.yml`: a registry build cache in GHCR
  (`:buildcache-amd64`, `:buildcache-arm64`, written on `main` only) instead of the 10 GB GitHub Actions cache; amd64 and
  arm64 built in parallel jobs (arm64 on `ubuntu-24.04-arm`) and merged into one `:unstable` and `:sha-<7>` manifest.
  Gate: a real run on `main`; the manifest lists amd64 and arm64; a second run shows the cooked dependency layer
  `CACHED`; kn-unstable pulls it. Follow-ups: time `cargo build --release --timings` and check `lto = "thin"` with
  `codegen-units = 1`; credit Jellyfin for jellyfin-ffmpeg and check the GPL notice duty (`docs/backlog.md`, ffmpeg).

- [ ] **SL. On-demand files in the database, post lists in a blob store** (owner, 2026-12-14). Replaces the
  `.kownip-stream` marker files. Plan (local): `docs/stream-layouts-plan.md` in the main checkout. Measured on a 6.6 MB
  marker: 57 ms and 56.5 MB per open with 4 readers; every scan reads every marker in full.
  - [ ] SL3. A `folders` table so a library root lists without reading every file; batch `tree::load` and
    `tree::dirs`. Gate: listing tests; a synthetic 2 M-file library timed (root listing, scan, health seed).

- [ ] **Manual checks owed (from merged work, collected 2026-12-10).**
  - CT1: run the series-merge tests on Postgres (`KOWNIP_TEST_POSTGRES_DSN`).
  - M-X5: run the lib tests on Postgres; check kow against the current build.
  - M-X10: a real WebDAV client (Finder) against `/dav` and `/dav/`.
  - M-X11: a browser sign-in and passkeys over HTTPS; HTTPS on Linux; the HTTPS tests on Postgres; a real ACME renewal.
  - M-X4: the event stream checked at home and through the public address.
  - M-N1: a reverse proxy that rewrites `Host` needs `KOWNIP_SERVER_PUBLIC_URL` set, or every write gets 403: check the
    home and public setup.
  - M-N2: the sealing tests of indexer and client secrets on Postgres.

- [ ] **DP1. Default port 23976.** (Decided 2026-12-08: 23.976 fps; unassigned at IANA, and no app in the self-hosted
  catalogs uses it. 8080 is the default of qBittorrent and SABnzbd.) One port serves the API, video and the web app
  (`KOWNIP_SERVER_WEB_DIR`, `/app/`). (1) Replace the two `127.0.0.1:8080` defaults (`crates/config/src/load.rs`,
  `crates/config/src/registry.rs`) with one constant, `DEFAULT_HTTP_ADDR`; update the tests that expect the default and
  the comment in `export/nfs/mod.rs`. (2) `api/openapi.yaml`: the default host and the `kownip.lan` and `.strm`
  examples; the same address in `docs/backlog.md`. (3) `dev` and `scripts/dev/`; in the parent
  folder (not a repo): `AGENTS.md`, `.agents/notes/`. A running `./dev` stays on 8080 until
  it restarts. (4) The SABnzbd and qBittorrent 8080 defaults stay, and so does vod's own debug server. Not in this
  item: the default address is local only, so a Docker image or installer must set
  `KOWNIP_SERVER_HTTP_ADDR=0.0.0.0:23976`. Gate: config and settings tests; moss started with no address set answers
  `/healthz` on 23976; `make check`; then the kow item.

- [ ] **L14 (moss). Acknowledged Watch Party commands.** Every client command (`play`, `pause`, `seek`, `set_item`,
  `next_now`, `set_settings`, ...) carries `cid`, a counter per device. moss answers each one: `ack {cid, rev}`, also
  when the command changes nothing, or `error {code, cid}`. moss drops a repeated `cid` from the same device, so a
  resent command applies once. Plan: add a section to `docs/watch-party.md` (4.1) before code. Gate: room tests (ack
  for an applied command, ack for a no-op, error with cid, a duplicate cid applied once, also after a reconnect);
  spec and `crates/playback/src/watch_party/wire_examples.json`; `make check`.

- [ ] **TP1. Seek-bar previews (trickplay) as a background job.** Proposed, not started. Decided 2026-12-09 (owner,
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

**Note for feat/media-segments (2026-11-24):** kow's admin portal now lives in `kow/apps/app/src/admin/` (merged
into kow `main` as 0762dfd, refactor/merge-admin). Any kow segments work (admin screen, skip buttons) starts from kow
`main`. The moss branch has no kow changes and is on moss `main` 5a24dec.

**Status (2026-12-01):** S0 to S5 code is merged into main (segment migrations are 0061 to 0063). Still open: the S2 and S3 gates (harness runs on starr data) and the S5 rest below.

**Owner away on 2026-12-09 until 18:00:** S2 and S3 need starr (outside this Mac), so they wait until the owner is home.

- [ ] **S2. Segment evaluation harness.** A dev command; gold set = Plex markers on `ssh starr` cross-referenced with
  the IntroDB export (agree within 5 s). Scores each source or detector: edges within 2 s and 5 s, missed, per kind;
  lists Plex/IntroDB disagreements with native's value for review by hand. Gate: on starr data it reproduces the
  coverage and agreement tables in doc section 3.1.
- [ ] **S3. Native detection: extract and compare** (doc 5.3). Needs S0 and ffmpeg. Per file extract task (lanes
  `disk` + new `segments`, size 1, counts against the transcode process cap): one ffmpeg pass over the intro window
  (25% or 10 min) and the end window, giving PCM for `rusty-chromaprint`, 2 fps grey frames for perceptual hashes,
  silence, black and cut marks; store prints by content key and episode. Per season compare task (lane `cpu`, no
  reads): Hamming alignment of prints and frame hashes, intro 15-120 s in at least 2 episodes, show-wide fallback, end
  window shared span = credits and unmatched content after = post-credits scene; edge snapping (silence -50 dB 0.33 s,
  cut, keyframe, chapter; 5 s in, 2 s out). A time-aware Governor for quiet hours and a daily byte budget per library.
  Tune on a cached sample from the starr FUSE mounts (pull once). Gate: harness on the gold set: intros at least 90%
  within 5 s, credits reported; a test that each file is read once (a second run reads nothing); Governor tests;
  `make check`.
- [ ] **S5. Opt-in community sources** (doc 5.5). Each off by default: IntroDB daily export import (ODbL attribution
  in the server info only when its data is used), TheIntroDB and AniSkip lookups in a lane `introdb_api` with a token
  bucket under 30 per 10 s for TheIntroDB (send `duration_ms` and `details=true`) and under 120 per window for AniSkip;
  honour 429 and `retry_after`. Ask for new items at once, no data after 7 days, data after 30 days. Setting "skip
  detection where community data passed the check" (off). Admin keys per server as secrets (for issue #7 only).
  Gate: stub-server tests (429, cache, refetch ages, budget, duration group); off means no network call; harness score
  per source; `make check`.
  Decided 2026-12-09 (night question 6): IntroDB export and "trust community" are **off** by default; the code turns them on
  (`crates/config/src/load.rs`): change the defaults and the tests that use a config with both off. Item M-N4.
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
  is not committed: back it up before anything else touches it.

## Release choice and automation (Sonarr and Radarr style)

Design and reasons: `docs/release-choice.md` (read it first). Sonarr, Radarr and
Prowlarr source for reference: `../reference/` (read only). All three are GPL-3.0
and moss has no license yet: learn the rules from them, but copy no regex, code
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
are merged. X3 and U7 share one WebDAV server (design 6.4).

- [ ] **X5. Other apps: checks by hand** (X1 to X4d are merged; these parts of their gates need a person and real
  apps). (1) Jellyfin plays and seeks an on-demand episode from the `.strm` export. (2) WebDAV in Infuse or VLC, rclone
  and Finder. (3) A media server (Jellyfin or Plex) and Sonarr on the same Mac scan a test library through the mount and
  play a file. (4) A 24-hour soak of the mount with no hang. (5) The macOS mount on a standard (non-admin) account. (6)
  The Linux mount on a real Linux host, with Plex or Jellyfin in a second container through `rslave` (Docker Desktop
  passed 2026-12-01). Gate: each one done and its result written in `docs/other-apps.md`.
- [ ] **X4e. Mount setup docs** (kownip-site later): per platform, with the Plex/Jellyfin advice (no scan on change, no
  thumbnails, intro or credits analysis on this library) and the licence notes. Gate: someone who did not write it
  gets a mount on clean macOS and Ubuntu in under 5 minutes. Draft: `docs/local-mount-setup.md` (local, written
  2026-12-01, not yet tried by anyone). Before it ships: Linux release builds and any official Docker image need
  `--features fuse` (the Makefile builds with no features today), and the compose file needs a real image name.
  Decided 2026-12-09: the image is `ghcr.io/kownip/kownip-server` (renamed from `ghcr.io/kownip/kownip` 2026-12-15 with the repo; GitHub Container Registry, in the `kownip` org we own;
  no Docker Hub for now, no paid registry). Tags: `:unstable` = rebuilt on every push to `main` (the docs use this; was `:edge`,
  renamed 2026-12-14; no nightly build for now); `:sha-<7 chars>` per commit for pinning; `:stable` and version tags are held until versioning starts
  (backlog, "Versioning from commit messages"). The org namespace is already
  ours, but push a first image (or placeholder) before the docs are published so the pull line works.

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
  favorite does nothing and breaks nothing; a low bitrate on a remote network. Gate: each step passes or becomes an
  item here.
- [ ] **JF12. Jellyfin layer gaps found while building it.** Fix those the owner checks (JF11) show matter: episode
  lists across series (`IncludeItemTypes=Episode` with no series parent is empty; needs a catalog query); Latest on a
  TV library returns series, not episodes; Next Up only offers started shows; lists with heavy `Fields` read each
  item one by one; libraries have no images; static streams Infuse opens without PlaybackInfo are not in the streams
  list; every media URL needs the token (Jellyfin serves subtitles without one); ASS subtitles ignore a start
  offset; mov_text subtitles untested; item lists mark text subtitles Embed; no `-1` default subtitle index. Gate:
  contract test per fix; `make check`.

## In-house Usenet engine (decided 2026-11-26: replace InfiniDysk)

Rebuild the built-in Usenet engine in house, both download mode and on-demand (DAV) mode. D17's InfiniDysk patch stays
only as a stopgap until this passes the same tests. Forking InfiniDysk (MIT) as the starting point is allowed, but the
engine must live in moss and be maintained by us; if any InfiniDysk code is used, the docs must say which parts so we
can credit them later (and keep its MIT notice).

Design: `docs/usenet-engine.md` (research: `docs/usenet-engine-research.md`; both local, so a brief must carry what it
needs). Base: InfiniDysk's engine crates copied into `src/usenet/`, credited per section 9 of the design. One item at a
time, after the current title-management and kow work. Each step keeps moss working.

**Owner away on 2026-12-09 until 18:00:** U4 and U5 wait until the owner is home (their gates need the live Usenet account).

- [ ] **U4. Usenet engine: live checks left** (the planner and the switch-over are merged; `infinidysk/` is gone). By hand,
  on the real servers: the Night of the Living Dead REMUX plays live; on starr one reader does at least 61 MB/s and a seek
  gets its first byte in under 0.3 s (nzbdav's numbers, design section 11); a marker imported through one provider plays
  after that client is replaced by another provider. Gate: each one seen and noted here.
- [ ] **U4b (moss). Download clients: dependents for provider-free markers.** Merge with U4. Markers name no provider after U4, so
  deleting a Usenet client, or changing its provider, leaves files without a source only when no Usenet provider is
  left. Change the gone-source rule and the `dependents` count in `stream_sources.rs`, `client_redownload`, and the
  spec text. The torrent rule stays. Gate: tests that deleting one of two Usenet clients counts 0 dependents, deleting
  the last one counts every Usenet file, and changing the only client's provider counts 0; `make check`. The dialog
  text is in `kow/TODO.md`.
- [ ] **U5. Download mode.** Strict wide-window fetch to disk, PAR2 verify and repair (par2-rs), extraction (stored
  copy, rars, sevenz-rust2, external unrar fallback), keep-it from on-demand. Gate: download, repair and extract tests
  with missing blocks; a download uses more than 2 connections; on starr at least 95 MB/s on the baseline release (design section 11, SABnzbd did 105); `make check`.
- [ ] **U6. Health checks on the new engine.** Port V2's checker call to `usenet::health`; the job, table and actions
  stay. The checker reports step changes as events (a `watch` channel), with no sampling; the per-step timing line
  in the check log stays (replaces `StepClock`'s 100 ms poll; optimizations.md M-P2-6). Gate: V2's tests pass on the new engine; `make check`.
- [ ] **U7. WebDAV export.** Read-only `/dav/` (one server with X3: access-key auth, the shared byte server), Range 206, HEAD, PROPFIND depth 0/1, NZB upload; off
  by default. Gate: PROPFIND and Range tests (206, HEAD, bad ranges), auth, a 7z member byte-exact; `make check`.
- [ ] **U8. SABnzbd API.** nzbdav's modes over moss's queue and history (version, status, get_cats, get_config,
  fullstatus, addfile, addurl, queue, history, with deletes). Gate: a test per mode, Sonarr's add-and-poll sequence
  replayed; `make check`.
- [ ] **UC. Active jobs.** A setting on the built-in Usenet client (`ClientSettings`, next to `connections` and
  `verify`), SABnzbd style: how many grab jobs are active at once: 1, 2, 3, 4 or all; default 2, and 2 for a client
  saved before the setting. A job takes a slot when its check (`plan()`) starts and keeps it through its download
  (and, after U5, its repair and extraction); it frees it when it finishes, fails, is cancelled, or waits to try the
  providers again. The others wait in the order they were added, also across a restart. A change applies without a
  restart. Library health checks and PAR2 repairs stay outside (they already run one at a time and give way). A
  waiting job shows its wait in kow ("Waiting to verify" / waiting to download), not "Verifying". Playing before the
  check ends is impossible today, so no jump-ahead. Gate: engine tests (at most N active; FIFO, also after a restart;
  the slot is held through download; a retry wait frees it; cancel of a waiting and of an active job; a setting
  change applies), with no sleep-polling; spec and kow types updated; `make check` and kow's checks.
  Branch: feat/usenet-check-limit, worktree: /Users/littlerandom/.worktrees/kownip/usenet-check-limit

## Importer (Sonarr, Radarr, Prowlarr)

Design: `docs/importer.md` (read it first; local file, so a subagent brief must carry what it needs). Decided
2026-11-25: a moss import API (connect, dry run, apply) and a kow wizard (Admin → Settings → Import, in `kow/TODO.md`);
sources by live API and by backup zip; several instances of each app; Prowlarr indexers copied direct (the rest is D11);
imported acquisition starts paused until the admin switches over. Reference source in `../reference/` is GPL-3.0: copy
no code, regex or test. Fixtures come from throwaway containers with no real keys. Migrations: take the next free
number at merge (title management and media segments both claim 0048). Take the phases in order.

- [ ] **I1. Acquisition settings (G5) and rename on import (G7).** Retention, minimum age, maximum size, propers mode
  and `paused` (design 7.4); `rename_episodes` and `rename_movies` on the naming config, on by default (7.1); the
  import keeps the release file name when off. Automatic searches do nothing while paused; manual ones still run.
  Gate: API tests for each setting and refusal; decision tests for retention, minimum age, maximum size and each
  propers mode; import tests with rename on and off; a paused requests sweep grabs nothing; `make check`.
- [ ] **I2. Language on quality profiles (G8).** `language` (`any`, `original` or a language name; default `any`) on
  profiles; the decision refuses a release whose parsed languages lack it (5.2). Check that moss stores a title's
  original language; add it if not. Gate: profile API tests; decision tests for any, original and a named language,
  and a release with no parsed language; `make check`.
- [ ] **I3. Release profiles (was item 9).** Storage, CRUD under `/api/v1/admin/release-profiles`, spec, and a route
  that tests a release name against a profile. Fields: name, enabled, `applies_to` (`movies`, `shows`, `both`,
  default `both`), required and ignored terms (`src/release/terms.rs`), an indexer list, tags and excluded tags (tags
  wait for T5; until then the fields are refused). Read both apps' release profile code in `../reference/` first.
  Gate: API tests for create, read, change, delete and every refusal; a `shows` profile ignores a film and a `both`
  profile applies to both; a film release meets a `release_type` condition as false and a negated one as true;
  `make check`. kow screen in `kow/TODO.md`.
- [ ] **I4. Delay profiles (G4).** An ordered list with tags, one default (design 7.3); CRUD and reorder routes; the
  decision engine holds a found release as pending for the delay before an automatic grab (bypass rules
  included). The hold acts in T6's automatic searches; until T6 merges, test it on the requests sweep. Gate: API
  tests (order, one default, refusals); decision tests for each delay, protocol and bypass rule, and the tag
  match; `make check`.
- [ ] **I5. Snapshot and readers.** `ArrSnapshot` (design 3), the API reader (Sonarr v3 and v5, Radarr v3,
  Prowlarr v1; timeouts and a 50 MB cap) and the backup reader (zip limits, zip-slip guard, read-only SQLite,
  schema check), several instances. No writes. Gate: reader tests on fixtures from throwaway containers of each
  app and a backup of each; a test per refusal (bad key, wrong app, too big, bad zip, unknown schema); a test that
  no secret reaches a log line; `make check`.
- [ ] **I6. Mapper, plan and apply: qualities, sizes, custom formats, profiles.** Design 5, 9 and the apply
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
- [ ] **Postgres title lists sort in memory** (found 2026-12-09 in M-P2-5). The code sorts on `sort_title COLLATE "C"`; the title indexes use
  the default collation, so Postgres sorts each library page in memory. Add `COLLATE "C"` indexes on Postgres (SQLite unchanged). Gate:
  Postgres plans show an index scan with no Sort for list_titles pages; `make check`.
  Found 2026-12-10: needs a per-dialect mechanism first — the baseline is one portable body and SQLite rejects
  `COLLATE "C"` in DDL. Options: (1, recommended) an optional Postgres-only tail per migration (`0001_baseline.pg.sql`, same
  transaction, checksum covers both) holding the six title indexes with `sort_title COLLATE "C"`; (2) register a "C" collation
  on SQLite connections; (3) require a C-collation Postgres database. Proven on 200k rows: Sort cost 4830 → Index Only Scan
  0.42..32.67. Also: use a row-value keyset `(sort_title COLLATE "C", id) > (?, ?)` so deep pages seek. Do after the crate split
  moves platform (touches src/platform/db/migrate.rs).
- [ ] **Tests that fail only under load** (seen 2026-12-09 in M-N4 runs and the MB1 gate with other builds beside it; each passes
  alone): `usenet::reader::tests::presets_keep_their_windows`; `title_searches` (integration; a second
  `POST /admin/history/{id}/failed` gave 204, not 409, `title_admin.rs:92`);
  `acquisition::usenet_repair::tests::a_repair_keeps_at_most_ten_requests_in_flight` (peak 11 under load; a real cap leak or a
  counter race?); `catalog::tests::store::find_movie`. Find what timing
  each depends on and remove it (paused clock or explicit sync); see T3.

### Agreed 2026-12-08

Spec: the section with the same id in `optimizations-ext.md` (local file). Read the decision line under its heading first.
Take them in this order.

- [ ] **Approval setting text says "moss"** (follow-up from M-X12): the user-approval setting's text names moss; it should say
  kownip.
- [ ] **M-X2. One database driver** (Opus). The index part is one change with vod V-X6; that part waits for the VM1 design
  (decided 2026-12-09). Then the file locator and the logs
  database (it stays a separate file). `rusqlite` stays only for reading a Plex database, and the `postgres` crate goes. Gate:
  SQLite and Postgres tests; cold start and seek times before and after; `make check`.
- [ ] **M-X9. Improve how moss reads on-demand videos** (Opus). After U4 and V-X1, with V-X4. Waits for the VM1 design and becomes
  one of its steps (decided 2026-12-09). Measure first, then design to the
  numbers. Gate: time to first byte and blocked threads before and after; never more than the configured connections (the
  account limit is 100 over all clients); the Usenet tests; a manual play test; `make check`.
- [ ] **M-X3. Let each feature bring its own routes** (Sonnet). After M-X10 and M-X1. One feature per commit. Gate: the route list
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

### Schema baseline (owner 2026-12-09)

### Test suite speed (2026-12-09; the owner hands these to another agent)

Measured: full `make check` about 18-19 min (clippy build 2 min 18 s, test build 7 min 14 s, 3280 tests 8 min 52 s on 6 threads).
The time is setup repeated per test, not test count. Details, file names and consolidation rules:
`moss/docs/test-suite-audit-2026-12-09.md` (local). Take them in this order; measure per-test times before and after each
(`cargo +nightly test --lib -- -Z unstable-options --report-time`, or nextest once T5 is in). Commits on the owner's say.

- [ ] **T1. Optimized password hashing in dev builds.** `[profile.dev.package.argon2] opt-level = 3` (and `blake2`) in
  `Cargo.toml`. Optionally a lazy process-wide dummy hash in `users::Service::with_clock` (product code: ask the owner). Gate:
  per-test times of the accounts/auth tests before and after; `make check`.
- [ ] **T2. Migrate once, copy per test.** One migrated in-memory SQLite template, copied into each test DB (backup or
  deserialize API) instead of running the migrations per test (after MB1: one baseline; measure again first; handed to the coordinator with MB1, `moss/docs/mb1-handoff.md`); Postgres test path unchanged or its own template. Measure one
  migration run first. Gate: suite time before and after; `make check`; the Postgres run (`KOWNIP_TEST_POSTGRES_DSN`).
- [ ] **T3. Paused clock, no serial locks.** Replace "nothing happened after N ms" sleeps with `start_paused` and advance, or an
  explicit notify; remove the `SERIAL` / `SIGNALS` locks that force tests to queue (usenet repair, wanted, fast start, usenet
  health). No new sleeps, no loosened asserts. Gate: those modules' times before and after; `make check`.
- [ ] **T4. Merge and delete redundant tests** (about 290 across moss, about 9%). Area by area, one reviewed commit per area,
  under the audit doc's rules. Needs `rustup component add llvm-tools-preview` and `cargo install cargo-llvm-cov` (downloads:
  ask the owner); coverage of each touched module must not drop.
- [ ] **T5. cargo-nextest** (owner asked 2026-12-09). Install (download: ask the owner), make the suite pass under it (each test
  in its own process may expose shared-state assumptions; fix the cause), and use it in `make check` if it is faster. Gate:
  suite time with `cargo test` and with nextest; `make check`.

### Agreed 2026-12-09 (answers to the night questions, `kownip-server/docs/night-questions-2026-12-08.md`)

Each item starts from `perf/optimization-high` on its own branch. One commit per part. Not merged until the owner says so.

- [ ] **Insights day buckets in rare time zones** (found 2026-12-17 in `make check`). The proptest
  `prop_starts_cover_the_range_in_any_zone` (`crates/admin/src/insights`) failed once: Antarctica/Vostok in 1994 gave
  one 172-hour bucket and the bucket list stopped before the range ended. It passed on rerun (random inputs). Find the
  cause in the bucket start code and fix it; keep the failing input as a fixed test case. Gate: that case, `make check`.
- [ ] **Race: `POST /api/v1/admin/schedules/export.strm/run` answers 500 "tasks: job is not active"** (seen once under load by the
  contract gate, 2026-12-09, from M-N5; find the race).

- [ ] **M-N7. Error codes on indexer and client status** (found 2026-12-09 in the K-N2 review). `IndexerStatus.last_error` (RSS,
  health) and the pause notice are plain strings, so kow shows moss's technical text (e.g. a refused address). Add
  `last_error_code` (same codes as search and test: `address_refused`, `secret_unreadable`, ...) to indexer and download-client
  status. Gate: status tests per code; spec. kow then maps it (follow-up in kow).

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
