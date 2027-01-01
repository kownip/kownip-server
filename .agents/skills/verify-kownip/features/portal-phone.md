# The admin portal on phones and small tablets

A turn of the phone keeps what is typed and what is open. Every page of a section has a link at every width. Nothing lies over
something else at 320px. On touch, Back closes an open menu before it leaves the page.

## Sub-features

- `pp-turn-*` typed text in New access key, Add sign-in provider, Library Naming and Sharing, Edit library, and the Watch Party
  panel of the player.
- `pt-*` (journey `party-page-turn`) the Watch Party page: a code, a room name, and the settings of a room.
- `pp-pages` the page selector from 320 to 860px, and the tab strip at 1400px.
- `pp-choices`, `pp-requests`, `pp-playback`, `pp-keys`, `pp-labels`, `pp-sentence` the narrow layouts.
- `pp-back`, `pp-back-player`, `pp-back-mouse` Back with a menu open: on touch, in the player, and with a mouse.

## How to get to it (user POV)

- Sign in as the admin on a phone, open Server Settings, then a section. Turn the phone while a form is open.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive portal-phone
node --no-warnings $V drive party-page-turn
```

- **Proof.** `PASS` in `steps.log`, and the screenshots `pp-*`.

## Gotchas

- `pp-turn-key` runs only while the run has no access keys yet, so launch again to repeat it.
- The requests of the user and the count of plays are answers written in the journey (`page.route`). The rest comes from moss.
