# The rows and the banner of Home

Preferences, Layout, Home has two settings for this. Hero Banner shows or hides the large title at the top of Home. Home Rows is one list
of every row that this person's Home can show. A tick says whether the row shows, and the handle at the right moves it. Each setting has a small
drawn Home that shows what it changes.

## Sub-features

- `hr-list` the list has each row that Home can show, by name, with a tick, and the handle is at the right edge.
- `hr-drag` a drag by the handle moves a row, and the page scrolls when the row is held near an edge. On a phone, a finger beside
  the handle scrolls the page and moves no row.
- `hr-tabs` an open Home in another tab has the new order at once.
- `hr-escape` Escape puts a held row back.
- `hr-keys` fast key moves all count, and moss stores the last order.
- `hr-refused` a save that moss refuses is taken back, with a message at the setting.
- `hr-paint` a reload never shows another order first.
- `hr-continue-off` the row goes from Home and keeps its place in the list, and the banner still offers the title to resume.
- `hr-all-off` with every row and the banner off, Home says so and leads to the settings. Reset brings everything back.
- `hr-hero-off` no banner in any frame, and no request that only the banner needs.
- `hr-matrix` banner, Continue Watching and order in each combination, on a new sign-in, at 1400 and 3440 px (390 px with `--phone`).
- `hr-requests` a custom order sends no more requests at the start.
- `hr-slow` a new browser with a slow moss shows rows with no names after 300 ms, and a fast one shows none.
- `hr-user` another user in the same browser has their own Home and sees no name of the first one.
- `hr-empty` a user with no library has the empty Home, with and without the banner.

## How to get to it (user POV)

- Select the account button, then Preferences, Layout, Home. On a phone: More, Layout.

## Driving it with verify-kownip

Preconditions:

- `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive home-rows
node --no-warnings $V drive home-rows --phone
```

- The journey adds 12 libraries, `Extra 01` to `Extra 12`, and a second user `onlyfilms`. They stay for a second drive of the same launch.
  Drive this journey last: `play-goes-on` and `portal-phone` look for the cards and libraries of a new install.
- The metadata of the new films comes from the TMDB stub. The journey waits a maximum of 4 minutes for it.
- **Proof.** `frames-*.json` (what Home drew in each frame of a load), `requests-*.json`, `stored-after-drag-*.json`, a screenshot of each
  step, and `PASS` in `steps.log` for both sizes.

## Gotchas

- The settings page and Home are two tabs of one browser. A page from `open()` is another browser, as another device is.
- The touches are real browser touches (CDP). They do not show what a real iPhone does.
