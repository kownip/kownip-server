# The page scrolls under the mini player

The mini player is a card in the corner of each page. On a phone it covers most of the width. A swipe up or down that
starts on the card scrolls the page. A finger that goes sideways first moves the card. On a desktop, the wheel scrolls
the page and a mouse drag moves the card in all directions. A tap or a click on the picture opens the player.

## Sub-features

- `mps-open` Play on the Home title, then `Minimise to a small window`, goes back to Home with the card
  (`[data-mode="mini"]`).
- `mps-phone-scroll` a swipe up on the card scrolls the page, and the card stays.
- `mps-phone-drag` a finger that goes sideways, then up, moves the card. The page does not scroll.
- `mps-phone-size` the drag keeps the size: 340px, or the window's width less 32px (320, 390 and 430px, upright and turned).
- `mps-phone-tap` a tap on the picture opens the player.
- `mps-desktop-wheel` the wheel over the card scrolls the page, and the card stays.
- `mps-desktop-drag` a mouse drag straight up moves the card. The player does not open.
- `mps-desktop-click` a click on the picture opens the player.

## How to get to it (user POV)

- On Home, select Play on the title at the top. Then select `Minimise to a small window` in the player.

## Driving it with verify-kownip

Preconditions:

- `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive mini-player-scroll
node --no-warnings $V drive mini-player-scroll --phone
```

- The journey makes the window 500 px high, so that Home of the small library can scroll.
- On a new install, Home is empty for some minutes, until moss tries the first metadata lookup again. The journey
  waits a maximum of 4 minutes.
- It takes the card 22% from its left side. The centre of the card is the Pause button.
- The phone swipes are real browser touches (CDP), so the browser decides between scroll and drag.
- **Proof.** `mps-phone-scroll.card.json` and `mps-phone-drag.card.json` (desktop: `mps-desktop-wheel.card.json` and
  `mps-desktop-drag.card.json`), the screenshot of each step, and `PASS` in `steps.log` for both sizes.

## Gotchas

- With `touch-action: none` on the card, `mps-phone-scroll` fails: the page does not scroll (2026-12-23).
- On a phone, `Minimise` from a player that was opened from a title sheet goes back to the sheet, with the card over it
  (mini-player-sheet.md). This journey starts at the Home title.
- A browser check does not show what a real iPhone or a pen does.
