# Player seek interval and all seek methods

Users can set their seek interval (`5 s`, `10 s`, `15 s`, `30 s`; default `10 s`) under Player -> Video -> Controls (or reach it from search), and every skip control in the player uses that interval: the full and mini Back/Forward buttons, `ArrowLeft`/`ArrowRight` and `J`/`L` keyboard shortcuts, and left/right double-click or double-tap seeking. A mouse click on the picture never pauses (since 2026-12-17); a click or tap just above or underneath the seek bar neither pauses nor hides the controls. A single touch tap in a side zone toggles the controls after 200 ms; a second tap on the same side within 400 ms seeks, and the controls go back to how they were.

## Sub-features

- `seek-pref-set` searching `seek` links to `/preferences/player?tab=video&setting=seek-seconds` with a Spotlight on `Seek interval`; choosing `15 s` sends `PUT /api/v1/me/preferences/playback` with `seek_seconds: 15` and keeps `15 s` checked after reload.
- `seek-buttons` opening the player shows `Back <N> seconds` and `Forward <N> seconds` buttons that jump by `<N>` seconds.
- `seek-foot-shield` clicking or tapping 6 px above the `Seek` slider or near the bottom edge underneath it does not pause playback (`video.paused` stays false) and `[data-up]` stays set.
- `seek-double-right` double-clicking (desktop) or double-tapping (phone) the right seek area (`> 60%` width) while controls are hidden seeks forward by `<N>` seconds every two clicks/taps (2 = `+<N>s`, 3 = stays `+<N>s`, 4 = `+2*<N>s`), leaves `[data-up]` absent, and shows `.pl-side-hop`.
- `seek-double-left` double-clicking or double-tapping the left seek area (`< 40%` width) while controls are hidden seeks back by `<N>` seconds, leaves `[data-up]` absent, and shows `.pl-side-hop` (`−<N>s`).
- `seek-keyboard` on desktop, `ArrowRight`/`ArrowLeft` and `l`/`j` seek by `<N>` seconds, wake controls with `.pl-tally`, and `?` opens the `Keyboard shortcuts` dialog listing `Back or forward <N> seconds` for both `J / L` and `← / →`.
- `seek-mini` minimising to the corner card (`[data-mode="mini"]`) shows `Back <N> seconds` and `Forward <N> seconds` (at width >= 300 px) that seek by `<N>` seconds.
- `seek-pref-restore` restoring `Seek interval` back to `10 s` saves `seek_seconds: 10` on `playback`.

## How to get to it (user POV)

- Open Preferences from the user menu (desktop) or More -> Preferences (phone), choose `Player`, and find `Seek interval` under `Video` -> `Controls`.
- Or search `seek` in the search pane / page and follow `Seek interval` to `/preferences/player?tab=video&setting=seek-seconds`.
- Open any movie or episode, start playback, and use the skip buttons, `ArrowLeft`/`ArrowRight`/`J`/`L`, or double-click/double-tap the outer 40% left/right picture zones.

## Driving it with verify-kownip

Preconditions:

- `doctor` is all `ok`, and `target/debug/moss` was built after any change to `crates/accounts/src/preferences/`.
- After `launch --fresh`: nothing more. The journey makes the movie `Long Film` (65 s, library `Films`) with `ffmpeg`, and
  removes it at the end. The films of a fresh install are 20 s long, too short for jumps of 30 s.
- On a copy of the data: the movie `The Biggest Little Farm: The Return` (in `Documentaries`) has a playable media file in
  `.content`.

Run both viewports:

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive player-seek
node --no-warnings $V drive player-seek --phone
```

The steps:

- **Search and set preference (`seek-pref-set`).** Go to `app('/search?q=seek')`, open `Seek interval` in results, verify URL matches `#/preferences/player?tab=video&setting=seek-seconds`, dialog `Setting: Seek interval` and `[data-setting="seek-seconds"]` are visible, and dismiss the Spotlight with `Escape`. Wait for `10 s` in radiogroup `Seek interval` to be enabled and checked, click `getByRole('radio', { name: '15 s' }).click({ force: true })`, wait for `PUT /api/v1/me/preferences/playback` (200, `seek_seconds: 15`), save `seek-pref-set.playback.json`, capture `seek-pref-set`, then `page.reload()` and confirm `15 s` remains checked.
- **Skip buttons & footer shield (`seek-buttons`, `seek-foot-shield`).** Open the movie, click `Play`/`Resume`/`Continue`, wait for `[data-boot]` and `[data-opening]` to clear. Verify `Back 15 seconds` and `Forward 15 seconds` buttons exist, position playback in `[15, 28]` s and verify clicking `Forward 15 seconds` then `Back 15 seconds` moves `video.currentTime` by ~15 s each way. Click/tap 6 px above the `Seek` slider and 8 px above the bottom edge; assert `video.paused` is false and `[data-up]` stays.
- **Right & left double-tap/double-click (`seek-double-right`, `seek-double-left`).** Park the desktop cursor at `0.78 * width, 0.5 * height` and wait for `[data-up]` to clear. Perform 4 parked clicks (`mouse.down`/`up`) or touch taps 60 ms apart, while the page records what the player says at each one: nothing, nothing, `+15s`, `+15s` (`seek-double-right.hops.json`; the 3rd does not seek). Then verify `.pl-side-hop[data-dir="1"]` shows `+30s` with `[data-up]` absent and `currentTime` +~30 s, and capture `seek-double-right`. Wait for `.pl-side-hop` to hide; on desktop wake controls, move cursor to `0.22 * width, 0.5 * height`, and wait for `[data-up]` to clear; then perform 2 parked clicks or touch taps 60 ms apart, verify `.pl-side-hop[data-dir="-1"]` shows `−15s` with `[data-up]` absent and `currentTime` −~15 s, and capture `seek-double-left`.
- **Keyboard seek & shortcuts dialog (`seek-keyboard`, desktop).** Wait for `.pl-side-hop` to hide. Press `ArrowRight` (`+15s`, `currentTime` +~15 s), wait for `.pl-tally` to hide, press `ArrowLeft` (`−15s`, `currentTime` −~15 s), capture `seek-keyboard`, then verify `l` (+15 s) and `j` (−15 s). Press `?`, assert dialog `Keyboard shortcuts` shows `Back or forward 15 seconds` twice, and close with `?`.
- **Miniplayer skip buttons (`seek-mini`).** Click `Minimise to a small window`, verify `[data-mode="mini"]`, hover `.pl-corner` on desktop, click `Back 15 seconds` inside `[data-mode="mini"]`, verify `currentTime` drops by ~15 s, capture `seek-mini`, then click `Open player`.
- **Restore preference (`seek-pref-restore`).** Click `Back` (exact), go to `app('/preferences/player')`, select `10 s` via `click({ force: true })`, wait for `PUT /api/v1/me/preferences/playback` (`seek_seconds: 10`), save `seek-pref-restore.playback.json`, and capture `seek-pref-restore`.
- **Proof.** `seek-pref-set.png`, `seek-double-right.png`, `seek-double-left.png`, `seek-keyboard.png` (desktop), `seek-mini.png`, `seek-pref-restore.png`, their `.aria.txt` snapshots, `seek-pref-set.playback.json`, `seek-pref-restore.playback.json`, and `PASS` in `steps.log` for both desktop and `-phone`.

## Gotchas

- The controls hide after some seconds with no touch. The journey brings them up before each press of a button.
- Put no check and no screenshot between the 4 taps: the app counts 2 taps within 400 ms, and adds pairs within 900 ms.
- The journey sets `Seek interval` to `10 s` before it starts and after it ends, also when it fails. Before that, one failed
  drive left `15 s`, and each drive after it failed at its first check.
- On a phone, `Minimise` goes back to the title sheet, and the card shows over it, with its controls in the sheet. The
  journey closes the sheet first (mini-player-sheet.md covers the card over a sheet).
- Opening `/preferences/player?tab=video&setting=seek-seconds` opens a modal Spotlight (`Setting: Seek interval`) whose backdrop intercepts clicks until dismissed with `Escape` or a click. Dismiss it before clicking `Seek interval`.
- `Segmented` places an invisible `<input type="radio">` (`inset: 0`) over each `<span>` label text, and `Seek interval` is controlled by an async `PUT` mutation (`disabled` while saving). Use `getByRole('radio', { name: '15 s' }).click({ force: true })` paired with `Promise.all([waitForResponse(...), ...])` rather than `.check()`, because `.check()` expects the radio to become checked synchronously before the `PUT` finishes.
- On desktop, mouse `pointermove` triggers `wake()`, setting `data-up` and switching skip feedback from `.pl-side-hop` to `.pl-tally`. When testing hidden-control double-clicks on desktop, position the cursor over the target zone *before* `[data-up]` clears and use `page.mouse.down()`/`page.mouse.up()` instead of `page.mouse.click()`.
- On `--phone`, use `page.touchscreen.tap` so `pointerType` is `'touch'` (verifying touch-tap behavior where single taps toggle controls and double-taps seek).
- The `<video>` element must sit in `[15, 28]` s before `seek-double-right` / `seek-double-left` so forward seeks do not hit the end of the ~63 s sample clip and back seeks do not clamp at `0`.
- In miniplayer mode, `Open player` contains the substring `Player`, so match the player container with `getByLabel('Player', { exact: true })`.
- Remember `verify-kownip`'s `doctor` only checks `git log` timestamps for moss staleness; if `crates/accounts/src/preferences/` has uncommitted edits, rebuild `cargo build -p moss --bin moss` before `launch`.
- On a phone the search hit's details dialog is a bottom sheet, and a mouse click on its Open link does nothing; the
  journey taps it (2026-12-17, see title-actions.md, Gotchas).
