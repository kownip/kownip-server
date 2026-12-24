# Player controls

Every control of the full player does what it names, and so does every keyboard shortcut. In each Playback settings
tab, exactly one row is checked when it opens, and after each pick exactly the picked row is checked. The mini player's
buttons work too. A one-episode series shows Previous and Next episode turned off. A stream that cannot load shows an
error card whose buttons work. The transcoded stream plays to its end with no failed request.

## Sub-features

- `pc-open` the film opens in the full player. These are all there: Back, Back 10 seconds, Pause, Forward 10
  seconds, Seek (slider), Minimise to a small window, Playback speed, Mute, Playback settings, Fullscreen. The Volume
  slider opens when the pointer is on Mute (desktop). A phone has no Volume slider.
- `pc-remux-track` picks the French AAC track, so that the button and key checks play a remux (see `pc-play-end`).
- `pc-pause`, `pc-skip`, `pc-speed`, `pc-mute`, `pc-volume` (desktop), `pc-seek`, `pc-fullscreen`: each changes the
  `<video>` as it names:
  - `paused` toggles.
  - `currentTime` moves 10 s each way.
  - `playbackRate` steps 1.25, 1.5, 2, 0.75, then back to 1 (`pc-speed.json`).
  - `muted` toggles.
  - `volume` follows a click on the slider.
  - A click at 60 % of the seek bar moves `currentTime` past 45 % of the length.
  - `document.fullscreenElement` is set, then cleared.
- `pc-menu` the Playback settings tabs:
  - Video quality: two rows, `Automatic` and `360p Original`.
  - Audio: English E-AC-3 5.1, English AC-3 2.0 and French AAC 2.0.
  - Subtitles: Off, English, English · forced.

  Each row is picked once, and after each pick only that row is checked. A pick asks moss for a new playback:
  `pc-menu.<tab>.pick-<n>.playback.json` holds the request (`audio_track` is the track number since PR #78) and the
  tracks moss answered. `pc-menu.debug`: the Debug info switch in Other settings turns on, then off.
- `pc-keys` (desktop) are the keys:
  - Space and K: play or pause.
  - J, L, ← and →: 10 s back or forward.
  - ↑ and ↓: volume.
  - M: mute.
  - F: fullscreen.
  - ?: the Keyboard shortcuts dialog. It is checked against its own list.
  - A, S and V: Playback settings, opened on the Audio, Subtitles or Video quality tab. Escape closes it.
  - C: the "AirPlay / Cast is unavailable" toast.
  - Esc: "Close the player?". Cancel keeps the player.
  - I: the mini player. "Open player" brings back the full player.
- `pc-mini` is the mini player. It sits on top of the page under it (`pc-mini.on-top.json`). Its buttons:
  - The size button cycles Small, Medium and Large, and the width changes each time. A phone has two sizes.
  - Pause and Play work.
  - Back 10 seconds works.
  - Open player opens the full player.
  - Close closes it.
- `pc-back` Back leaves the player for the title page.
- `pc-episode` Test Show S1·E1 (the only episode): Previous episode and Next episode are there, are turned off, and
  have the titles "First episode" and "Last episode".
- `pc-error` media requests are aborted (`page.route`), so the error card shows. Its buttons:
  - Technical details expands.
  - Report problem opens the report dialog.
  - Retry shows the card again.
  - Close leaves the player.
- `pc-play-end` the default English E-AC-3 track is transcoded. From the middle it plays to the end. While it plays,
  every media request gets an answer under 400 (`pc-play-end.bad-media.json`), and no error card shows.

## How to get to it (user POV)

Open a film's title page and press Play. Move the mouse (on a phone, tap) to bring up the controls. The gear button
opens Playback settings, and `?` lists the keys.

## Driving it with verify-kownip

Preconditions: a run from `launch --fresh`, with moss and kow at or after PR #78. Track Test: 16 s, 640x360. It has
three audio tracks and two English SRT tracks (`makeTracksMovie`).

Run `drive player-controls` and `drive player-controls --phone`. The film opens from its title page, so that Back and
the mini player have a page to go back to. A `/watch/` address opened directly has none, and minimising then goes to
`about:blank`. When a check fails, the journey notes it and goes on. When an error card is up, it opens the film
again. At the end, it fails on `pc-failures.json`.

Last result: 2026-12-23, `launch --fresh`: everything passes, desktop and `--phone`.

## Gotchas

- Fixed (2026-12-17): the end of a transcoded stream failed. Its segment grid was measured on vod's served timeline
  (84 ms later than the source here, for the B-frame delay), so the `-qa` rendition listed a fifth segment that
  ffmpeg never wrote. `pc-play-end` still checks the media answers.
- On a phone the mini player is over the title sheet, which is a dialog. Its picture is `.pl[aria-label="Player"]`, which is
  then inert, and its controls are the group `Mini player` in the dialog (mini-player-sheet.md). The journey uses the group.
- The mini player has Back 10 seconds and Forward 10 seconds only when it is 300 px wide or wider. A phone has two sizes, 260 px
  and 340 px at 390 px, so three presses of the size button end on the small one.
- When `pc-mini` fails, the mini player stays open and `pc-back` and `pc-episode` fail after it. Look at `pc-mini` first.
- The keys are not driven on a phone (it has no keyboard).
- On a phone the controls come up with a tap in the centre, and only when they are down. A second tap would pause.
- The `<video>` is read directly for the effects (`paused`, `currentTime`, `playbackRate`, `muted`, `volume`). The
  mini player's picture is `.pl[aria-label="Player"][data-mode="mini"]`.
- The saved audio pick stays in the run's data. A later drive opens with French selected. The checks do not depend
  on which row is checked first.
