# Backlog

Not important yet. Work that needs doing now is in `../TODO.md`; an item moves there when it becomes next.

Each item says why it is parked and the gate that would let us call it done. Where an item has no gate yet, write one
before it moves to `TODO.md`. Code wins over this file: check a claim before acting on it (it was written partly in the
Go era; names such as `SelectWithDefaults` now live in Rust).

## API spec

- **Servers entry.** `servers` only lists `http://localhost:8080`. Add a real
  base URL, or document why there is none.
- **`/healthz` promise.** It is tagged `admin` and `ops` and needs no
  credentials today, but the spec does not promise it stays unauthenticated.
  Decide whether KOW and monitors may rely on that, and say so in the spec.
- **Minimum poll interval.** KOW polls the dashboard every 5 seconds. Decide
  the minimum interval moss expects and state it in the `getDashboard`
  description.

## Per-user preferences and subtitle styling

Built 2026-11-03 (plan item 15.1, spec 0.26.0): `GET`/`PUT`/`DELETE /api/v1/me/preferences/{key}`, one JSON
document per user and key, migration 0007. The only key is `subtitle-style`. moss checks the key, an 8 KiB limit
and a whole-number `version` of at least 1, and does not read inside the document. Plan and rationale:
`../../docs/subtitle-styling.md`; request text: `kow/MOSS-REQUESTS.md` section 19.

Not built yet, parked here (the first two were deferred by the user on 2026-11-03):

- **Override Embedded Styling (request 19, `override_embedded`).** Whether an ASS or SSA track is drawn in the
  user's style or its own. Today moss already hands the client the original `.ass` (`subtitle.format: ass`), so
  "the file's own look" works client-side with a libass renderer. To check: that a WebVTT rendition is still
  offered when the `.ass` reference is, so "your style" has something to draw. The field lives inside the
  `subtitle-style` document, so moss needs no change to store it.
- **Burn-in with the user's style (request 19 items 3 and 5).** `subtitle_burn_in` (`never`, `when_needed`,
  `always`) and burning a text track into the picture with libass, styled from the spec (ASS style fields; list
  what libass cannot match). Burn-in covers only PGS and VobSub today (`burn_subtitle`, `burn_in` in the transcode
  capabilities). Needs: vod to burn text tracks through libass with the curated fonts available to FFmpeg
  (`fontsdir`); a startup check that FFmpeg has libass; the capability report below; and a decision on whether
  burn-in counts toward `KOWNIP_TRANSCODE_MAX_CONVERSIONS`.
- **Capability report (request 19 item 4).** A way for a client to say which style fields it can draw, so moss
  can decide when "when needed" burns in. Decide whether the per-request `burn_subtitle` stays as the override.
- **Per-device override (request 19 item 2).** A style for one device on top of the account default. Needs a
  stable `device_id`: how it is issued, and whether a user can list and delete their devices.
- **Stored Choosing preferences.** Saved `subtitle_mode` and `subtitle_languages` per user, applied when a
  playback request leaves them out, plus a "foreign audio" mode. Relates to the server defaults in request 12.
- **One more decision.** Whether a user's value should beat the server default or the other way round.
- **Several saved styles per user (decided 2026-11-03).** Kept inside the one `subtitle-style` document (a list of
  styles plus the active id, within the 8 KiB limit), so moss needs no change. A real collection
  (`/me/subtitle-styles/{id}`: its own table, list and per-style endpoints, cap, client-chosen ids) was costed as
  about the size of the preferences store and parked. Revisit if two devices overwriting each other's saves becomes a
  problem, or when styles need to be listed or edited on their own.
- **Shared presets (idea, 2026-11-03).** A user publishes a style they made so other users on the server can
  install it. This needs storage that is not per user (author, name, description, the style, published time), a
  browse endpoint, publish and unpublish, and admin removal. A shared style should only name fonts from the
  curated set and use plain values, so moss can validate more of it than it does for a private document.
  Cheaper first step with no moss change: export a style as a text code and import one from a code.

## Playback selection: client excludes a codec moss can remux

Raised 2026-11-12 after vod B7's E-AC-3 follow-up (`vod/docs/backlog.md`). moss now converts excluded audio to AAC
(`selection.tryAudioTranscode`) and returns `cannot_play` rather than remux audio the profile excluded. The same
class of gap remains; each item needs a gate written first.

Items 1 (excluded video refused), 2 (resolution triggers a transcode) and 4 (codec spelling) were done on 2026-11-12;
see the tests in `src/playback/`. Open:

3. **`subtitle_formats` is validated and never read.** Selection ignores it, so a client that excludes WebVTT or
   cannot render the ASS/PGS document still gets it.
4. **Codec spelling (done 2026-11-12).** `codecAllowed` now also matches a profile entry to the probe's codec by family
   (`codecFamily`): `h265`/`hev1` for hevc, `avc`/`avc3` for h264, `vp09...` for vp9, `ec3`/`e-ac-3` for eac3,
   `dtsc`/`dtse`/`dtsh`/`dtsl`/`dca` for dts, `mp4a.69` for mp3, `mp4a`/`mp4a.40` for aac. An entry with profile or
   level detail (`hvc1.1.6.L93.B0`, `avc1.42e01e`) still has to match the probe's string, so a level 3.1 client is not
   taken to play a level 5.1 stream; only a probe string with no detail (vp9, opus) is matched by family. The same
   matching decides whether the audio-only AAC conversion is offered (`codecListAllows`). Tests:
   `TestCodecAllowedSpellings`, `TestCodecAllowedKeepsProfileLimits`, `TestCodecListAllowsAACSpellings`. kow sends moss's
   short names, so it was never affected. Not covered: `truehd` and `alac` probes (vod's `TrackName` reports no name for
   them, so a profile naming them is matched only by exact string) and what an MKV `mp3` track's `Codec` looks like.
5. **Inexpressible limits.** The profile has no HDR/Dolby Vision, channel-count or bitrate field, so an SDR-only or
   stereo-only client cannot be told apart. Needs an API decision (spec change) before any code.
6. **kow reads only the default audio track** (`kow/apps/app/src/title/specs.ts:39`) to predict a transcode, while moss
   selects by language preference. Check whether the label can disagree with the stream; no playback feature work in
   kow without asking.

## Containerization: bundle ffmpeg and the libraries it needs

Raised 2026-11-18. **Do this when the image is built; do not leave it to the host.** The image must ship its own
pinned ffmpeg and set `KOWNIP_TRANSCODE_FFMPEG_PATH` to it, because what moss can transcode depends on that binary, and moss
cannot add what the build lacks.

Why this is a hard requirement and not a nice-to-have:

- **HDR to SDR needs a tone-map filter chain.** vod's software chain is `zscale` + `tonemap`; the others are
  `libplacebo` (needs a Vulkan GPU) and `tonemap_videotoolbox` (Apple only). `zscale` exists only when ffmpeg is built
  with libzimg. At startup vod tests each chain, and with none passing `transcode.hdr` is false and an HDR source is
  refused for transcode (`hdr_tonemap_unsupported`). moss then falls back to the original remux, so choosing 720p on an
  HDR10 episode silently changes nothing. Seen 2026-11-18 on the dev machine: Homebrew ffmpeg 8.1 has `tonemap` but no
  `zscale`, `libplacebo` or `tonemap_videotoolbox`, and the Hacks S05 files are HDR10 (the live `transcode.hdr` value
  was not read; the filter list and vod's code are the evidence). See `docs/hdr-and-tone-mapping.md`.
- **The software chain is the portable one.** It needs only libzimg, runs on the CPU on any OS and architecture and
  needs no GPU or driver. Bundle that first. It is CPU-heavy at 4K; real-time speed on a small host was not measured.
- **Hardware encoders need more than the binary.** The image can carry an ffmpeg built with NVENC, VAAPI, QSV and so
  on, but the container also needs the device (`/dev/dri`, or the NVIDIA runtime with `--gpus`) and the host driver.
  Document that as a deploy option. Without it, vod's probe finds no usable backend and streams go to software.

What the build must include (check each against the chosen ffmpeg build, do not assume):

1. libzimg (`zscale`), and the `tonemap` filter.
2. What vod's `Info::require` demands: the `libx264` and `aac` encoders and the `scale`, `overlay` and `format`
   filters, plus every decoder the capability matrix advertises. If one is missing vod refuses to build transcoding
   (moss now starts with transcoding off instead of exiting; see `docs/hardware-settings.md`).
3. The hardware encoders you intend to support, with their runtime libraries (libva, the NVENC headers' runtime, and
   so on), for the image variants that offer them.
4. `ffprobe` only if something in the image calls it; vod and moss do not need it to serve.

Open decisions: which build to pin (a prebuilt static or `jellyfin-ffmpeg` is cheaper than compiling), and licensing.
An ffmpeg with libzimg and libx264 is GPL, so redistributing it brings obligations (notices, a source offer). Check
before the first image ships.

Gate (write first; it must fail on an image without the libraries):

- In the built image, `ffmpeg -hide_banner -filters` lists `zscale` and `tonemap`.
- moss started in the image reports `transcode.hdr` true in `GET /api/v1/admin/transcode/hardware` and in the
  capabilities, with no hardware configured.
- A playback start of an HDR10 file at 720p returns a transcode, not the original remux.
- The same image on a host with no GPU still transcodes (software), and `KOWNIP_TRANSCODE_HWACCEL=nvenc` on that host falls back to
  software instead of failing (see `docs/hardware-settings.md`, "Decision: fall back, never fail to start").

Related and not done: a refused quality change is reported to the client as a successful remux, so nothing says why.
Surfacing the vod reason (`hdr_tonemap_unsupported`) in the playback response and on the admin hardware page would make a
missing library obvious; it needs an API spec change, so it is a separate decision.

### Image goals: easy to adopt by linuxserver.io

Decided 2026-12-09 (owner): the owner hopes kownip is later packaged by linuxserver.io. Design our own image so that
move is easy, and because these are good habits anyway:

- **Image name and tags:** `ghcr.io/kownip/kownip-server`; `:dev` rebuilt on every push to `main` (no nightly build for now), `:sha-<7>` per commit;
  `:stable` and version tags once versioning starts (decided 2026-12-09, X4e; `:edge` renamed to `:unstable`,
  `:latest` replaced by `:stable` 2026-12-14, `:unstable` renamed to `:dev` 2026-12-17). Open: whether `:latest` also points at `:stable`, so a pull with no tag
  works (with no `:latest`, `docker pull ghcr.io/kownip/kownip-server` fails).
- **Versioned releases** that an outside builder can track (release tags and notes).
- **All state in one data folder** (`/config` in the image), media mounted on their own paths, nothing written elsewhere.
- **Runs as any user:** no root needed at run time; works with the host user and group IDs (`PUID`/`PGID` style) and
  with `--user`.
- **Settings by environment variables** (`KOWNIP_*`), with every setting documented.
- **A plain Linux build:** standard glibc (or musl) build for amd64 and arm64, ffmpeg as a normal dependency (see above).

## Versioning from commit messages

Decided 2026-12-14 (owner): versions come from Conventional Commit messages, checked by commitlint. Parked because
kownip is pre-alpha: no version numbers, release tags or `:stable` image until the owner says versioning starts. Until
then `main` builds publish only `:dev` and `:sha-<7>` (see "Image goals" above).

The rules when it starts:

- `fix:` bumps the patch, `feat:` the minor, a breaking change (`!` or a `BREAKING CHANGE:` footer) the major. Other
  types (`docs`, `test`, `refactor`, `style`, `perf`, `build`, `ci`, `chore`) bump nothing. While the version is `0.x`,
  decide whether a breaking change bumps the minor (common for `0.x`) or goes straight to `1.0.0`.
- One version for the whole repo: the workspace `version` in `Cargo.toml` (now `0.1.0`, unused) and `kow/package.json`
  (`0.0.0`) move together.
- A release makes a `vX.Y.Z` git tag, release notes made from the commits, and the image tags `:X.Y.Z`, `:X.Y` and
  `:stable` (linuxserver.io tracks release tags; see "Image goals").

Open decisions:

- The tool: commitlint only checks messages. The bump and changelog need another tool, such as release-plz or
  cocogitto (Rust), or release-please or semantic-release (Node).
- Merge commits: ours are written `merge: <branch>, ...`, and `merge` is not a type in `@commitlint/config-conventional`.
  Add it as a type that bumps nothing, or ignore merge commits.
- Where commitlint runs: a `commit-msg` hook, CI on each push to `main`, or both. The check could start before
  versioning does, so the history is clean when it starts. That is also the owner's call.

Gate: commitlint fails a commit message with no type and passes this repo's last 300 messages; in a test repo the tool
turns a `fix:` into a patch bump, a `feat:` into a minor bump and a `feat!:` into the bump chosen above, and writes the
tag and notes; a release build pushes `:X.Y.Z`, `:X.Y` and `:stable` next to `:dev`.

## Gates for the open playback items

- Item 3: a profile that excludes WebVTT gets no WebVTT rendition; gate is a selection test.
- Item 5: spec decision first (new profile fields), then tests.
- Item 6: a kow test or a manual check that the specs label matches the stream moss selects.

## Phase 14 leftovers (cross-library titles, tags, hubs)

Briefs written 2026-10-22; none is in the spec as of 0.35.0 (credits, 14.2, are built: `migrations/0018_credits.sql`,
`cast`/`crew` on the title endpoints). Full original briefs: `../../.dev/archive/moss-PLAN.md`.

- **14.1 Tags: implementation.** Research is done (`14-1-provider-research.md`): start with TMDB, keep provider-scoped
  IDs, custom tags are shared and editable only by admins, keep the existing name filter and saved shortcuts, add a
  separate ID filter for provider and custom tags. Not built: the tag storage, tag list and filter API. Gate: spec
  change and tests on SQLite and Postgres.
- **14.3 Pinned libraries.** Per-user (user, library) pin with `position` for the client Browse menu: list, pin, unpin,
  reorder; a pin on an invisible library is 404 and is dropped on losing access; new users start with non-personal
  libraries pinned up to a small cap; deleting a library deletes its pins; wants a `personal` library flag and a "new
  since last visit" count. Not started (no table or route). Gate: spec bump plus store and HTTP tests.
- **14.4 Admin-curated collections.** Named, ordered, hand-picked rows of titles with an audience, admin-only edits,
  distinct from provider collections (`0009_collections.sql`) and shortcuts. Open: audience per user, per group or
  both; N for the Home row, server or client. Viewer responses filter by access and omit empty collections; the admin
  response lists missing items. Gate: decisions written, then spec and tests.

## Task scheduler follow-ups

Built (spec 0.34.0; `src/platform/tasks/`). Open, from `task-scheduler.md`:

- **16.9 Measure, then timeouts and governor.** Run real libraries, record average and maximum duration per task kind,
  propose timeouts and ask the user before changing (Q16); big scan with two streams on the same disk to choose the
  first governor rule (Q29). Gate: the numbers recorded. Playback-aware tuning is tracked in kownip/moss#2.
- **Per-disk I/O lanes:** kownip/moss#1.
- **Settings export and import** (the portal exports `settings.toml` without secrets and imports a file into it) and a first-run setup step
  (a Gentle/Balanced/Fast preset, first library, TMDB key if required). `task-scheduler.md` Q14.
- **Diagnostics download** in the admin portal: failed tasks, stored job log, queue snapshot, version, settings without
  secrets. Q26.

## Other deferred, decided not to build yet

- **Accounts beyond Phase 12:** sign-in with an outside OIDC provider (`identities`; moss as provider is in `TODO.md`), TV pairing code (see the device grant in `docs/passkeys-oidc.md`), deleting users (one transaction: user,
  credentials, sessions, roles, grants, watch progress), dropping the loopback gates, separate profiles under one
  account, cluster join and a first-run page that offers it.
- **Tag-based permissions** (`scope_type='tag'`).
- **Radarr-style configurable naming formats** (the parser stays behind its function seam).
- **Web UI polish:** player preload on detail open gated on intent and `navigator.connection`; hover or viewport
  prefetch; passive bandwidth inference from playback telemetry (persisted estimates, no active probes).
- **Automatic transcode quality** (`quality: auto`) from measured bandwidth and display size.
- **Hardware-accelerated transcode** exists as vod capability and settings (`docs/hardware-settings.md`); remaining work
  is the container device and driver flags (see Containerization).
- **Search:** people and credits (credits storage now exists), typo tolerance for media titles (`spellfix1` on SQLite,
  `pg_trgm` on Postgres; check availability first), "search as user", requests and per-title grants, query operators,
  per-user boosts, recent searches in the per-user settings store.
- **vod-dependent:** thumbnails (B5; decided 2026-12-09: moss job, TP1 in `TODO.md`), subtitle extraction (B4), chapters/tags/attachments (B1). Check `vod/docs/backlog.md`
  before starting; transcode (B6) is built.

- [ ] **Wanted titles.** Nothing calls `want_title` yet: the request flow does,
  and a request record (requester, state, job) should replace the bare flag.
  A wanted title's guide uses TMDB's own list only (no library seasons to pick
  a group or TVDB by). Gate: a request makes the guide and thumbnails appear
  without a library.
  Deferred by the user (2026-11-19): request flow comes soon, not now.

- **Requests outlive their deleted series** (found 2026-11-30 on Magic Repo Man): after a series is deleted, its
  requests stay in state `available`. A series delete should move them to a state that says the title is gone (or
  remove them). Gate: a delete test that checks the request state; spec if a new state shows.

## Download sources and subtitle fetching

Parked 2026-11-19: the first work is release choice and automation (`../TODO.md`), which touches nothing outside moss.
These items reach external services. Each is a study with no moss code; if a study says to build, it adds its own
implementation items. The first four need the release choice work first, because they take the releases it picks.

- Usenet and torrent download sources: decided 2026-11-22, see `docs/downloaders.md` and the "Indexers and
  download clients" items in `TODO.md`. Later: Prowlarr application sync. (WebDAV export
  and SABnzbd emulation are in `TODO.md`: X3, U7, U8.)
- **Bazarr subtitle request flow.** Read the Bazarr source and docs. Cover, in request order: wanted subtitles
  (language profiles and order, cutoff, forced, hearing impaired, "only if missing"; compare with the tracks moss
  already reads); providers (search by hash, IDs or release name; accounts, limits, failures, disabling after errors);
  scoring and choice (hash match, group, source, resolution, codec, year, episode; minimum score); sync and fixes
  (timing against audio, encoding, HI tags, translation); storage and upgrade (Bazarr saves beside the video, which
  conflicts with the rule that library metadata never goes inside a library root, see `../AGENTS.md`); the link to
  Sonarr and Radarr. Also compare with the saved subtitle choices under "Per-user preferences and subtitle styling"
  above, so the languages a user wants and the languages the server fetches use the same settings. Gate: a finding in
  `docs/` with what moss should copy, change or skip, and each provider's terms of use and API limits.

## Usenet engine

- **U10. Raw NZBs as a dev test corpus.** Parked 2026-12-08: the job file holds the NZB, and goes with the job after import.
  An opt-in, dev-only setting (off by default) that saves each grabbed NZB to a folder outside any repo, to compare the
  in-house engine with nzbdav. Most useful before U4, whose planner tests need real NZBs. Gate: a test that off writes
  nothing and on writes the exact fetched bytes; the files are never committed; `make check`.

## Quality profiles: follow-ups from item 2

- Block deleting a quality profile that a request or library uses (nothing uses profiles yet, so delete is
  free today). Return a 409 with the users.
- `Propers` (prefer and upgrade, do not upgrade, do not prefer) is a parameter of `is_upgrade`. Make it a server
  setting when the decision engine (item 4) calls it.
- A repack should replace a file only from the same release group. This needs the group on the held file, so it
  belongs to item 4.

- Sonarr and Radarr have no badge on a profile or format card. The "failures" in Sonarr's code are those size
  messages. moss already refuses bad limits with a reason that kow shows in the field.

## Custom formats: follow-ups from item 3

- Deleting a custom format removes its score from every profile with a read-then-update, not one transaction. A
  profile saved at the same moment can keep a score for a deleted format. Do it in one transaction.
- The minimum score (`formats.min`) is stored and checked by `Profile::score_allows`, but nothing refuses a
  release for it yet. The decision engine (item 4) calls it.
- `Candidate` takes the indexer flags and the size as given. The indexer client (item 6) fills them.

## Decision engine: follow-ups from item 4

Built in `src/release/decision.rs` (checks), `rank.rs` (order) and `terms.rs` (release profile terms). Pure functions:
nothing stores release profiles or calls the engine yet.

- **Release profiles have no storage, admin API or kow screen.** `ReleaseProfile` (name, switch, required and ignored
  terms) is a type with validation only. Add a table, `/api/v1/admin/release-profiles` and an Acquisition tab like
  Formats. Sonarr also scopes a release profile by tag and by indexer; moss has neither yet.
- **Disk-only and queue checks are not in the engine:** free space, already imported, queue and history (a recent
  grab), minimum age, retention, minimum seeders, blocked indexer, maximum size setting, not a sample, not a raw disk
  image, hardcoded subtitles, wanted language and required indexer flags. Add each with its data source (item 6).
- **Delay profiles and the pending list** (see `docs/release-choice.md` section 6) are skipped, as the finding says.
- **Propers and repacks:** the repack-only-from-the-same-group rule still needs the group of the held file (see the
  item 2 follow-ups). `Context.propers` is a parameter; make it a server setting.
- **Season packs:** `Release.episode_count` is given by the caller. `resolve` (`src/release/numbering.rs`) counts the
  episodes a name covers from the guide; item 6 builds the `Guide` from `titles_metadata` and passes the count.
- **Numbering follow-ups:** scene rules (`SceneRule`) have no source or storage (Sonarr gets them from XEM and its own
  scene mappings); add a table and an admin screen when a real case needs it. Daily shows (air date) are not mapped to
  guide episodes. `Context.anime` is a caller flag; the title kind (anime or not) has no stored field yet.
- **Blocklist is matched by name or info hash only**, for the title the caller passes. Storage and the "failed
  download adds an entry" flow belong to item 6.
- **"Try a release" in kow** could call the engine (a test route that returns the rejections). Add it with the
  release profile screen.


## Media segments

Design: `docs/media-segments.md` (local). Parked until the S2 harness shows a gap the TODO items S0 to S5 leave. Also parked: a user-facing Plex marker import (Plex is a tuning input only, decided 2026-11-24).

- **Film credits classifier.** Per-second labels on the end window: speech (WebRTC VAD), cut rate (`scdet`), picture
  stats; then tract with Silero VAD (~2 MB) and a mobile text detector (~3-5 MB) if the rules fall short. Gate:
  harness score on films with Plex or community credits, including films with several credits blocks.
- **Subtitle timing signal.** Dialogue gaps in external subtitle files (and OP/ED styles in ASS) as window and edge
  hints, zero media reads. Gate: harness shows it moves edges closer on the gold set.
- **Viewer seek signal.** Many users seeking over the same span of the same file. Gate: a test with recorded
  sessions; harness score.
- **MKV Cues bitrate as a credits window hint.** Fragile (no Cues in some files, none in MP4). Gate: harness shows it
  narrows the window without missing credits.

## Media segments: community data left out (S5 rest)

Parked by the user on 2026-11-25. Design and status: `../../docs/media-segments.md` section 6.

- **IntroDB submission and admin keys** (issue #7). Low priority. Ask the IntroDB maintainers first. Gate: they agree
  to a server sending submissions, and moss has a setting for the key.
- **MAL id source for AniSkip.** The AniSkip lookup needs a MyAnimeList id, and nothing writes `external_ids`
  rows with `provider = 'mal'` yet (`segments::community` already reads them, per series or per season). The usual
  TVDB/TMDB to MAL map, `Fribb/anime-lists` (and its source `Anime-Lists/anime-lists`), has no licence. Gate: a
  source with a licence that allows use, or the maintainers' permission, then an import that writes the ids.
- **AniSkip weekly dump.** `aniskip/sanitize-db-dump` `skip_times_public.csv` (columns `anime_id` (MAL id),
  `episode_number`, `provider_name`, `skip_type` op/ed, `votes`, `start_time`, `end_time`, `episode_length`,
  `submit_date`; refreshed weekly). No licence. Needs the MAL id source too. Gate: the maintainers allow use, then
  a daily-at-most import like the IntroDB export.

## Debrid download clients (Real-Debrid, AllDebrid, Premiumize, TorBox)

GitHub issue #9 (possible feature, priority low). Moves to `TODO.md` when it becomes next. Decided 2026-11-25: all four services, each its own client kind (`realdebrid`, `alldebrid`, `premiumize`,
`torbox`), with the built-in engines' two modes (`on_demand` flag), and Usenet where the service takes NZBs
(TorBox; Premiumize only if its docs confirm it). API token auth only (OAuth, device and PIN flows: backlog). API
facts were collected from the official docs on 2026-11-25. Check each endpoint against the live docs when you build
its adapter; marked unknowns are listed per item. No real account is used in tests: every adapter is tested
against a stub server in `src/mock/`.

- **DB1. Shared debrid base, two-protocol kinds, Real-Debrid in download mode.** (a) `ClientKind::protocols()`
  returns a set; `grab.rs:442/570` and `admin/acquisition/mod.rs:123/432` match on "takes this protocol";
  the API shows `protocols` (a list) next to `protocol`. (b) `src/download/debrid/mod.rs`: trait `DebridService`
  (add magnet, add .torrent, add NZB, list or get item with status, progress and files, file link, delete,
  account) and one `DebridClient` that implements `DownloadClient` over it. Services have no categories:
  migration `debrid_items(client_id, item_id, category, added_at)` records what moss added, and `items()` lists
  only those. Host is optional for debrid kinds (it defaults to the service API; tests point it at the stub);
  the token goes in `secret`. Each client has a request limiter (Real-Debrid 250/min; a 429 waits, honours
  `Retry-After`, and does not spend the budget again). (c) Download mode: when the service reports the item ready,
  a fetcher pulls each selected file over HTTPS into `<data dir>/debrid/<category>/<item>`, resumes with `Range`
  after a restart (state in the same table), and the item is `Completed` only after the local copy is done.
  (d) `realdebrid.rs`: `addMagnet`, `PUT addTorrent`, `selectFiles` (video and subtitle files, no samples),
  `torrents/info`, `unrestrict/link`, `torrents/delete`, `GET /user` for test (premium and expiry). Status
  map: `magnet_conversion/waiting_files_selection/queued` → Queued; `downloading/compressing/uploading` →
  Downloading; `downloaded` → fetch; `magnet_error/error/virus/dead` → Failed with the text. Error code 8 or HTTP
  401 → `Error::Auth`. Unknowns: the body encoding of `addTorrent`; the field names in `info` and `user`.
  Gate: stub tests for add (magnet, file, URL source fetched by moss), file selection, every status, auth refused,
  429 with `Retry-After`, an interrupted fetch resumed by range, delete with and without data, `items()` hiding
  items moss did not add; a test that a two-protocol client is picked for both protocols; spec (kinds enum,
  `protocols`); `make check`.
- **DB2. On-demand mode for debrid.** `Marker::Debrid { client, item, file, size, name }` (client = the client
  id; no token in the marker). On-demand adds the item, waits until it is ready (no local fetch), then the
  importer writes markers as for the torrent engine (`EngineStreams` gets a debrid branch). `EngineOpener` asks the
  service for a fresh link on each open, and again on 403, 404, 410 or an expired link. A range reader (AsyncRead
  plus AsyncSeek over HTTP `Range`) reads ahead in 4 MiB blocks and keeps one connection per open stream. An item
  that is gone from the service fails the read with a clear message. Gate: stub tests for open, seek, read-ahead,
  link refresh after 403, item deleted, a server without `Range` support (refused with a message); vod probes a
  marker served from the stub (fixture file); `make check`.
- **DB3. AllDebrid, Premiumize and TorBox adapters (both modes).** AllDebrid: `v4/magnet/upload` and
  `/upload/file`, `v4.1/magnet/status` (codes 0-3 active, 4 ready, 5-15 failed), `v4/magnet/files`,
  `v4/link/unlock` (poll `link/delayed` at 5 s or more), `v4/magnet/delete`, `v4/user`; limit 600/min and
  12/s; error `{status, error:{code,message}}`, `AUTH_BAD_APIKEY` → Auth. Premiumize: `transfer/create`
  (`src`), `transfer/list`, `folder/list` and `item/details` (`link`), `transfer/delete`, `account/info`;
  errors come back as HTTP 200 with `status: error` (`authentication_failed` → Auth, `rate_limit_reached` → back
  off). TorBox: `torrents/createtorrent`, `usenet/createusenetdownload` (file or link), `mylist`,
  `requestdl` (link valid about 3 h), `controltorrent`/`controlusenetdownload` delete, `user/me`; limits 300/min
  and 60/h for uncached `createtorrent`; `BAD_TOKEN` → Auth, 403 = not in the plan. Unknowns: AllDebrid's file
  field name (`files[]`), Premiumize NZB support, TorBox status values and the delete body. Gate: per adapter,
  the DB1 and DB2 stub test list; TorBox Usenet add and stream; `make check`.
- **DB4. Cache check and health.** Premiumize `cache/check`, TorBox `checkcached` (batches of 100) and
  AllDebrid if it has one (Real-Debrid has none since Nov 2024). When the grab's client has a cache check,
  search marks each release cached or not, and the decision engine prefers a cached release for on-demand
  clients. The on-demand health task re-checks debrid markers (item gone, account expired) and reports them in
  the client's status. Gate: stub tests for the batch check, the ranking with and without the check, health
  for a deleted item and an expired account; spec; `make check`.

kow follows after DB1 is in the pinned spec: Download client form for the four kinds (token field, no host, no
category, the on-demand switch, a link to each service's token page). Add it to `kow/TODO.md` then.

## Title management

- **Tell vod when an upgrade deletes a file.** An upgrade import deletes the old file (T7), but the catalog has no
  hook to drop vod's cache entry for that path, so the entry only ages out. Parked because the stale entry is harmless
  until the cache fills. Gate: a test that an upgrade delete drops the old path from the vod cache.

- **A scan can start during a title move.** `App::busy` makes renames and library deletes wait for a move, but starting a scan does not check it. Gate: a test that a scan request during a move answers 409 `library_busy` (or waits).

- **Windows local mount (WinFsp).** kownip is open source, so the unmodified WinFsp installer may ship (show its
  notice). Not now: WebDAV and `.strm` cover Windows. Revisit when users ask. Gate if built: a standard-user install
  shows one UAC prompt; the drive appears for the non-elevated user; killing moss removes it. Research:
  `docs/other-apps-x4-research.md`.


- **The client profile cannot say "no HDR" (found 2026-12-09).** `ClientProfile` has no field for 10-bit or PQ, and kow's short
  `hevc` matches any HEVC, so a device that plays HEVC but not Main 10 PQ still gets a remux. Needs a design: profile fields for bit
  depth and transfer function, kow filling them from `mediaCapabilities`, and moss choosing tone-mapped transcode when they say no.

- **Series and film rows that do not merge (left from CT1, 2026-12-10).** One row per (library, metadata id) is enforced,
  but (1) a TMDB row and a TVDB row for the same show do not merge, and (2) a scan already running can make a merged
  movie row again (it merges on the next link). Gate: a test per case; `make check`.

## HTTPS without bringing a certificate

Asked 2026-12-09 (owner, with E1 question 6): setup must be as simple as possible for a new user. Today HTTPS works
only with a certificate the admin brings (M-X11, `../../docs/https.md`); bring-your-own stays. Wanted: moss gets and
renews a certificate itself. Not designed yet. Options to weigh:

- **ACME (Let's Encrypt) with HTTP-01 or TLS-ALPN-01.** Needs a public domain name and port 80 or 443 open from the
  internet. Many home servers have neither.
- **ACME with DNS-01.** Works behind NAT and for LAN-only servers, but needs a DNS provider API token (Cloudflare and others).
- **A kownip name service** (like Plex's per-server `*.plex.direct` names): kownip gives each server its own name under a
  kownip domain and a certificate for it, with no setup by the user. The simplest for users; needs a hosted service run
  by kownip, with its own cost, privacy and uptime questions.

Gate before it moves to `TODO.md`: a design that picks the options, with a real issuance and renewal tested end to end.

## Sign in with Google or Apple (community, later)

Not planned (owner, 2026-12-09): left for the community to propose. Sign-in with self-hosted OpenID Connect providers
(Pocket ID, Authelia, Authentik) is E1 to E3 in `../TODO.md`; Google and Apple would be presets on top of it.
- **Google preset.** Fills in the issuer `https://accounts.google.com` and shows the redirect URI to copy. Each admin
  needs their own Google Cloud OAuth client, with an https redirect on a real domain and at most 100 test users until
  the app is published. Gate: preset tests; a sign-in with a real Google Cloud app.
- **Apple preset (experimental).** Apple is not standard OIDC: the callback is a POST (`response_mode=form_post`); the
  client secret is a JWT that moss signs from the `.p8` key, Team ID and Key ID; the name comes only on the first
  sign-in; there is no userinfo endpoint; the email can be a relay address, so link by `sub` only. Needs a paid Apple
  developer account. Design: `docs/external-sign-in.md` section 8 (kept, out of scope for E2). Gate: tests against a
  mock that acts like Apple for each point.
- Both would need an answer for unknown people that does not rest on email (kownip has no email service), because
  anyone can hold a Google or Apple account.

## Sign-in limiter: follow-ups parked 2026-12-09 (from the M-N8 reviews)

- **Device cookie** (OWASP style): after a successful sign-in, a signed long-lived cookie naming the username lets that browser
  skip the global per-username throttle (it still counts per address and per user+address), so the owner's own browsers are
  never slowed by someone else's guessing.
- **Operator unlock:** a CLI command or admin action that clears a username's limiter entry (today only a restart clears it).

- **Scan: a scan requested while a walk task runs does not re-walk** (found 2026-12-10 in the scan timing-test fix). The
  scheduler counts the running walk as covering the new request (`enqueue_in` treats running tasks as live), so changes in
  directories that walk already passed wait for the next scan. Owner to decide: queue one follow-up walk when a request
  arrives during a running walk, or keep it as is.

- **Sign-in follow-ups kept from M-N1 (2026-12-10 TODO cleanup).** (1) Check whether M-N8's recent sign-in now covers login
  codes, new users, granting admin and access keys; add any that are missing. (2) M-N1 noted "OIDC `max_age` still reads
  `created_at`": check against E2's `require_recent_sign_in` and fix if still true.

- **Retry a failed client removal after a grab DELETE** (found 2026-12-10 in the fix/remove-moves-first review). DELETE moves
  the grab to `removed` before it asks the download client; if the client call fails (502 `download_client_error`), the job or
  torrent stays in the client and moss cannot retry it (a second DELETE gives 409 by design). Proposed: store a "client removal
  pending" flag on the grab when the call fails; the poller, which holds the client adapters, retries it and clears the flag.

## Jellyfin clients: transcoding (Swiftfin, Findroid, Jellyfin Web)

The first version (TODO, JF1 to JF10) is direct play only, for Infuse and Plezy. Clients that cannot decode
everything need `TranscodingUrl`: PlaybackInfo translates the Jellyfin `DeviceProfile` into a `ClientProfile`, runs the
same selection, and returns moss's own signed `/video/<token>/…` HLS URL (no Jellyfin-style `/videos/{id}/hls1/…`
routes); `DELETE /Videos/ActiveEncodings` answers 204 (idle reaping and VS3 end runs). Needs VS2 (device limits) first.
Check per client whether it edits parameters in the URL before relying on it as opaque. Design:
`docs/jellyfin-api.md` (local).

## Admin: a Networking settings page (owner, 2026-12-17)

The HTTPS settings (now in Settings → General) and the public (external) URL (now in Security → Sign-in) go
together on one Networking settings page. Where the page sits in the admin rail is still open.

## kownip-site

- **Credit Simple Icons on the credits page.** kow vendors brand marks from Simple Icons (CC0-1.0; the Vivaldi mark is CC-BY-4.0 and the Android robot CC-BY-3.0, see `kow/packages/shared/THIRD-PARTY.md`). Gate: kownip-site's credits page names Simple Icons, its licence and the two CC-BY marks.
