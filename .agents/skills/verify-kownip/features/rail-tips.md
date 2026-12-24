# The tips of the collapsed side rail

When the side rail is collapsed to icons, hovering or focusing an item shows its name beside it. The tip is whole at every
window height, also when the list of items scrolls. The app and the portal share the rail.

## Sub-features

- `rt-app-*`, `rt-portal-*` each item and the toggle, at 1400x900, 1400x420 (the list scrolls) and 3440x1440.
- `rt-keyboard` the arrow keys scroll the list, and the tip goes with the focused item.
- `rt-toggle` the tip of the toggle after the rail collapses under the pointer.

## How to get to it (user POV)

- Open Search, press the double chevron at the foot of the side rail, then move the pointer over the icons.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive rail-tips
```

- **Proof.** `PASS` in `steps.log`, and the screenshots `rail-tip-*`.

## Gotchas

- `toBeVisible` passes on a tip that is cut off. The journey tests that each corner of the tip is on top at its place.
