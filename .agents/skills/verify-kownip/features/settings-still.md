# A control of a setting stays where it is

A person who uses a switch or a choice in Preferences can use it again without looking for it. Nothing appears above it, and its row
does not move away. This covers Glass buttons, Blur strength, the badges on posters, and the Home rows.

## Sub-features

- `ss-glass` the Liquid glass switch and the presets. The line that says what is off is below the switch.
- `ss-blur` Blur strength, Reduce transparency.
- `ss-badges` the switches of the list, the position and the style. A row keeps its place when its switch is used. A change that is
  not saved is told over the foot of the picture.
- `ss-home` Continue watching, Hero banner, Row order. A move that is not saved is told under the list, in view.

## How to get to it (user POV)

- Preferences: Player, Appearance (Effects), Layout (Library and Home).

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive settings-still
node --no-warnings $V drive settings-still --phone
```

- **Proof.** `moved.json` (each control, used two times on one point of the screen: `dx` and `dy` are 1 or less), and `PASS` in `steps.log`.

## Gotchas

- The journey clicks a point of the screen, not an element: Playwright would follow a control that moved.
