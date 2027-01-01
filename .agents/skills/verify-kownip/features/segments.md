# Segments tab of the Library settings

An admin chooses how kownip finds intros, recaps and credits, and fixes the times by hand. All of it is one tab of the
Library settings. The pages of a series, a title and a file open under that tab.

## Sub-features

- `seg-reach` Segments is the third tab of the Library settings and an item under Library, Settings in the side rail. It is
  not a side rail page of its own. The tab has the sections Detection, Libraries, Titles, Series with their own rule, and
  Community sources.
- `seg-scope` a library's mode (Off, New files, All files) and daily budget save at once, stay after a reload, and
  `GET /admin/segments/scope` has them.
- `seg-series` the title search opens a series. A rule other than "As the library" puts the series in the tab's list.
  On a phone, Back on a series goes to the tab; on a wide screen the link over the title does.
- `seg-edit` an intro set by hand shows as used and locked, and the viewer's `GET /items/{id}/segments` has it. Reset
  removes the edit and the lock.
- `seg-title` the "…" menu of an episode has "Intro/Credits" for an admin, and the series' More menu has
  "Intro/Credits" (this map said "Intro and credits…" until 2026-12-17). The dialog
  "Intro/Credits" shows the episode's times. Check this episode and Check the entire series
  start a `segments.now` job, and the dialog follows it. The automatic choice changes the series' rule. Set times or Change times opens the "Change times" editor in the same dialog: a timeline per segment with a strip of frames, edges to drag, and 1-second steps.
- `seg-old-links` `/segments`, `/segments/settings` and `/segments/files/:id` open the same pages under the tab. The query is kept.

## How to get to it (user POV)

- Wide screen: Server Settings, Library, the Settings button, then Segments in the side rail or the tab strip.
- Phone: More, Server Settings, Library, the settings button on the title row, then the Segments chip.
- From a search in the app for a setting of detection (not driven: see [search-admin.md](./search-admin.md)).
- From a title: the "…" menu of an episode (on a phone: the episode, then More), or the More menu of a series.
- An old `/segments` bookmark.

## Driving it with verify-kownip

Preconditions:

- A run from `launch --fresh`: the journey changes segments, and it refuses a copy of your data. `doctor` is all `ok`.
- Acquisition does not matter.

```sh
node --no-warnings $V drive segments
node --no-warnings $V drive segments --phone
```

- The mode is the radio group `Shows: files that detection reads`; the budget is `Shows: daily budget in GB`.
- The journey puts back each value it changes, so it can run again in the same run. After a failed drive, `stop` and `launch --fresh`.
- **Proof:** `PASS` in `steps.log`; `seg-scope.library.json` has `mode: new` and 20 GB; `seg-edit.viewer-segments.json` has
  the intro from 2000 to 8000 ms; `seg-title.job.json` is a completed `segments.now` job with the key `file:<id>`; the `seg-*.png` shots show the tab, the list and the file.

## Gotchas

- Use `Breaking Bad`, not `Test Show`: moss's search does not find `Test Show` in a fresh run (2026-12-14).
- Click the radio of an option, not its text: the input lies over the text and takes the click.
- In `seg-title` the job checks no file and the dialog says so: ffmpeg gets no frames from the end of a 20 second
  test file. The step proves the queue and the dialog, not detection.
- Not driven: what detection finds (the 20 second test files have no intro), "Detect now" on the portal's pages, the Detection settings (they
  apply after a restart), the community sources (they need the network), and the button in the player.
- The tab's layout at each width is in [settings-pages.md](./settings-pages.md).
