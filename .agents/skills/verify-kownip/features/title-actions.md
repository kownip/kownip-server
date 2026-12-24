# Title page buttons and menus

On a film's or a series' title page every button does what it names, and every entry of every menu opens what it
names: a dialog, a page, a download or a toggle. In a choice menu (Video, Audio, Subtitles, an episode's Subtitles)
exactly one row is checked when it opens, and after each pick exactly the picked row is checked. This holds for a
viewer and for an admin (who has more entries), on desktop and on a phone (where the title page is a sheet and an
episode opens its own sheet).

## Sub-features

- `ta-film-<viewer|admin>` the film's page (`Track Test`): the title button opens the details dialog (on the title
  page it has no Open link), Set Watched toggles and toggles back.
  - `ta-film-audio` the Audio menu: one row per track (English E-AC-3 5.1, English AC-3 2.0, French AAC 2.0). Each
    row is picked once; after each pick only that row is checked. The two English tracks are picked one at a time
    (since PR #78, 2026-12-17: the choice is keyed by track number, not language).
  - `ta-film-subtitles` the Subtitles menu: Off, English, English · forced; the same one-checked rule.
  - `ta-film-video` the Video field: with one file it is a static group, not a menu.
  - `ta-film-more-<who>` every More actions entry. Viewer: Get Info, File info, Download, Report a problem. Admin also:
    Manage Files, History, Edit, Delete (each a dialog; Delete is cancelled).
  - `ta-film-play` Play starts the player; Back returns to the title page.
- `ta-series-<who>` the series' page (`Test Show`): Play S1·E1, Set Watched: whole show (toggle), Collapse/Expand hero, the
  season chip, and More actions (viewer: Get Info, Report a problem; admin also Manage Episodes, History,
  Intro/Credits, Edit, Delete).
- `ta-episode-<who>` the episode row (desktop) or the episode sheet (phone): its Subtitles menu (one checked after each
  pick) and every entry of its menu: Play from beginning (page), Set Watched (toggle), Details, Download, Report a
  problem; admin also Intro/Credits and Delete (cancelled).
- `ta-details-open` from search, a held title (Breaking Bad) opens the details dialog, and its Open link opens the
  title page.

Request…, Quick request and Cancel request are in [search-request.md](./search-request.md): a fresh run has
acquisition off, so the title page has no request entries.

## How to get to it (user POV)

Search or browse to a title, open it (the details dialog, then Open), and use the buttons under the title and the
More actions menu. On a phone, tap an episode to open its sheet.

## Driving it with verify-kownip

Preconditions: a run from `launch --fresh`, with moss and kow at or after PR #78. `makeTracksMovie` adds `Track Test`
(three audio tracks, two English subtitle files) to `Films`.

Run `drive title-actions` and `drive title-actions --phone`. A failed check is collected and the journey goes on, so
one run lists every failure; it fails at the end on `ta-failures.json`. Evidence per menu: `<id>.menu` (screenshot and
ARIA), `<id>.rows.json`, `<id>.after-pick-<n>.json`, `<id>.entries.json` (each entry and what it opened), and a
`<id>.dialog` or `<id>.page` capture for each entry.

Last result: desktop passes (2026-12-23), `--phone` passes (2026-12-19).

## Gotchas

- `ta-film-play` needs a person who is in no Watch Party room. In a room, Back from the player goes to the Watch Party page and the
  film goes on there. `drive` takes both people out of their room before each journey.
- Escape on the title page itself goes back (closeTitle). Before PR #78 a stray Escape left the page for
  `about:blank`. The journey presses Escape only while a menu or another dialog is open.
- On a phone the title page is itself a dialog, so a new dialog is "one more dialog than before", not "a dialog".
- On a phone a mouse click on Open in the details bottom sheet does nothing (the sheet's drag handle is on the card
  head, `RequestCard.tsx:198`); a tap works. The journey taps.
- Search does not find titles that have no metadata match (`Test Movie`, `Track Test` on a fresh run); `ta-details-open`
  uses Breaking Bad.
- File info opens a dialog with no accessible name (the ARIA shows `dialog ""`), on desktop and phone.
- App bug fixed by PR #78 (2026-12-17): both English audio rows were checked together, and the second English track
  could not be picked (the choice was keyed by language).
