# KOW backlog

Older items that are not important yet and have no GitHub issue. **Add nothing here:** new work is an issue with the label
"not planned". When you start on an item, file an issue for it and delete it here (`../../.agents/notes/git-and-flow.md`).

Order is not priority. Claims are from docs written at different dates; the code wins, so check before acting.

## Adding multiple themes

Let KOW switch between looks, starting with the glass base and the flat-black
theme, and possibly the original (data terminal) look. A theme would be a set of
values behind `data-theme`, covering colour roles, surface treatment (blur, radius,
edge, backdrop) and control shape. The glass theme could fall back to the flat
surface when `backdrop-filter` or transparency is unavailable.

Concepts, prototype folders, tokens and open questions: `design/THEMES.md`.

Gate: a tokens document that holds values per theme (the stack decision F3 is made). Prototype folders: `design/THEMES.md`.

## Playback (ask the user first: no playback features without asking)

- **Playback defaults from the user's settings** (planned 2026-11-04; moss side done in 0.28.0, pinned). The
  `playbackDoc.ts` helper and `SubtitleChoosing.tsx` exist; the rest was not found in code: Settings → Playback
  controls for the five fields (`audio.language`, `audio.remember_volume`, `subtitles.mode`, `subtitles.language`,
  `autoplay_next_episode`), title-page track preselect, poster Play with no `preferences` in the request, autoplay on
  episode end, server name in the header. Decided: precedence is the request's `preferences`, then the user's
  `playback` document, then the server default; `foreign_only` = show subtitles only when the chosen audio is not in
  the subtitle language; autoplay is read by KOW, not moss. Gate: a user with `audio.language: ja` and
  `subtitles.mode: foreign_only` gets English audio and no subtitles on an English film, and Japanese audio with English
  subtitles on a Japanese film.
- **Player controls glass look** (H5). Prototype in `liquid-glass-player/` (the outer kownip folder); chosen look recorded in the player glass
  button spec. Open: shader cost versus a CSS `backdrop-filter` baseline (measured 2026-10-30 on an M1 Pro only, 75 fps;
  about 770 texture reads per pixel and 1.5 GB/s of texture upload windowed, so nothing is known for phones or
  integrated GPUs), button size on a phone, keyboard and focus styles, reduced-transparency fallback. Gate: measured on a
  real low-end phone before adopting.
- **Watch Party: "Tap to sync" lands at once** (found 2026-11-21). A browser that blocks all autoplay (Firefox
  "Block audio and video") shows "Tap to sync with the room". The tap plays from the paused position for about 2 s,
  then catches up (6–7 s in total). The tap should seek to the room position before `play()`, or land at once.
  Gate: a Firefox guest with `media.autoplay.default = 5` is within 100 ms of the host 5 s after the tap, and plays
  no frames from the old position.

- **Watch Party: the host re-lands at the start** (found 2026-11-23). The host's first start is cold and often
  30 to 40 ms off, above `FIRST_START_TOL` (30 ms), so the host pauses and re-lands about 1.5 s after Play. Guests
  are then up to 3 s off until about 4.6 s. Seen in every room of the Safari L8 run (Chrome host), and in some
  Chrome-only rooms. The 20 s median still passes (Safari guest 35, 7 and 15 ms). Gate: in 10 rooms (Chrome host,
  Safari and Chrome guests), no host pause in the first 5 s and the max offset after 1 s stays under 100 ms.

## Client

- **Home header overflows on narrow screens.** In Safari at 390px, header controls extend past the viewport.
  Gate: verify the header fits and remains usable at that width.
- **Shortcut pages as mini home pages.** `HomeBody` (`embedded` and `hero` props) was extracted for it; nothing uses the
  embedded mode. Design what a user can customise (rows, hero on or off, filters) before building.
- **Continue watching per library or filter.** moss's `continue-watching` has only `limit`; ask for a `library_id`
  (and filter) parameter before shortcut pages need it.
- **Admin-curated collections as a Home row.** Needs moss 14.4 (`../../docs/backlog.md`); decide audience and library
  model there first.
- **Cards are not links** (`PAGES.md`).

## Admin

- Libraries mobile card list has no sort control.
- Settings: time format, table density, reset of table layouts (`PAGES.md`).
- Users: Profile page and header account menu still mocked (`AUTH.md`); not checked since. Roles: issue #16.

## Requests to moss still open (`MOSS-REQUESTS.md`)

Per its status line: 7 (library settings, a discussion), 14 (remote connections, watch folders, scan on startup, image pre-download, purge grace, log retention, backup schedule),
18 (collection artwork, cross-library status), 19 (burn-in setting, capability report, per-device override), 21 (richer
stream details: `bit_depth`, `dv_profile`, `atmos`, `hdr10plus`), 24 (genre not index-backed, tag table empty, no
`shortcuts/{id}/rows`, Postgres and 1M timing untested) and running-task worker detail (`worker`, `started_at`, `label`).

## Flaky tests in the full kow run

`npm test` (all workspaces, parallel) sometimes fails tests that pass when their file runs alone. Seen on 2026-12-03:
`Apps.test.tsx` (a confidential app shows its secret once), `Jobs.test.tsx` (empty list), `Login.test.tsx` (signing in
opens the page that was asked for) in one run; 43 tests in `PlayerHost`, `Libraries`, `Naming`, `SchedulerPages` and
`HomePage` in another. A second full run passed each time. The cause is not known yet; likely a wait or timeout that
holds on an idle machine but not under the full parallel load. Find the cause per test (do not raise timeouts or add
retries to hide it).

Gate: the full `npm test` passes five runs in a row on a loaded machine; each fix names its cause.

## Dashboard test fixtures

- Some Dashboard test fixtures are untyped. Type them against the spec.

## Random exploration with Bombadil, and a TLA+ model of Watch Party sync

Parked by the user on 2026-12-10, after a trial. Two separate ideas:

- **Bombadil** (`@antithesishq/bombadil`, tried at 0.8.1) clicks through the real app at random and checks rules
  that must always hold. Use it for a few minutes on a new page before a merge, and each night on the admin portal.
  Keep it out of `make check`, because its runs are random. It does not replace Playwright: it drives one Chrome, with
  no touch, Safari or Firefox. It found a job with no name on the Dashboard (fixed since).
  - Setup that worked: a production build on the private moss of the `verify-kownip` skill, `--cookie` for the
    sign-in, a list of routes to jump to, and more clicks than reloads. The defaults on the dev server found nothing.
  - Rules to start with: no uncaught error, no sideways scroll, no blank page, loading ends, no `undefined` or `NaN` on
    screen. Ignore the release format named "ATMOS (undefined)".
  - Safety: the trial refused all writes. Before a run that can write, use a disposable copy with no real media
    folder, because random clicks can delete files.
  - Not tried: title pages and the player (the library was empty), and saving.
  - Gate: with the `db.backup` label missing, a run fails on it; with the label added, a 4 minute run on the admin
    portal is clean at 1280 and 390 px. Remove the tool if it finds nothing new in a month.
- **TLA+ for Watch Party sync.** Model a host, two guests and delayed messages, with play, pause, seek, leave and
  reconnect. It tries every order of events in the model, so it checks the design and not the code.
  Gate: TLC passes the rule "once messages stop, every connected guest who follows the host has the host's latest
  state", and fails when the model's check for old messages is removed.
