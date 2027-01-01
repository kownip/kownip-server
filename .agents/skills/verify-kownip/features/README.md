# kownip verification map

This folder is the maintained list of what kownip does for a user and what proves that it works. Read this index,
then use the feature file as the recipe. The map covers search, the Home layout on wide windows, the ultrawide layout, the settings pages at every width, the Segments tab, the Reduce motion preference, the opening animation, the calendar, player seeking, the page scroll under the mini player, the Player settings page, the player subtitle size, the player's quality names and PGS subtitles, the player's debug info, the acquisition switch, what the app hides while acquisition is off, reporting problems to the admin (issues), signing in a device with a code, a 4K film from Usenet on demand on a new server, films, seasons, episodes and anime downloaded from Usenet into a
library on a real server (kn-dev), the admin Insights page, every button and menu of a title page, every control of
the player, and the one place of an account in a Watch Party room. The Usenet features use a new title each run and delete the previous one (SKILL.md, A real server). Add other features with the same shape.

## Baseline preconditions

These are for a run on a copy of the data. A run from `launch --fresh` or `launch --usenet` has its own data (SKILL.md, Launch).

- A run from `launch` that `doctor` reports as ready. Never drive the developer's own servers (8080, 5174, 4174).
- The copied data has the libraries `Anime`, `Documentaries` and `Silver Screen`, the series
  `Frieren: Beyond Journey's End` (in `Anime`) and the movie `The Biggest Little Farm: The Return` (in
  `Documentaries`). If `.data` changes and one of these is gone, the journey fails at the first step that needs it.
  Then choose a new title and change the journey and this list together. These names are for the search journeys:
  `reduce-motion` needs no title by name, only a Home hero with two titles and a shelf of posters.
- The viewer from `launch` can see every library. The admin is `admin`.
- The real TMDB key is in `~/.config/moss-tmdb-key` for online search.

## Driving conventions

- Start each journey from a fresh signed-in page (`drive` gives one). Use `open('admin')` for admin-only parts.
- kow uses the hash router: a route is after `#` (`/app/#/search?q=...`). Use `app(route)`.
- Prefer roles and accessible names. Each feature file names the handles that are not accessible.
- Wait for the element or the API answer, never for a fixed time. Search waits 180 ms after typing.

## Proof and failure reporting

- Each step saves its evidence with the sub-feature id as the label prefix.
- Record the run id, the journey and the viewport with the result.
- A step that cannot run (no TMDB key, no admin) is reported as not verified, with the reason. It is never
  reported as verified through another entry point.
- A journey that fails on an app bug stays failing. The bug goes in Gotchas with its date and cause.

## Feature entry contract

Each feature file starts with an H1 and one paragraph on what the user sees. Then four H2 sections in this order:
`Sub-features`, `How to get to it (user POV)`, `Driving it with verify-kownip` (starts with `Preconditions:`), and
`Gotchas`.

## Features

| Feature | File | Journey | Status |
|---|---|---|---|
| Keyboard focus ring only after an arrow key or Tab | [keyboard-ring.md](./keyboard-ring.md) | `keyboard-ring` | passes (2026-12-17, `launch --fresh`) |
| Search pane on Home | [search-pane.md](./search-pane.md) | `search-pane` | passes (2026-12-17) only after a reindex of the copied search index: the copy had no library rows (app gap, see its Gotchas) |
| Search page | [search-page.md](./search-page.md) | `search-page` | passes (2026-12-17) |
| A title no library has: the request card | [search-request.md](./search-request.md) | `search-request` | passes (2026-12-17, after `req-cancel` was fixed) |
| An outside result with the name and year of a library title without metadata | [search-namesake.md](./search-namesake.md) | `search-namesake`, and `search-namesake --phone`, after `launch --fresh` and `set-acquisition` | passes, desktop and `--phone` (2026-12-24) |
| Server Settings results for an admin | [search-admin.md](./search-admin.md) | `search-admin` | passes (2026-12-17) |
| Search at phone width | [search-phone.md](./search-phone.md) | `search-phone --phone` | passes (2026-12-17) |
| Home on wide windows: margins, hero under the bar, scale with the window | [home-layout.md](./home-layout.md) | `home-layout` | passes (2026-12-17) |
| The rows of Home, their order, and the banner | [home-rows.md](./home-rows.md) | `home-rows`, and `home-rows --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| The badges on posters: their settings, and the first paint of Home with the badges, the banner off and a custom order | [poster-badges.md](./poster-badges.md) | `poster-badges`, and `poster-badges --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| Calendar: add series, month, week and list, the settings and the switch, 1024 to 3440 px and phone | [calendar.md](./calendar.md) | `calendar`, then `calendar --phone` | passes, desktop and `--phone` (2026-12-19) |
| The opening animation of a fresh start | [opening.md](./opening.md) | `opening`, and `opening --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-31) |
| Reduce motion: only fades, desktop and phone | [reduce-motion.md](./reduce-motion.md) | `reduce-motion`, and `reduce-motion --phone` | passes, desktop and `--phone` (2026-12-17) |
| Player seek interval and all seek methods | [player-seek.md](./player-seek.md) | `player-seek`, and `player-seek --phone`, after `launch --fresh` or on a copy | passes, desktop and `--phone`, after `launch --fresh` (2026-12-24) |
| The page scrolls under the mini player, and a drag moves the card | [mini-player-scroll.md](./mini-player-scroll.md) | `mini-player-scroll`, and `mini-player-scroll --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| The mini player stays in sight and in use over a sheet and a dialog | [mini-player-sheet.md](./mini-player-sheet.md) | `mini-player-sheet`, and `mini-player-sheet --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| A player or a title opened by a link is left without leaving kownip | [player-leave.md](./player-leave.md) | `player-leave`, and `player-leave --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| What the player says when a stream does not start | [player-refused.md](./player-refused.md) | `player-refused`, and `player-refused --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| Transport stream files (`.ts`, `.m2ts`) play from start to end | [ts-files.md](./ts-files.md) | `ts-files`, after `launch --fresh` |
| Addresses that name no page, Back after a search result, and the name and the place of a player opened by its address | [addresses.md](./addresses.md) | `addresses`, and `addresses --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| Play goes on at the saved place, and the next episode keeps the subtitles and the speed | [play-goes-on.md](./play-goes-on.md) | `play-goes-on`, and `play-goes-on --phone`, after `launch --fresh` | passes, 1400, 3440 and `--phone` (2026-12-23) |
| Continue watching and the title page tell the truth: a deleted file, a replay, the season count, a title that is not shared | [title-truth.md](./title-truth.md) | `title-truth`, and `title-truth --phone`, after `launch --fresh` | passes, 1280 and `--phone` (2026-12-23) |
| My Requests in the side rail and the account menu | [my-requests-rail.md](./my-requests-rail.md) | `my-requests-rail`, after `launch --fresh` | passes, 1400, 3440 and 390 in one drive (2026-12-23) |
| The tips of the collapsed side rail are whole, at every height | [rail-tips.md](./rail-tips.md) | `rail-tips`, after `launch --fresh` | passes, app and portal at 1400x900, 1400x420 and 3440 (2026-12-23) |
| A closed or reloaded page ends its playback session | [player-session-end.md](./player-session-end.md) | `player-session-end`, and `player-session-end --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| Liquid glass of the player's buttons: what it draws and when, its settings, and each way back to the plain buttons | [player-glass.md](./player-glass.md) | `player-glass`, and `player-glass --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| The controls of the glass, blur, badge and Home settings stay under the finger that uses them | [settings-still.md](./settings-still.md) | `settings-still`, and `settings-still --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
| Player settings: Video and Audio rows that work, and the player following them | [player-settings.md](./player-settings.md) | `player-settings` | passes, desktop and `--phone` (2026-12-17, after the phone tap on Open) |
| Player subtitle size against the picture when the window changes shape | [player-subtitle-size.md](./player-subtitle-size.md) | `player-subtitle-size` | passes (2026-12-17) |
| Links and buttons of bottom sheets with a mouse in a narrow window | [sheet-mouse.md](./sheet-mouse.md) | `sheet-mouse` | passes (2026-12-23) |
| Player quality names (4K, Original tag) and PGS subtitles drawn in the browser | [player-quality-pgs.md](./player-quality-pgs.md) | `player-quality-pgs` | passes, also `--phone` (2026-12-23) |
| Player debug info: the Other settings tab and the panel, desktop and phone | [player-debug-info.md](./player-debug-info.md) | `player-debug-info`, and `player-debug-info --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-17, after `Direct stream` was allowed) |
| One place for an account in a Watch Party room: three pages of one person | [party-one-place.md](./party-one-place.md) | `party-one-place`, after `launch --fresh` | passes (2026-12-19) |
| The start of a Watch Party room: who is ready, Play now, and a removed person who stays out | [party-ready.md](./party-ready.md) | `party-ready`, after `launch --fresh` | passes (2026-12-26) |
| The Watch Party page on a phone: what plays is the first card of the queue, with Join | [party-queue-phone.md](./party-queue-phone.md) | `party-queue-phone`, after `launch --fresh` | passes (2026-12-24) |
| The ways out of a Watch Party room, the live list of rooms, Resume, a link and a reload, no library, Back on a phone | [party-leave.md](./party-leave.md) | `party-leave`, after `launch --fresh` | passes (2026-12-23) |
| A swipe down on the drawer of a Continue watching card, at any moment | [episode-drawer-swipe.md](./episode-drawer-swipe.md) | `episode-drawer-swipe` | passes (2026-12-20) |
| Page tabs of Requests, Downloads and Jobs on a phone (line tabs) | (in the journey) | `section-nav --phone` | passes (2026-12-19) |
| The admin portal on phones and small tablets: a turn, page links, narrow cards, Back with a menu open | [portal-phone.md](./portal-phone.md) | `portal-phone`, after `launch --fresh` | passes (2026-12-23) |
| Folder tabs of Preferences, Player on a phone | (in the journey) | `folder-tabs --phone` | passes (2026-12-19) |
| Settings pages at ultrawide, desktop and phone: layout, width, no errors | [settings-pages.md](./settings-pages.md) | `settings-pages` | passes (2026-12-17, after the page cap was scaled by the page zoom) |
| Ultrawide: Home and title heroes as the page backdrop, 2560x1080 and 3440x1440 | [ultrawide.md](./ultrawide.md) | `ultrawide`, `ultrawide --webkit`, then the Safari pass in the file | passes in Chrome and WebKit (2026-12-17, after the Home blur area and the card click were fixed); Safari pass done by hand (2026-12-14) |
| Segments tab of the Library settings, desktop and phone | [segments.md](./segments.md) | `segments`, and `segments --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-17) |
| The acquisition switch (off, on, off) | [acquisition.md](./acquisition.md) | `acquisition`, after `launch --fresh` | passes (2026-12-17, after the `admin/downloaders` route and the `Not monitored` wording) |
| Nothing of acquisition while it is off, desktop and phone | [acquisition-hidden.md](./acquisition-hidden.md) | `acquisition-hidden`, and Bombadil `fuzz acquisition-off`, after `launch --fresh` | passes (2026-12-17, after the viewer series More menu and the `DENY` words); Bombadil fuzz not run on 2026-12-17 |
| Admin Insights: a play is recorded and every tab lays out at three widths | [admin-insights.md](./admin-insights.md) | `admin-insights`, after `launch --fresh` | passes (2026-12-17) |
| Admin: one user's page, every tab at four widths, edit, disable | [admin-user.md](./admin-user.md) | `admin-user`, after `launch --fresh` | passes (2026-12-17, after the zoom-aware geometry checks) |
| Admin Libraries cards: a running job in the header, read-only details, desktop and phone | [library-cards.md](./library-cards.md) | `library-cards`, and `library-cards --phone` | passes, desktop and `--phone` (2026-12-17) |
| Issues: report a problem with a title or a playback error, and the admin reads it | [issues.md](./issues.md) | `issues`, and `issues --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-17) |
| Device sign-in: approve a TV with a code in Preferences, desktop and phone | [device-sign-in.md](./device-sign-in.md) | `device-sign-in`, and `device-sign-in --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-17) |
| Restart prompt: a setting that needs a restart shows a prompt on every admin page; Restart now restarts moss in place | [restart-prompt.md](./restart-prompt.md) | `restart-prompt`, and `restart-prompt --phone`, after `launch --fresh` (a fresh launch for each drive) | passes, desktop and `--phone` (2026-12-17) |
| Home waits for a title's first metadata lookup, then fills in live | [home-waits-for-lookup.md](./home-waits-for-lookup.md) | `home-waits-for-lookup`, after `launch --fresh` | passes (2026-12-17, after the stub restarts from the run's own binary) |
| A new server gets a 4K film on demand and plays it (Chrome, WebKit) | [watch-on-demand-4k.md](./watch-on-demand-4k.md) | `watch-on-demand-4k`, after `launch --usenet`; `VERIFY_BROWSER=webkit` for Safari's engine | fails (2026-12-17, Top Gun: Maverick): no grab, the request search wanted nothing although 90 releases fit (app bug, Gotchas); passed in Chrome and WebKit on 2026-12-14; Safari is checked by hand |
| A server downloads one requested 4K film from Usenet into a library (a new film each run; the previous one is deleted): grab, check, download, import, counts, Insights, search, play | [download-movie-usenet.md](./download-movie-usenet.md) | `server/download.py` (`pick`, `cleanup`, `baseline`, `request`, `watch`, `verify`) and `server/play.mjs`, against kn-dev (not a `launch` run) | passes on kn-dev (2026-12-17, Jurassic Park): verify 23/23, play 10/10 |
| A server downloads a season pack, single episodes and absolute-numbered anime episodes from Usenet (a new series each run): folders, names, episode match, owned on the title page, play | [download-show-usenet.md](./download-show-usenet.md) | `server/download_show.py` and `server/play.mjs` (`VERIFY_EPISODES`), against kn-dev | fails on kn-dev (2026-12-17, The Bear, Mushoku Tensei): verify 27/42 on three app bugs (Gotchas), play 11/11 |
| The player's opening: the big button and the controls do not flicker | [player-opening.md](./player-opening.md) | `player-opening`, after `launch --fresh` | passes (2026-12-17) |
| Title page: every button and menu entry, one checked row after each pick, viewer and admin, desktop and phone | [title-actions.md](./title-actions.md) | `title-actions`, and `title-actions --phone`, after `launch --fresh` | passes on desktop; `--phone` fails at `ta-episode-admin.more.delete` (2026-12-17 app bug, Gotchas) |
| Player: every control, key, Playback settings row, the mini player, episode steps and the error card | [player-controls.md](./player-controls.md) | `player-controls`, and `player-controls --phone`, after `launch --fresh` | passes, desktop and `--phone` (2026-12-23) |
