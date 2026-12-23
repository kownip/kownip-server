# A page that goes away ends its playback session

A closed tab, a reload and another address end the player's session at once, so the server can stop the transcodes of the file.
A hidden page (another tab, a phone in the pocket) keeps its session. Back from the browser's back-forward cache, the player asks for
a new stream at the same position (`leavePage` and `comeBack` in `kow/apps/app/src/player/controller/PlayerController.ts`).

## Sub-features

- `pse-two` two tabs have two sessions in the admin's list (`GET /api/v1/admin/streams`).
- `pse-close` a closed tab leaves the list within two seconds. Its position is saved. The other tab plays on.
- `pse-hidden` a hidden page stays in the list.
- `pse-reload` a reload ends the old session and starts a new one.
- `pse-cache` a return from the cache starts a new session at the same position.
- `pse-away` another address in the tab ends the session.

## How to get to it (user POV)

- Play a film and close the tab. An admin sees the stream leave the list on the Dashboard.

## Driving it with verify-kownip

Preconditions: `launch --fresh` and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive player-session-end
node --no-warnings $V drive player-session-end --phone
```

- **Proof.** `pse-two.streams.json`, `pse-cache.png`, and `PASS` in `steps.log`.

## Gotchas

- `pse-hidden` and `pse-cache` send the browser's events by hand: a headless browser does not hide a page or keep it in its cache.
