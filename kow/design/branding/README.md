# kownip branding

The kownip mark and the files made from it. The kow app uses the `nav` and `app` versions (see below).

## The mark

A chevron that points right and meets a vertical glass bar. It is meant to look like
the "skip to next" button. Drawn on a `0 0 120 120` box.

- Chevron: path `M31.75 28.25L63.5 60L31.75 91.75` (`CHEV_SHIFT` = 5 units left of the first drawing, for a clear gap to the bar), stroke 18, round caps and joins.
  It is 80 units tall. The bar is 84. The 2 units at each end are an optical
  correction: at equal height the chevron looks taller.
- Bar: `x=80 y=18 w=16 h=84 rx=8`, white at 16% with a 1.5 lit edge
  (white .75 to .1 to .2, top to bottom).
- The ink covers x 22.75 to 96.75 and y 17.25 to 102.75. Its centre is (59.75, 60).

## Mark versions

| Version | Use |
|---|---|
| glass | Dark grounds, 32px and larger. |
| solid (bar is white at 60%) | Dark grounds, smaller than 32px. The glass bar does not show at that size. |
| light (darker chevron, grey bar) | Light grounds. |
| white, black | One colour: print, masks, system-tinted icons. |

## The kit

`python3 design/branding/build.py` writes `kit/`. Open `kit/index.html` to see it.
`build.py` needs fontTools, brotli, Pillow and Google Chrome. Set `COLOUR` in
`build.py` to rebuild in another chevron colour. The colour is not final: the kit
uses `moss-gradient` until one is chosen.

| Folder | Contents |
|---|---|
| `kit/mark/` | The mark alone, no ground, one SVG for each version. |
| `kit/lockup/` | Mark plus the name: horizontal and stacked, dark and light. The name is Open Sauce Sans Bold with the o filled in and the i redrawn, as outlines (`build_name.py`). The font and its licence are in `fonts/`. `kownip-horizontal-app` is the sign-in logo (plain letters, moss dot). |
| `kit/wordmark/` | The name alone, one file per version: `a` (plain k, solid o, glass i with a glowing dot), `nav` (the kow nav bar: mark-style k with a grey bar, solid o, moss dot, period), `app` (the sign-in name: plain letters, solid o, moss dot, period), `light`. |
| `kit/web/` | Tab icon (`favicon.svg`, `.ico`, 16/32/48), `apple-touch-icon.png`, 192 and 512 icons, a maskable 512, `mask-icon.svg`, and a 1200x630 link preview. |
| `kit/apple/` | 1024px icons for the three appearances of `AppIcon.appiconset` (default, dark, tinted), and a light option. |
| `kit/android/` | Adaptive icon layers at 432px (foreground, background, monochrome) and the 512px store icon. |
| `kit/social/`, `kit/tv/` | Profile picture, and a 16:9 banner for a TV home row. |

`python3 design/branding/build_colours.py` writes every version above in every colour in `COLOURS` to
`colours/<colour>/` (SVG only). Open `colours/index.html` to compare them.

In the kow app the logo follows the colour scheme the person picks: see "Logo colours" in `TOKENS.md`.

The kow app does not load the generated kit files. `export_react.py` writes the sign-in logo and the nav-bar name into `packages/shared/src/icons/KownipLogo.tsx` as JSX (`svg_jsx.py` turns the SVG into elements), so they load with the app code and need no extra request. Re-run it after a change to `build_name.py`.

Mark scale in a square icon: 70% for Apple and web icons, 62% where a circle can
crop it (maskable), 98% for the profile picture (the mark is then 70% of the square, and a circle still does not cut it), 56% of the 108dp box for the Android layers.

## Not checked yet

- The Apple dark icon has a transparent ground and the tinted icon is white on
  black. Check both in Xcode before they ship.
- The Android layers are PNG. A vector drawable is not made.
- tvOS layered icons are not made.

## Other files

- `engines/`: the solid Engine and outlined DAV marks used in the download client picker. The picker uses these shapes with the active kow logo colours.
- `logo/`, `index.html`: the eight chevron colour candidates.
- `remixes.html`, `skip-remixes.html`: exploration sketches, not assets.
- Earlier rounds are in `kownip-site/docs/logo-*.html`.
