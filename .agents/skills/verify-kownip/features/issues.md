# Issues: report a problem to the admin

A viewer tells the server admin about a problem: with a film, a series or an episode (Report a problem in its menu),
or with a playback error (Report problem on the player's "Can't play this" screen). moss keeps each one as an issue with a
report (the sender, the title and its files, what kow knew, the end of moss.log, the system). The admin reads it on
`#/admin/issues`, and Open Title in the issue goes to the title.

## Sub-features

- `iss-movie` a film's More menu has Report a problem. The dialog needs a pick before Send; the problem and the note go to
  `POST /api/v1/issues` with `item_id`, without `request_id`. The toast says "Sent to the admin."
- `iss-series` a series offers only Episodes are missing, The title, poster or details are wrong, Something else.
- `iss-episode` an episode row's "…" menu has Report a problem, sent with the episode's id (desktop only in the journey).
- `iss-player` a stream that fails shows "Can't play this": Retry and Close, then a quiet line with Technical details
  (opens the browser's message in a panel) and Report problem. The error dialog's View report has
  `## What kow knows` (the item, the stream mode, the stream path, the element state), and Send to admin sends it with
  `item_id` and `client.details`.
- `iss-admin` the admin's Issues list has every report, titled `<title>: <problem>` with code `client_error`. The modal's
  report has a tab Title with the file path and tracks, and the note. Open Title goes to `#/title/<id>`.
- Not in the journey: "Something else" needs a note, and the server's checks (a viewer may report only a title in a library
  they can see; a request id must be the viewer's). Unit tests cover them: `ReportProblemDialog.test.tsx` and
  `crates/admin/src/issues/tests.rs`.

## How to get to it (user POV)

- Film or series page: More (⋯) at the top, Report a problem. On a phone: More in the title actions.
- Episode: the "…" at the end of its row on a wide screen; on a phone, the episode sheet's More.
- Player: when a stream fails, Report problem under Retry and Close (full player only, not the corner player).
- Admin: Issues in the side rail (its badge counts open issues), or `#/admin/issues`.

## Driving it with verify-kownip

Preconditions:

- A run from `launch --fresh`: the journey replaces `Test Movie`'s file with noise for one step, and it refuses a copy of
  your data. `doctor` is all `ok`.
- The moss binary has the `item_id` field of issues: `doctor` checks that the binary is newer than the last moss commit,
  not that it has uncommitted work, so rebuild after a moss change.

```sh
node --no-warnings $V drive issues
node --no-warnings $V drive issues --phone
```

- The dialog is the alertdialog `Report a problem`; the problems are radios by their text. Send is `Send` (`Save` for an
  admin: the journey reports as the viewer).
- The journey puts the movie file back (same bytes and time) and deletes the issues it made, so it can run again in the
  same run, within the rate limit (Gotchas). After a failed drive, `stop` and `launch --fresh`: the file may still be noise.
- **Proof:** `PASS` in `steps.log`; `iss-*.sent.json` has each request and moss's 201 answer; `iss-admin.issue.json` has
  the stored report with `## Title` and the file; `iss-player.report.png` shows what kow knew; `iss-admin.modal.png` and
  `iss-admin.title.png` show the admin's side.

## Gotchas

- moss takes 10 issues per user per hour (`429 rate_limited`). One drive sends 4 as the viewer (3 with `--phone`), so a
  run takes `issues` and `issues --phone` once each. For more drives, `stop` and `launch --fresh` (2026-12-14).
- The noise file makes HLS.js fail to load the stream (`HLS.js: networkError (manifestLoadError)`), not a decode error
  (MediaError 3). That proves the screen and the report, not the decode path of a real broken stream. Headless Chromium
  has no H.264 or HEVC decoder of its own, so a decode error cannot be made on purpose here. `PlayerHost.test.tsx` covers
  the decode message.
- moss writes nothing to its log for the failed stream request on `/video/...` at the stored level (2026-12-14), so the
  issue's "End of moss.log" has no line about it. The admin gets the item, its files and what kow knew, but no server-side
  cause. A lead for the vod logging, not a fault of the journey.
- The episode's row menu is found by the name prefix `Actions for `: the fresh episode's title comes from the file.
- Find the issue row in the admin list by its title text: the table has no accessible name per row.
