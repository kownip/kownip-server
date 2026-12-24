# The liquid glass of the player's buttons

The film shows through the player's buttons, bent at their edges and a little soft. One canvas draws all of them. The viewer
changes the look in Preferences, or turns it off. Where the browser or the device cannot draw it, the buttons have their plain look.

## Sub-features

- `pg-draw` with the controls up, the glass reads the film at most one time for each film frame. There is one canvas.
- `pg-rest` with the controls hidden, nothing is read or drawn while the film plays on.
- `pg-pause` nothing is drawn while a paused film stands still, also with the controls up.
- `pg-settings` a change in another tab shows at once: off, on, `Clear`, `Reset to default`.
- `pg-solid` Reduce transparency takes the canvas away. It comes back after.
- `pg-corner`, `pg-dialog` the corner card has the glass while its controls show, also over a dialog (desktop).
- `pg-lost` a lost WebGL context gives the plain buttons, and the glass comes back with the context.
- `pg-refused` a film that the page may not read keeps the plain buttons.
- `pg-none` without WebGL the plain buttons stay, the switch is off and disabled, and the row says why.
- `pg-slow` a GPU that needs 20 ms for each drawing gives the plain buttons.
- `pg-prefs` the preview in Preferences has the glass, stops by itself, and the page is not wider than the window.

## How to get to it (user POV)

- Play a film and move the mouse, or tap the picture.
- Preferences, Player, Video, `Glass buttons`.

## Driving it with verify-kownip

Preconditions:

- `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive player-glass
node --no-warnings $V drive player-glass --phone
```

- **Proof.** `pg-counts.json` (`hidden` and `paused` have 0 draws and 0 frames, and `hidden.film` is more than 10), the
  screenshots, and `PASS` in `steps.log` for both sizes.

## Gotchas

- The canvas is `.pl-glass > canvas`, and `data-glass` on `.pl` says that it draws. Neither has a role.
- The journey counts calls of `drawArraysInstanced` and `drawImage`, and takes WebGL or the film away before the app starts. It
  changes no code of the app.
- `pg-slow` needs a browser that times the GPU. Without it the step says "not verified".
- Safari is not checked. A person must look at: a film that Safari plays by itself (native HLS), which the page may not be able to
  read, a pause and a seek, and an HDR film on an HDR screen.
