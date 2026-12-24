# Work spec for moss: dashboard and libraries

Status 2026-11-04: requests 1 to 5, 8 to 11, 13, 15 to 17, 20, 22, 23, 25 and 26 are done in moss (up to
spec 0.31.0, merged to moss `main`; KOW's pin was refreshed to 0.31.0 on 2026-11-04) and have been removed from this file; the numbers
of the others are unchanged. What is left is partly done (6, 12, 14, 18, 19, 21, 24) or a discussion (7). The
moss side of the removed items is recorded in `API.md`, "Requests to moss". The sections below keep the original
request text; the summary table shows the current state.

Each item says what is done and what is still open. KOW shows "Not available yet"
placeholders for the open items it cannot fill (the Libraries redesign step, now in git history).

Rules for all of it: additive changes only, so the current KOW dashboard and
Libraries page keep working. New fields are optional until moss can always fill
them. Update `info.version`, keep the spec test (spec against registered routes)
green, and tell KOW to refresh the pin.

## Summary

| # | Request | State | Dashboard placeholder |
|---|---|---|---|
| 6 | Spec fixes | `ActivityEvent.time` done; the rest not rechecked | none |
| 7 | Library settings | Not requested | none |
| 12 | Server-side defaults (subtitles, audio, resume, autoplay) | Built in moss 0.28.0 (pinned); user `playback` document overrides the defaults; autoplay is a client field | none (Settings → Playback) |
| 14 | Metadata and library defaults, server name, hardware acceleration | Built in moss 0.28.0 (pinned) for server name, scan interval, metadata language and country; the rest open | none (Settings tabs) |
| 18 | Collections | Built in moss 0.31.0 except collection artwork | none |
| 19 | Per-user subtitle style, and server-side burn-in as a user choice | Style store done in moss 0.26.0 (`/api/v1/me/preferences/{key}`, key `subtitle-style`); override, burn-in, capability report and device override parked in moss `docs/backlog.md` | none (Preferences → Playback → Subtitles) |
| 21 | Richer stream details (HDR, bit depth, audio profile) | Partly built (0.31.0): `hdr_format`, TrueHD `profile`; the rest needs a vod change | none |
| 24 | Rows: cross-library titles, row templates, caching, shortcuts | Built in moss 0.30.0 (pinned); genre filter not indexed, tag table empty | none (Home keeps mock rows) |

## 6. Spec fixes

- Done: `ActivityEvent.time` is `format: date-time`.
- `/healthz` is tagged `admin` and `ops`: say whether `ops` is a surface and
  whether KOW may rely on `/healthz` staying unauthenticated.
- Add `license` and a non-localhost `servers` entry, or document why not.
- Done in the task-scheduler worktree: jobs and stored logs survive restarts and
  are pruned by retention settings.
- Done in the task-scheduler worktree: a completed scan reports `ok`, `partial`
  or `all_failed` in its result; a fatal job error is `failed`.

## 7. Library settings (not requested yet)

The settings drawer in the mock lists ten invented settings, all marked "Not
supported by moss yet": default scan interval, scan on startup, periodic
metadata refresh, metadata language, probe concurrency, image cache size, delete
missing files after, unmatched items, notify on failed files, specials under
seasons. They are placeholders to discuss, not a request. Which of them moss
should own, and the endpoint shape (for example `GET` and `PATCH
/api/v1/admin/settings`), is open.

## 12. Server-side playback defaults

What KOW needs: basic settings an admin picks once and clients inherit, shown on Settings →
Playback with the advanced switch off. Modelled on Jellyfin's user playback preferences, but
set per server because moss has no users yet.

- `subtitle_default_language` (string, ISO 639-1 or `none`) and `subtitle_default_mode`
  (enum: `off`, `forced_only`, `smart`, `always`). moss today takes `burn_subtitle`,
  `subtitle_formats`, `subtitle_languages` and `subtitle_mode` only per playback request.
- `audio_default_language` (string) and `audio_use_default_track` (boolean).
- `resume_min_percent` and `resume_max_percent` (integers): below the minimum a title does not
  resume, above the maximum it counts as watched.
- `autoplay_next_episode` (boolean).

Each is a settings-registry item (`GET`/`PATCH /api/v1/admin/config`), writable, so KOW needs no
new endpoint. Say which ones the player contract (kownip `docs/vod-integration.md`) already honours, and
whether a client request overrides the default.

**Status 2026-11-04:** built in moss (0.28.0, pinned): `subtitle_default_language`,
`subtitle_default_mode`, `audio_default_language`, `audio_use_default_track`, `resume_min_percent`,
`resume_max_percent`. Decided 2026-11-04: `autoplay_next_episode` is a per-user field in the `playback`
preference document (section 25), read by the player; moss has no hook. A user's `playback` document
overrides the server default (built in 0.28.0): the request's `preferences` first, then the document, then
the server default. `smart` is named `foreign_only`.

## 14. Metadata, library and server basics

Settings KOW wants as basic rows. All are registry items; none needs a new endpoint.

- **Metadata:** preferred language and country for TMDB matches (`metadata_language`,
  `metadata_country`), download images in advance (boolean).
- **Libraries:** the default scan interval for new libraries, watch folders for changes
  (boolean), scan on startup (boolean).
- **Server:** a server name (string) clients show and KOW can put in the header; hardware
  acceleration (enum: `none`, `vaapi`, `videotoolbox`, `nvenc`, ...: moss decides the list and
  should report which are usable on this host); allow remote connections (boolean), if moss
  can know it.
- **Maintenance (advanced):** purge removed files after N days, log retention, a database
  backup schedule and retention.

Questions for moss: which of these exist as env keys already, and which need a runtime
switch rather than a restart (`restart_required` already says).

**Status 2026-11-04:** built in moss (spec 0.28.0, pinned): `KOWNIP_SERVER_NAME` (writable, shown as
`server.name` on the admin dashboard only), `KOWNIP_LIBRARIES_DEFAULT_SCAN_INTERVAL` (writable: `manual`, `15m`, `1h`,
`6h`, `24h`; applies when a create request omits `scan_interval_s`), `KOWNIP_METADATA_LANGUAGE` and
`KOWNIP_METADATA_COUNTRY` (env only, read at start, `writable` false). Still open: hardware acceleration,
remote connections, watch folders, scan on startup, download images in advance, purge grace, log
retention, backup schedule.

## 18. Collections

Status: wanted for the viewing app (`apps/app/DESIGN.md`). Not needed by the admin yet.

Today a movie carries `collection_name` (a bare string from the metadata provider) and
nothing else: no id, no members, no artwork, no way to list them. The viewing app wants
collections as first-class things, shown as horizontally scrolling rows on Home and in a library, and as a row
of the other members on a movie's detail page. Rows like "Top rated shows" mean a
collection may hold series as well as movies, and may be rule-based (a saved filter)
as well as a hand-picked list.

Asks, in priority order:

1. **A `collections` resource.** `id`, `name`, `overview`, `poster_url`, `backdrop_url`,
   `library_id`, `source` (`provider` or `manual`), `item_count`.
2. **Members.** `GET /api/v1/collections/{id}` returns the collection with its members
   (movies, later series) in order (release date by default). A movie links back through
   `collection_id` alongside `collection_name`.
3. **List.** `GET /api/v1/libraries/{id}/collections` (and a cross-library list the user can
   see), filtered by the same access rules as titles. Cursor paging like titles.
4. **Derive from the provider** during the metadata phase (the provider already says which
   collection a movie is in), so existing libraries fill in on refresh.
5. **Manual collections** (create, rename, add and remove members, per library) are a later
   step and need a write permission decision; read-only provider collections come first.
6. **Hide one-member collections** from lists by default (`min_items`, default 2).

Decide on the moss side: how series and movies mix in one collection (the viewing app wants both), and whether a collection can
span libraries (leaning: no, one library each, so access stays simple).

Rows that span libraries ("Just added") are queries, not collections: see section 24.

**Status 2026-11-04:** core built in moss (0.28.0, pinned): a per-library collections table,
`GET /api/v1/collections/{id}`, `GET /api/v1/libraries/{id}/collections`, and movies carry
`collection_id`. Still open: collection overview and artwork, a cross-library list, the SQL-level access
filter, and a Postgres check.

**Status 2026-11-04 (update):** merged to moss `main` (spec 0.31.0): collection `overview` from TMDB and the
cross-library `GET /api/v1/collections`. Still open: collection `poster_url` and `backdrop_url` (needs an
owner kind in the `images` table, a download path and a serve route).

## 19. Per-user subtitle style, and burn-in as a user choice

What KOW needs: subtitles that look the same on every client (web, Apple TV, later others).
Today the web app keeps preferences in `localStorage`, which no other device can read. The
look is stored in moss, per user, as data that each client draws with its own renderer.

1. **Subtitle style, per user.** `GET` and `PUT /api/v1/me/preferences/subtitle-style`, one
   JSON document, `version` first so it can grow. KOW owns the schema; moss stores and
   returns it without reading inside it (validate `version` and a size limit only). Fields,
   all optional, a missing one means the client's default:
   - `preset` (string id, e.g. `cinema`) and `overrides` (the fields below, applied on top
     of the preset). Presets are data shipped with the clients, not stored in moss.
   - `size` (percent of video height), `font` (id from the curated set that ships with every
     client), `color` and `background.color` (sRGB hex plus alpha), `background.padding`,
     `edge` (`none`, `outline`, `shadow`, `raised`), `position` (percent of the safe area).
   - `override_embedded` (boolean, default true): true draws a track that carries its own
     styling (ASS and SSA) in the user's style; false keeps the file's look. Other text
     formats have almost no styling and always use the user's. Image subtitles (PGS,
     VobSub) cannot be restyled; only their scale and position apply.
   What exists today (spec checked 2026-11-02): the playback response's `subtitle` object
   hands the client the original `.ass` document (`format: ass`, ASS and SSA in Matroska or
   WebM) or the raw `.sup` (`format: pgs`) to render itself, which is what "native" needs.
   Every other text track reaches the client as WebVTT from vod, which keeps only italic,
   bold, underline and top or bottom alignment. The playback request already takes
   `preferences` (`subtitle_languages`, `subtitle_mode`) and `burn_subtitle`.
2. **Per-device override, optional.** The same document under
   `.../subtitle-style/devices/{device_id}`, so a TV can differ from the account default.
   The default is "same everywhere". Needs a stable client-supplied `device_id`; say how
   it is created and whether a user can list and delete their devices.
3. **Burn-in as a user setting.** `subtitle_burn_in` (enum: `never`, `when_needed`,
   `always`) in the same preferences area, default `when_needed`. moss then burns the
   subtitles into the video with FFmpeg and libass, so the look is identical on every
   client. **New work:** burn-in today covers only image tracks (PGS, VobSub); burning in a
   text track in a style taken from the spec is not built. The cost is a transcode for that
   stream (CPU or hardware encode, and no direct play). A client that can render the style exactly does so and is preferred: moss
   burns in only when the client reports it cannot, or the user chose `always`. KOW shows
   this trade-off in the setting's description.
4. **Capability report.** The playback request already takes `burn_subtitle`,
   `subtitle_formats` and `subtitle_languages`. Add a way for a client to say which style
   fields it can draw (by field name), so moss and KOW can show "not supported on this
   device" and moss can decide when to burn in. Say whether the existing `burn_subtitle`
   is replaced by item 3 or kept as the per-request override.
5. **Burn-in styling.** For a burned-in stream the style must be applied through libass
   (convert the spec to ASS style fields); say which spec fields libass cannot match, so
   KOW can mark them.

Decided 2026-11-03: the style store is the generic `/me/preferences/{key}` (done, moss 0.26.0). A person's several
saved styles live inside the one `subtitle-style` document; a separate collection is parked.

Original question, now answered: whether this is a general per-user preferences store (KOW would put
poster size and other appearance settings there too, and would rather have one generic
`/me/preferences/{key}` than one endpoint per feature), how it relates to the server-side
defaults in item 12, and whether burn-in counts toward `KOWNIP_TRANSCODE_MAX_CONVERSIONS`.
Depends on user accounts, which are in the spec.

## Order

10 unblocks the Add library drawer and nothing else, so it can go any time. 6 and 7 can follow in any order. 12 and 14 are
settings-registry items and need no new endpoint; the transcode work folder row will get a
directory picker once 10 lands.

19 follows user accounts (in the spec) and is independent of the rest. Prefer settling the generic per-user
preferences store in item 19 before adding any other per-user key.

## 21. Richer stream details: HDR, bit depth, audio profile

What KOW needs: the title page shows one playback line per episode, and wants it to say the notable
things, for example `4K · HEVC · Dolby Vision · TrueHD Atmos 7.1`. `Track` today has only `codec`,
`language`, `title`, `default`, `forced`, `channels`, `width` and `height`, so KOW cannot tell HDR10
from SDR, or Atmos from plain TrueHD.

Ask: add optional fields to `Track` in the media-file response:

- Video: `hdr_format` (`hdr10`, `hdr10plus`, `dolby_vision`, `hlg`; absent for SDR), `bit_depth`
  (whole number) and, for Dolby Vision, `dv_profile`.
- Audio: `profile` (for example `dts-hd-ma`, `truehd`, `eac3-joc`) and `atmos` (boolean, or
  `object_audio` if DTS:X should count too).

Nice to have: on the playback decision, say whether the video will be tone-mapped to SDR, so KOW can
say so quietly beside the line. Until these exist KOW shows resolution, codec and channels only.

**Status 2026-11-04:** built in moss (0.31.0): `hdr_format` (`hdr10`, `hlg`, `dolby_vision`) and `profile`
(`truehd`), stored at probe time; files probed earlier show them after a re-probe. Open: `bit_depth`,
`dv_profile`, `atmos`, `hdr10plus`, the `dts-hd-ma` and `eac3-joc` profiles and the tone-map note. They need a
change in the vod repo, whose public `Track` does not expose them.

## 24. Rows: filtered, sorted title lists across libraries

Status: wanted for the viewing app (Home, shortcut pages). Builds on section 18; discussed 2026-11-04.

What KOW needs: rows such as "Just added" or "Top rated" on Home, and the same rows narrowed by a shortcut
(for example Anime). Today `GET /api/v1/libraries/{id}/titles` is one library, ordered by sort title only, with
no sort parameter. Making the client query every library and merge the results is slow, breaks paging and
access filtering, and would have to be rebuilt in every client (web, Apple TV). Moss does the work.

Design: one primitive, a **query** = filter + sort + limit. Provider collections (section 18), system rows and a
user's shortcuts are all queries with a different owner. Nothing cross-library is stored; moss evaluates the
query at read time and applies the user's library access in SQL.

Asks, in priority order:

1. **Sort and filter on titles**, with a cross-library list (`GET /api/v1/titles`) alongside the per-library one.
   Sorts: `added_desc`, `release_desc`, `rating_desc`, `title`. Filters: `library_id`, `kind`, `tag`, `genre`,
   `year`, `collection_id`. A flat AND of these; no free-form query language. Needs an `added_at` on titles.
2. **Row templates.** Moss lists the rows it offers (`Just added`, `Top rated`, later `Continue watching`):
   each is an id, a title and a sort. A row can be fetched alone, with an optional filter applied on top
   (an intersection), so "Anime" plus "Just added" is not a stored collection. Shape, either of:
   `GET /api/v1/rows` then `GET /api/v1/rows/{id}?<filter>`, or `GET /api/v1/shortcuts/{id}/rows`.
3. **Shortcuts stored per user on the server** (`id`, `name`, `filter`, `pinned`, `position`), so every client
   sees them. KOW keeps them in the client today. Confirm whether shortcuts and the header's smart feeds are
   one concept with a "pinned" flag; KOW assumes yes. Only the filter is editable; every shortcut shows the
   same row templates.
4. **Section 18 stays**: a provider collection is the filter `collection_id = X`. System collections of
   kind `system` are not needed. Cross-library is allowed only for rows, not for stored collections.

Scale rules (design for 1M titles, not only 10k to 50k):

- The allowed filter and sort combinations are a closed list and each has an index: `(kind, added_at)`,
  `(library_id, added_at)`, a tag table indexed on `(tag, added_at)`, and so on. A filter that needs a sort of
  the matching rows is the first thing to break at scale.
- Cursor paging only; no `OFFSET`. Rows return `has_more`, not an exact total (a filtered `COUNT(*)` is a scan).
- Access filtering is part of the SQL, never a per-row check after the query.
- Full-text search stays its own index and is unaffected.

Caching, cheapest first:

1. The query is an index walk that stops at the page size. Measure before building more.
2. KOW caches rows client-side (react-query, a minute or two), so moving in and out of a page costs nothing.
3. Moss sends `ETag` and `Cache-Control: private, max-age=...`, with the ETag derived from per-library
   `updated_at` (bumped by scan, metadata refresh and access changes). A revalidation is a `304` without running
   the query. `private`, because results depend on the user's library access. Prefer `updated_at` over a single
   global counter: it needs no coordination between nodes.
4. A server-side result cache only if profiling says so. Key by filter, sort and the user's accessible library
   set (not the user id), so users with the same access share entries; invalidate on the same `updated_at`.
5. Per-user data (progress, watched, continue watching) stays out of shared caches and gets a short client window.

**Status 2026-11-04:** built in moss and merged to `main` (spec 0.30.0, pinned in KOW at 0.31.0):
`GET /api/v1/titles` (cross-library; sorts `added_desc`, `release_desc`, `rating_desc`, `title`; filters
`kind`, `library_id`, `tag`, `genre`, `year`, `collection_id`; cursor paging, `has_more`, access filtered in
SQL), the same `sort` on the per-library list, `GET /api/v1/rows` and `GET /api/v1/rows/{id}` (templates
`just_added` and `top_rated`, filter applied on top), `ETag` plus `Cache-Control: private, max-age=60` with
304, and per-user shortcuts (`GET`/`POST /api/v1/me/shortcuts`, `PATCH`/`DELETE .../{id}`; limits: 50 per
user). Open: the tag table is read-only and empty (no write API); the genre filter is not index-backed (a JSON
column, slow for rare genres); a `collection_id` filter is index-backed for `added_desc` only; no
`shortcuts/{id}/rows` endpoint (a client applies the shortcut's filter to `/rows/{id}`); Postgres and 1M-title
timing are untested. Old per-library cursors now answer 400 `invalid_cursor`.

Merged into moss `main` (spec 0.30.0). KOW's Home reads these rows.


## Worker detail on running tasks (2026-11-09)

Done: each `running_tasks` item of `GET /api/v1/admin/queue` has `started_at` and `subject` (what it works on, in words).
The Activity page does not draw single workers, so the worker's index is not needed.
