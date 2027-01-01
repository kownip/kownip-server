# Nothing of acquisition while it is off

With acquisition off (a fresh install), kownip is a plain media server. No page, menu, dialog, chip, status or
link shows anything that only acquisition uses: no requests, releases, downloads, indexers, monitoring, quality
profiles, titles or episodes that the server does not hold, or "downloaded" counts. Every page still lays out
cleanly at desktop and phone width. The switch itself (Settings, General, Acquisition) stays, since it turns the
feature on. `acquisition.md` covers the switch; this file covers what the app shows while it is off.

## Sub-features

- `hidden-pages` every page of the app and the admin portal, as an admin and a viewer, at 1280x800 and 390x844:
  no acquisition text, no error panel or `Not found`, no sideways scroll, no script error, no 5xx, and no request
  to an acquisition route or to online search (`ASK`, the routes of `src/server/app_tests_acquisition.rs`).
  Settings are checked in Advanced mode, so every setting is listed.
- `hidden-gone` the acquisition pages of the portal (`ACQUISITION_ROUTES` in
  `kow/apps/app/src/admin/AdminRoutes.tsx`) show `Not found`, cleanly.
- `hidden-discover` a request card link, `#/discover/<id>`, goes to Home.
- `hidden-menus` the More menu of a movie and a series has no acquisition item and no divider left at an edge or
  doubled. A viewer's series page has a More menu with Get Info and Report a problem (since 2026-12-17; before, it had no More button).
- `hidden-pane` the search pane on Home has no `My Requests` chip.
- `hidden-control` with acquisition on, the same scanner finds acquisition text on search, the series page, the
  admin navigation, Settings, the movie menu and the pane. Without it, a blind scanner would pass.
- `hidden-explore` Bombadil explores at random (clicks, typing, scrolling, Back, jumps to routes) and checks the
  same properties in every state it reaches, for both roles and widths, plus its own control.

## How to get to it (user POV)

Install kownip and do not turn acquisition on. Every page a user can reach is in scope: Home and its search pane,
Library, a title, Search, Watch Party, Preferences, the phone's More, and for an admin the whole admin portal.

## Driving it with verify-kownip

Preconditions:

- A run from `launch --fresh` with acquisition off. `doctor` is all `ok`, and its download client line says
  `acquisition is off`.
- The fresh media has `Test Movie` (in `Films`) and `Breaking Bad` (in `Shows`, one episode of several in the
  TMDB stub).
- For `hidden-explore`: `bombadil` 0.8.1 or later on `PATH` (SKILL.md, Fuzz).

The scripted sweep, about 9 minutes:

```sh
node --no-warnings $V drive acquisition-hidden
```

- The patterns are `DENY` in `journeys/acquisition-hidden.mjs`, case-sensitive, matched per line of visible
  text and per visible `aria-label`, `title` and `placeholder`. A link named `Requests`, `Releases` or `Download`
  also counts. Keep the list the same in `bombadil/acquisition-off.ts`.
- `ASK` (the acquisition routes) is in both files too. When moss adds an acquisition route, add it to the test in
  `src/server/app_tests_acquisition.rs` and to both `ASK` lists. `ASK` matches the path only, so a route whose path
  acquisition shares with other methods (PATCH of a season or an episode, the qualities) is not in it.
- `GONE` is the acquisition routes of `AdminRoutes.tsx`, without the redirects. Keep it the same.
- Each page is shot full height: `<who>-<device>.<page>.png` and `.aria.txt`. `gallery.html` in the journey's
  folder puts the desktop and phone shots of each page side by side. Open it to judge the layout by eye.
- The control's findings are in `control.found.json`. Each of its lists must have entries.
- The journey ends with acquisition at its default (off), as it began.

The Bombadil exploration, about 4 minutes per run, then its control:

```sh
for a in "--admin" "--admin --phone" "" "--phone"; do node --no-warnings $V fuzz acquisition-off $a --time 4m; done
ACQUISITION=on node --no-warnings $V drive set-acquisition
node --no-warnings $V fuzz acquisition-off --admin --time 2m --expect-violation
node --no-warnings $V fuzz acquisition-off --phone --time 2m --expect-violation
ACQUISITION=default node --no-warnings $V drive set-acquisition
```

- Its properties are `noAcquisitionText`, `noAcquisitionRequests`, `noBrokenPage`, `noSidewaysScroll`, and
  Bombadil's `noUncaughtExceptions` and `noUnhandledPromiseRejections`.
- Each run prints how many states it reached, the pages it saw and every violation, and ends with `PASS` or `FAIL`.
  A run with acquisition off passes with no violations. A control run passes only with a violation (Bombadil exit 2).
- **Proof:** for each run, `bombadil/<label>.summary.json` (states, pages, violations), `<label>.trace.txt` (each
  action), `<label>.screens/` (each violation and one state in 40), and the trace itself.

## Gotchas

- "Download" alone is also the menu item that saves a movie or an episode file to the device, a media-server
  feature. Only a link of that name is the acquisition page. Bombadil found this on 2026-12-11; both checks now
  match `Download` only as a link.
- 2026-12-11, fixed: with acquisition off, the More menu of a series ended with a divider. The `Download overview`
  toggle was its only general item, and that toggle is acquisition-only (`title/titleMore.tsx`).
- The search pane has no ARIA role: it is `.hm-finder` (search-pane.md).
- Bombadil's clicks skip names like Sign Out, Delete, Remove, Revoke, Restart and Reset, so that a run keeps its
  session and its data. Its typing can still change settings on this throwaway install. `stop` and `launch --fresh`
  before a run that has to start from defaults.
- Bombadil does not report `noHttpErrorCodes` or `noConsoleErrors`. kow asks for unset preferences and gets 404
  by design, and the dev build logs React style warnings. The spec checks for error panels instead.
- Bombadil's jumps to admin routes do nothing for a viewer: a viewer sees `Not found` there by design.
- `usenet.layouts` ("Usenet post list cleanup") on `/admin/jobs` is not acquisition: it stays while acquisition is off
  (acquisition.md, Gotchas). The `Usenet` pattern of `DENY` leaves that label out. Until 2026-12-17 this map called it
  an app bug.
- A page that matches `DENY` with text that is not about acquisition needs a narrower pattern, never an exception
  for the page.
- Since 2026-12-17 the series page with acquisition on shows `Not monitored` and a `Manual Search` button on an episode
  that has no file, and no longer the earlier words, so `DENY` has both (the control found nothing on the series page
  without them).
