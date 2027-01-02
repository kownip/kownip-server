# Title page buttons and menus

On the page of a film, a series or an episode every button does what it names, and every entry of the "…" opens what it
names: a dialog, a page, a download or a toggle. The page has the "…" twice, in the bar at the top and beside the large button, with the same
entries. A choice (Audio, Subtitles, and Video with more than one file) is an entry with a list of its own: exactly one row is checked when it
opens, and after each pick exactly the picked row. This holds for a viewer and for an admin (who has more entries), on desktop and on a phone
(where the title is a sheet).

## Sub-features

- `ta-film-<viewer|admin>` the film's page (`Track Test`): both "…" have the same entries.
  - `ta-film-audio` Audio in the "…": one row per track (English E-AC-3 5.1, English AC-3 2.0, French AAC 2.0). Each
    row is picked once; after each pick only that row is checked. The two English tracks are picked one at a time
    (the choice is keyed by track number, not language).
  - `ta-film-subtitles` Subtitles in the "…": Off, English, English · forced; the same one-checked rule.
  - `ta-film-video` with one file there is no Video entry.
  - `ta-film-more-<who>` every entry without a list. Viewer: Set Watched (toggle), Download, File Info, Report a Problem. Admin also:
    Manage Files, History, Edit, Delete (each a dialog; Delete is cancelled).
  - `ta-film-play` Play starts the player; Back returns to the title page.
- `ta-series-<who>` the series' page (`Test Show`): Play S1·E1, both "…" the same, the season chip, and every entry (viewer: Set Watched: whole show,
  Report a Problem; admin also Manage Episodes, History, Intro/Credits, Edit, Delete).
- `ta-episode-<who>` the episode's row (desktop: its Subtitles menu, and its own menu with Play From Beginning, Set Watched, Details, Download, Report a
  Problem; admin also Intro/Credits and Delete) or its page (phone: both "…" the same, and every entry).
- `ta-from-search` from search, a held title (Breaking Bad) opens its page. There is no details dialog in between.

Request, its options and Cancel Request are in [search-request.md](./search-request.md): a fresh run has
acquisition off, so the title page has no request entries.

## How to get to it (user POV)

Search or browse to a title, open it, and use the large button and the "…" (More Actions). On a phone, tap an episode to open its page.

## Driving it with verify-kownip

Preconditions: a run from `launch --fresh`, with moss and kow at or after PR #78. `makeTracksMovie` adds `Track Test`
(three audio tracks, two English subtitle files) to `Films`.

Run `drive title-actions` and `drive title-actions --phone`. A failed check is collected and the journey goes on, so
one run lists every failure; it fails at the end on `ta-failures.json`. Evidence per menu: `<id>.menu` (screenshot and
ARIA), `<id>.rows.json`, `<id>.after-pick-<n>.json`, `<id>.entries.json` (each entry and what it opened), and a
`<id>.dialog` or `<id>.page` capture for each entry.

Last result: desktop and `--phone` pass (2027-01-02).

## Gotchas

- `ta-film-play` needs a person who is in no Watch Party room. In a room, Back from the player goes to the Watch Party page and the
  film goes on there. `drive` takes both people out of their room before each journey.
- Escape on the title page itself goes back (closeTitle). Before PR #78 a stray Escape left the page for
  `about:blank`. The journey presses Escape only while a menu or another dialog is open.
- On a phone the title page is itself a dialog, so a new dialog is "one more dialog than before", not "a dialog".
- After Play From Beginning the mini player stays, and it moves into the dialog that opens next. Its Close comes after the Back or Close of that dialog.
- App bug fixed 2027-01-02: File Info was a dialog of its own make, and its Escape also closed the sheet under it on a phone. It is a `TitleDialog` now.
- App bug fixed by PR #78 (2026-12-17): both English audio rows were checked together, and the second English track
  could not be picked (the choice was keyed by language).
