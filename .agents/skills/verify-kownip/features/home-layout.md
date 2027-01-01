# The wide Home page: margins, hero, and size that follows the window

Above the phone layout, Home's hero art is the page's backdrop. It runs from the window's top edge, behind the
header bar, and the first shelf sits over its foot. The poster cards, the hero's clear art, text and buttons grow with
the window: on a 1080p window they are 1.2 times their size on a 1600x900 one. On an ultrawide window (21:9 and wider)
the header, the text and the rows also keep further from the window's edges.

## Sub-features

- `home-margin` the side margin is 24px. At 21:9 and wider (above 820px) it is 3% of the width, 24px to 96px
  (`--page-x-wide`). On a window wider than the page's body it grows: the body is at most 2200px wide (`--page-w`) and
  centred, so the margin is 620px at 3440. The header bar keeps 24px from the edges, so there it is wider than the page.
  The art still runs to the edges. A row ends 96px past the body and fades out; the hero's text starts where the rows do.
- `home-under-bar` the hero art starts at the window's top edge, behind the header bar. The text, the buttons and the
  first shelf keep their place below the bar.
- `home-scale` a card is `168 * --card-px` wide (medium size). `--card-px` is 1px up to a 1600x900 window, then the
  smaller of width / 1600 and height / 900, at most 2px. The card's image is asked at that width. The hero's clear art,
  text and buttons are zoomed by a smaller scale, `--hero-scale` on the root: 60% of the card scale's growth, at most
  1.2 (1.12 at 1920x1080, 1.2 at 3440x1440).
- `home-resize` after many fast resizes the page is the same as a fresh load at that size.
- `home-backdrop` the blurred backdrop beside the hero's art stays one stretched picture when the hero goes to the next title
  and back. Before the fix it was drawn as 256x144 tiles there. Run `drive hero-backdrop` (journeys/hero-backdrop.mjs).
- `home-nav-capsule` in a scaled header bar, only the button of the current page shows its glass, inside its own box. Run
  it with `--webkit` too.

## How to get to it (user POV)

- Open Home in a wide window, and resize the window.

## Driving it with verify-kownip

Preconditions:

- `doctor` is all `ok`. Home has a hero (one title at least) and a shelf of posters, as the copied data has.
- The viewer has the medium poster size. The viewer from `launch` is new, so it has the default (medium). Another
  size (Preferences → Appearance → Poster size, the `appearance` document) changes `--cs`, and every card-width check fails.

Run `drive home-layout` (journeys/home-layout.mjs). It loads Home at 1440x900, 1920x1080 and 3440x1440 and checks the
margin, that the hero starts at the top edge, the card width and the image width asked for, and the scale. The clear art
and the Play button must be 1.2 times larger at 3440x1440 than at 1440x900. Then it resizes the window 60 times at
random (380 to 3480 px wide) and, at the end of each burst, compares the page with the fresh load at that size.
Evidence: `home-<size>.json` and `.png`, and `home-resize.png`.

## Gotchas

- The hero carousel moves on while the window is at phone size. After resizing, the featured title can differ from a
  fresh load, so the journey compares only what no title changes (the clear art's size, the Play label and a tall
  text's hero height depend on the title).
- The scale uses the smaller of the two ratios, so a short ultrawide (3440x1440) gets the scale of its height, 1.6.
- `--card-px` is pure CSS. `--hero-scale` is set by `installHeroScale` (`kow/apps/app/src/cardSize.ts`) on each
  resize, because CSS cannot get a plain number from a length. Until 2026-12-17 this map named `--window-scale` and
  a hero at the card scale (1.6); `7c424e7c` and `778c3f31` capped the hero at 1.2. Cards re-render only when the scale crosses a 0.05
  step, for the image width.
- The title page's wide blurred backdrop showed as blocks in Safari (fixed 2026-12-14 with `will-change`). Headless
  WebKit does not show that bug: check it in Safari by hand (an iframe of 3440x1440 in a small tab puts the page in
  its ultrawide layout).
