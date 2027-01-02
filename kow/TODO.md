# TODO

Older items that have no GitHub issue yet. **Add nothing here:** new work and every bug is an issue in
`kownip/kownip-server`. When you start on an item, file an issue for it and delete the item in the same pull request
(`../.agents/notes/git-and-flow.md`). Nothing here is history; `git log` is.

- [ ] **Manual checks owed (from merged work, collected 2026-12-10).** Each needs a person, a real moss, or a device.
  - Ask moss for sized images: a real moss and TMDB; dpr above 1 in a browser.
  - Space used by full-size stills: a real moss.
  - Every listed episode is a library episode: a real moss and a real room.
  - Skip buttons and admin segments screen: a real moss; Safari and iOS by hand.
  - K-P1-1: look at each changed screen; the moss stop and start check (title page recovers with no reload).
  - K-P1-2: a real hidden tab and iOS Safari.
  - K-C1: press Play on a title with a real moss.
  - K-C8: admin Libraries at 390px; a series page with episodes.
  - K-P1-3: the same gestures on the real pages with moss, and on an iPhone.
  - K-N1: Safari and a phone, on a session signed in over 10 minutes ago, with both confirm paths.
  - K-P2-5: Home, a title page and admin in a browser with a real moss.
  - K-X2: the pages with a real moss.
  - K-P3-1: a look on an iPhone.
  - K-P2-7: Safari with blocked storage, and two real tabs.
  - K-P2-1: Safari itself, a phone, a real 4K file.
  - K-P2-8: Safari, a phone, a real moss, a real two-person room.
  - K-X3: Safari, a phone, a real moss, a real two-person room.
  - K-P2-6: Home with a real moss.
  - K-X5: Safari, a phone, a real moss, two users in one browser.
  - K-P2-2: a search on a real series with a short network drop.
  - K-P2-4: count the requests of an idle Dashboard; the downloads badge with a real grab.
  - K-X1: a real moss, the public address, a phone.
  - K-X7: a real moss, a real certificate, a phone.
  - K-C4: download both files from the Developer page of a real moss.
  - K-P3-2: look at the three timing changes in motion (list skeletons, busy pulse, side rail scale).
  - K-P3-3: a passkey sign-in and a Watch Party room with two people against a real moss.
  - K-C6: the Watch Party widget, the phone library page and an expanded row on admin Libraries.
  - Home while metadata fills in: a real fill-in at desktop and 390px with no reload.
  - Home in real Safari and on a real ultrawide display: the hero's art changes with no flash or flicker, the Previous
    arrow stays in place, the gap above the first shelf; the feel of the poster-to-hero opening.
  - Delete warning of a download client (one of several Usenet clients, and the last one) at desktop and 390px.
  - Library page and the admin pages after the one-app move, at desktop and 390px.
  - 4K HDR10 in Safari 27: the owner plays "The Biggest Little Farm: The Return" and "Avengers: Endgame" by hand (fixed in
    be7c41457); the same titles still play as remux in Chrome.

- [ ] Default port 23976, after moss DP1 is committed: run `npm run gen:api`; change the example address in `StrmExport.tsx`, the sample addresses in `OtherApps.test.tsx`, the `vite.config.ts` comment, the README, and `RESERVED_PORTS` in `e2e/support/env.ts`. The SABnzbd and qBittorrent 8080 defaults stay. Gate: tests for the changed components, lint and typecheck.

## Title page

- [ ] Check the import-failed screens in a browser (client settings, title page Import failed with Retry import and Pick another release, admin queue row). Gate: desktop and 390px.

## Modern web platform pass

- [ ] Check the native dialog, popover and IME changes in Safari (Chrome is checked at desktop and 390px). Gate: in Safari, open a drawer, a drawer over a drawer, a page confirm, the keyboard shortcuts preview and a menu inside a drawer; Escape and the backdrop close only the top layer; the episode details panel opens from Details and Previous and Next step through the season; with a Japanese IME, Enter that picks a candidate in the room name field does not submit.

## 1. Scheduler admin UI (moss tasks 16.8; pin is 0.35.0, scheduler API is in it)

- [ ] **Scheduler admin pages: what is left.** The pages are built. Missing: a list of a library's files that are not probed
  or failed (`GET /api/v1/libraries/{id}/files`, no screen calls it), and the refresh of one title
  (`POST /api/v1/metadata/{id}/refresh`). Gate: the quick build check, and a browser check at desktop and 390px of the
  job, queue, task detail and library failure flows.

## 3. Library settings, expandable library rows, settings box

Design: mock-up in `design/admin-library-settings/` (option 4 for the rail and tab strip, option 5A for the expandable
rows). Take these in order; each step builds on the one before. moss has one `root_path` per library and no per-library
metadata provider; only `name`, `scan_interval_s` and `auto_metadata` can be patched.

Decided 2026-12-09 (night question 7): the centred Edit library modal replaces the Settings box; that item is gone.

- [ ] **Docs.** `GLOSSARY.md`: Library details, Healthy, Library settings. `TOKENS.md` and `MOTION.md`: gear, hover ring
  token. `docs/decisions.md`: why the defaults live in Library settings. Gate: each doc matches the code that shipped.

## 4. Acquisition follow-ups

- [ ] **Release profiles screen.** After moss importer I3: a Release profiles tab on Acquisition, as cards and a dialog
  (required and ignored terms, indexers, tags and excluded tags, an "Applies to" choice of movies, shows or both), with a test field. Gate: model and page tests, lint and
  typecheck, a browser check at desktop and 390px, `PAGES.md` and `TOKENS.md` updated.

- [ ] **Acquisition settings, delay profiles, profile language and rename switch: what is left.** Retention, minimum age,
  maximum size and the one delay profile have a screen. Left, each after its moss part: propers and paused, rename
  episodes and rename movies on Naming (I1), the language field on a quality profile (I2), delay profiles as an ordered,
  draggable list with tags (I4). Gate: model and page tests, lint and typecheck, a browser check at desktop and 390px.
- [ ] **Import wizard (Admin → Settings → Import).** After moss importer I8. Steps: add sources (URL and key, or a
  backup zip; several instances), type masked secrets, review the plan (matched indexers and clients to confirm,
  clashes to decide, dropped items with reasons), apply, then the report with the Switch over step (I10). Titles
  step after I9. Design: `docs/importer.md` at the repo root section 12. Gate: a test per step and its request body, error
  states, lint and typecheck, a browser check at desktop and 390px.

## Watch Party (synchronized group watching)

Plan: `../docs/watch-party.md` (local only). L1 to L13 and the phone, presence and room UI work are merged; their gates are met (L8 Safari: 2026-11-23, medians 35, 7 and 15 ms).

- [ ] **L14 (kow). Acknowledged Watch Party commands.** Play and Pause pressed without a connection are already sent once after
  the return (`watch-party/press.ts`). Left: the other commands and the message. After moss L14 and regenerated types. The driver gives each
  command a `cid` and keeps it until moss answers. With no answer in time, or after a reconnect, it sends the command
  again, unless the room has moved past it (rev). The player stays as the user set it until the answer; a refusal or
  a command that cannot be delivered shows "Couldn't reach the room". Gate: unit tests (resend after a reconnect,
  no resend when the room moved on, a refusal returns the player to the room state); e2e: the guest's socket drops
  right after a pause, and the pause still reaches the room after the reconnect.

## Optimization report items (agreed 2026-12-08)

Spec: the section with the same id in `optimizations.md`, or in `optimizations-ext.md` for the `-X` ids (local files). Read
the decision line under its heading first. Take them in this order. "Common gate": app and shared tests, lint and typecheck; a
UI change also needs a browser check at 390px and desktop. Each item also gets its entry in `kownip-server/docs/`.

- [ ] **K-P3-5. Remove needless comments** (Sonnet). Last. Gate: common gate; a reviewer samples 20 removed comments.
