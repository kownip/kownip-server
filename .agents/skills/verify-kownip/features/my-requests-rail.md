# My requests in the side rail and the account menu

While the server has acquisition, My requests is in the app's side rail and in the account menu. In both it comes directly
after Library (Browse), in the same group. A phone has it on More, and its bottom bar does not change.

## Sub-features

- `mr-on` the rail item is below the library tree, before the divider.
- `mr-current` the item opens the page, and it is the only current item there.
- `mr-collapsed` the collapsed rail has it, with its accessible name.
- `mr-first-frame` after a reload the item is there before moss answers (`kow.acquisition.seen`).
- `mr-menu` the account menu: Search, Browse, My requests; Preferences; System (administrator); Sign out. The same menu in the portal.
- `mr-ultrawide`, `mr-phone` 3440 px, and a phone with no item in the bottom bar.
- `mr-off` without acquisition no item, no empty group and no double divider.

## How to get to it (user POV)

- Open the library, search or My requests page and look at the side rail, or open the account menu on any page.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`. The journey turns acquisition on and off by itself (moss restarts).

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive my-requests-rail
```

- **Proof.** `PASS` in `steps.log`, and the screenshot of each step.

## Gotchas

- In the collapsed rail the tip of every item is cut off at the rail's edge (`.side-rail` has `overflow: hidden`). It was so before this item, and the journey does not check the tip.
- `doctor` after the journey: acquisition is off again.
