# Settings pages at every width

Every settings page (the admin's Settings, Playback, Library settings, Jobs settings, Developer and Security, and the viewer's Preferences) shows rows of a setting's name and its control. Each tab lays out cleanly at
ultrawide, desktop and phone width. On a wide screen the page keeps its width (`--set-page-w`, 1200px, times the page zoom `--hero-scale` since #77: 1344px at 2560) and sits in the
middle, so a control stays near its name. A Preferences section marked narrow (Sign-in & security) keeps 720px.

## Sub-features

- `set-pages-admin` each admin settings page and each of its tabs (with Advanced on, so every setting is listed) at
  2560x1080, 1440x900 and 390x844: no script error, no 5xx, no error panel, no sideways scroll; no row past the page; no
  control over its text or outside its row; no text that spills out of its box (an option that wraps in a fixed height).
- `set-pages-prefs` the same for each Preferences section, found from its navigation links, and each of its tabs.
- `set-pages-width` the `.kow-set-page` is at most its own max width; where the column is wider, it is centred (left
  and right gaps within 2px); where it is narrower, it fills the column.

## How to get to it (user POV)

Admin: the side rail's Settings, Playback, Developer, and the Settings button on Library and Jobs. Viewer:
the account menu's Preferences, then each section in its side navigation. Each page has tabs (General, Sign-in, Logs;
Playback, Transcoding; and so on).

## Driving it with verify-kownip

Preconditions:

- A run from `launch` (a copy of the data) or `launch --fresh`. `doctor` is all `ok`.
- No other data needed: the journey finds the tabs and the Preferences sections on the page.

```sh
node --no-warnings $V drive settings-pages   # about 2 minutes, 72 states
```

- Pages are `ADMIN_PAGES` in `journeys/settings-pages.mjs`. A new admin settings page goes in that list. Tabs and
  Preferences sections are found by role (`tab`) and by link (`#/preferences/...`), so new ones are driven unasked.
- Each state is shot full height as `<who>-<device>.<page>[.<tab>].png` with its `.aria.txt`. `gallery.html` puts the
  three widths of each state side by side: open it to judge the layout by eye.
- `problems.json` lists every problem found. The journey fails at the end if it is not empty, so one run reports all
  of them.
- **Proof:** `PASS` in `steps.log`, `problems.json` is `[]`, and the gallery shows each page centred at 2560.

## Gotchas

- The checks are by geometry, so they find a layout fault on any page without a list of what to look for. The control
  (2026-12-14): with the narrow-width rules for `.kow-segmented` in `kow/packages/shared/src/components/Settings.css` removed, the journey fails on
  three real faults, so the checks are not blind.
- 2026-12-14, fixed: at phone width the Subtitle Default Mode choice (off, forced_only, foreign_only, always) ran
  12px past its card, and the Sign-in Methods and Poster size options wrapped to two lines in a one-line height. In a
  settings row under 860px a choice now fits its row and an option can take two lines (`kow/packages/shared/src/components/Settings.css`, not the admin one).
- Preferences keeps a switch's label for screen readers only (1px, clipped). The spill check skips text that is not
  seen.
- At phone width the page scrolls inside the app shell, not the document, so a "full height" shot is one screen. The
  geometry checks cover the whole page; the shot shows only its top.
- The area fades when the tab changes (220 ms in, 150 ms out). The journey waits 500 ms after the network is idle before a
  shot.
