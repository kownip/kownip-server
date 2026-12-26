# Play goes on, and the next episode keeps the choices

Play on a title that the person partly watched starts at the saved place, on a card as on the title page. The next episode of
a series starts with the subtitles and the speed that the person chose in the episode before.

## Sub-features

- `gk-pick`, `gk-next` a pick of German subtitles and 1.25x goes along to an episode where German has another track number.
- `gk-pick`, `gk-next` and `gk-again` also check the liquid glass of the buttons: one canvas, which reads each new film frame one time, at
  1.25x and after each step to another episode (`*.glass.json`).
- `gk-none`, `gk-again` an episode without German uses the usual choice with no message, and the one after it (by Up Next) has German again.
- `gk-reload` a reload of the player page keeps both.
- `gk-off` subtitles off stay off.
- `gk-other` another title plays at normal speed with its own subtitles.
- `gk-stream` a new stream (another audio track) keeps the speed: the button, `playbackRate` and `defaultPlaybackRate` agree.
- `gp-card`, `gp-title` a card and the title page's Play go on at the saved place. Play from beginning, on the title page of a film and of a series, starts at 0.
- `gp-series` a series card plays the next episode to watch at its own place. The step to another episode starts at 0.
- `gp-room` the host's Play in a Watch Party asks "From 0:08" or "From the beginning", and starts the room at the saved place
  (desktop only).

## How to get to it (user POV)

- Play an episode, choose subtitles and a speed in the player, then press Next episode.
- Stop a title in the middle, then press Play on its card on Home.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`. The journey makes the series `Keep Show` (four episodes with
different subtitle tracks) in the run's temp folder and scans it in.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive play-goes-on
node --no-warnings $V drive play-goes-on --phone
```

- **Proof.** `PASS` in `steps.log`, `gk-asked.json` (what moss was asked and which track it answered) `gp-room.json` (the room's title) and the `gp-room` screenshot (the picture's place).

## Gotchas

- On a wide page a film's button says Play with the time left. On a phone it says Resume.
- A card on Home shows its Play disc on hover only, so the phone run opens the episode by its address instead.
