# Player settings (Video and Audio)

The Player page (`#/preferences/player`) has no Picture fit, Resume where you left off, Button style or Control size.
Preferred Quality, Play Next Episode, Hide Controls After, Skip Intro Button (Video tab) and Remember Volume (Audio
tab) work: each saves its field of the `playback` preference (`quality`, `autoplay_next_episode`,
`hide_controls_seconds`, `skip_buttons`, `remember_volume`) and keeps the others, and the player follows it. The
volume level itself stays on the device (`kow.player.volume`).

## Sub-features

- `ps-removed` the four removed rows are not on the page.
- `ps-quality`, `ps-hide`, `ps-switches`, `ps-volume-row` each control is enabled, shows its default, and a change
  answers a PUT whose document holds the new value and the earlier ones.
- `ps-reload` the choices show again after a reload.
- `ps-play` the first stream request asks for the preferred quality (720p); with Never the controls stay up past
  every delay on offer.
- `ps-volume` a volume set in the player is the volume of the next stream (reload). Desktop only.
- `ps-skip-on` (control) / `ps-skip-off` with Skip intro button on, an intro shows "Skip intro"; off, the same intro
  shows no skip button.
- `ps-next-off` / `ps-next-on` (control) with Play next episode off, the end of S1 E1 offers "Next episode" with no
  seconds, stays on E1 past the 10 s countdown, and Play now opens E2; on, the pill counts down and E2 opens by itself.

## How to get to it (user POV)

Account menu, Preferences, Player, then the Video and Audio tabs. The player: search a title, choose it under "In your library", Open in its details dialog, Play. An
episode: the series page's Episodes list (desktop: the row's "Play <title>"; phone: tap the row, then Play in its
sheet).

## Driving it with verify-kownip

Preconditions:

- A run from `launch` (a copy of the data): the movie `The Biggest Little Farm: The Return`, and the series `Abbott
  Elementary` with S1 E1 and S1 E2 as 64-second files. A data copy without them fails at `ps-play` or `ps-ep-setup`
  with "precondition".
- That movie is taller than 720p (it is 3840x2160). A saved cap at or above the file's height plays the file as it is,
  so the first request then has no `quality` and `ps-play` fails (features/player-quality-pgs.md).
- A moss built from the branch: an older moss refuses the new fields with 400.
- `doctor` all `ok`.

```sh
node --no-warnings $V drive player-settings           # about 1 min
node --no-warnings $V drive player-settings --phone
```

**Proof:** `PASS` in `steps.log`; `ps-*.playback.json` hold the saved documents; `ps-play.request.json` has
`quality: "720p"`; `ps-video-tab.png` and `ps-audio-tab.png` show the rows; `ps-skip-on.png` shows "Skip intro" and
`ps-skip-off.png` does not; `ps-next-off.prompt.png` shows "Next episode" with no seconds, `ps-next-on.countdown.png`
with them.

## Gotchas

- The data has no detected segments. The journey has the admin set S1 E1's intro by hand
  (`PUT /api/v1/admin/segments/files/{id}/intro`, 0-20 s) and deletes it at the end, also when the journey fails.
- The journey clears the viewer's `playback` preference at the start and at the end, also when it fails: a stored
  Never (controls always up) makes `player-seek` fail.
- A Play on another title while a stream is in the corner swaps the corner's stream and stays on the page (by
  design). The journey ends each stream (Back, or the corner's Close) before the next Play. The corner card also sits
  over the Preferences switches, so it is closed before a switch is clicked.
- The Preferences side menu has a link named "Player", so `getByLabel('Player')` is two elements there. The player is
  the one with `data-mode`.
- Closing the player saves the position. The journey waits for the network to settle before it deletes E1's progress,
  or the save comes back and the button says Resume.
- At phone width the player has no volume slider, so `ps-volume` runs on desktop only.
- On a phone the search hit's details dialog is a bottom sheet, and a mouse click on its Open link does nothing; the
  journey taps it (2026-12-17, see title-actions.md, Gotchas).
