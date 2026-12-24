# Addresses and Back

What an address opens, what the browser's Back does after a search result, and what the address of the player says.

## Sub-features

- `adr-unknown` an address that names no page: "There is no such page.", with a link to Home.
- `adr-back` Open on a search result closes its card. Back goes to the results, and Back again to the page before Search.
  The result is Track Test, which has no metadata: search finds it by its folder name.
- `adr-found-plays` the page that this result opens plays the film.
- `adr-name` a player opened by its address shows the title while the stream loads, and nothing before moss has said it.
- `adr-esc` the address keeps the newest place, also when it was saved while "Close the player?" was open. A reload starts there.
- `adr-past-end` a place past the end starts at the saved place, else at the start. The title is not marked watched.

## How to get to it (user POV)

- Type or follow an address. Search for a title, open it, and press Back.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive addresses
node --no-warnings $V drive addresses --phone
```

- **Proof.** `PASS` in `steps.log`, `adr-past-end-*.json` (where it started, and the progress that moss has), and the screenshots.
