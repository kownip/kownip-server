# The mini player over a sheet or a dialog

A sheet and a dialog are native modal dialogs: the browser draws them above the page and makes the rest inert. The mini
player stays above them. Its picture, Pause, Close and Open player can be used, and it covers no button of the dialog
when it comes. A finger or a mouse drags it in any direction. The title that plays offers `Open player`, not Resume.

## Sub-features

- `mpd-play` Play on the title page or sheet opens the full player.
- `mpd-back` the browser's Back: the card is over the title sheet (phone) or over File Info (desktop), and the film plays.
- `mpd-pause` Pause and Play on the card.
- `mpd-drag` a drag straight up or down moves the card, not the sheet.
- `mpd-nested` (phone) File Info over the title sheet: the card is on File Info, and on the sheet again after Escape.
- `mpd-escape` Escape with focus on the card closes the dialog. The card is on the page.
- `mpd-minimise` `Minimise to a small window` in place of Back gives the same result.
- `mpd-dismiss` the sheet is dragged down (desktop: closed by its X). The card stays all the time.
- `mpd-open` (phone) a sheet opened while the card is on the page: the card does not lie on the sheet's X, and the X closes the sheet.
- `mpd-close` Close on the card ends the film. The dialog stays.

## How to get to it (user POV)

- On a phone, open a title, press Play, then go back or minimise.
- On a desktop, open a title, press Play, go back, then open `More Actions`, `File Info`.

## Driving it with verify-kownip

Preconditions:

- `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive mini-player-sheet
node --no-warnings $V drive mini-player-sheet --phone
```

- **Proof.** `mpd-back.boxes.json` and `mpd-minimise.boxes.json` (the picture and its controls have the same box, and
  `covered` is empty), the screenshot of each step, and `PASS` in `steps.log` for both sizes.

## Gotchas

- The picture is `.pl[aria-label="Player"]`, which is inert while a dialog is open. The controls are the group `Mini player`,
  inside the dialog. `getByRole` does not find the picture's element then.
- `Play` also matches `Open player`: use `exact: true`.
- The film is 20 seconds long, so the journey sets the time back to 1 s before each check that it plays.
- WebKit is not checked: Playwright's WebKit was not installed (2026-12-23).
