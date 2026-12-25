# The badges on posters

A poster shows short facts about its title in a corner: 4K, the number of episodes not watched, New, and others. Preferences,
Layout, Library, Badges has a switch, the list of badges with their order, the position and the style, beside a picture of a
film and a series.

## Sub-features

- `bd-home` the posters of Home show the badges that are on at first: Quality, Unwatched episodes and New.
- `bd-settings` a switch, a move, the position and the style change the picture in the settings and the open Home in another tab at
  once. moss stores only what the person chose.
- `bd-joined` the banner off, a custom order and the badges work together, also in every frame of a reload. No badge leaves its poster.
- `bd-new-browser` a new browser shows no badge until moss answers, and then the person's own. The answer about Home or the answer
  about the badges can come 2 s late.
- `bd-off` with the switch off, no frame of a new browser has a badge.
- `bd-refused` a save that moss refuses is taken back, with a message over the foot of the picture.
- `bd-blur` Blur strength does not change the badges. The tip of the collapsed side rail follows it: Low has no blur and a solid fill.
- `bd-user` another user in the same browser has their own badges in every frame, and moss gets no document for them.

## How to get to it (user POV)

- Select the account button, then Preferences, Layout, Library, Badges. On a phone: More, Layout, Library.

## Driving it with verify-kownip

Preconditions:

- `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive poster-badges
node --no-warnings $V drive poster-badges --phone
```

- **Proof.** `frames-*.json` (what Home drew in each frame of a load), `blur-*.json`, a screenshot of each step, and `PASS` in
  `steps.log` for both sizes.

## Gotchas

- Fixed (2026-12-23): each preference document has its own request. When the answer about Home came first, a new browser showed the
  badges of the first settings, and then the person's own. `bd-new-browser` and `bd-off` check this.
- The films of `launch --fresh` have a resolution, and no HDR, no surround sound and no rating. The picture in the settings has all
  the badges.
- Home has no side rail on a desktop, so `bd-blur` checks the tip on the settings page, with the rail closed (`kow.rail`).
