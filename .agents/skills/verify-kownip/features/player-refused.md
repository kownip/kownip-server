# A stream that does not start

The player says what is wrong for each answer of the server (`kow/apps/app/src/player/startFailure.ts`). Retry shows only
where a retry can help. A stream that failed before its first picture ends when the person leaves the player.

## Sub-features

- `ref-unknown` a link to a title that does not exist (or that the person may not see): one text for both, no Retry, no report.
- `ref-leave` the browser's Back ends the player. No error box stays on the page.
- `ref-offline` the server cannot be reached: Retry and Report problem show.
- `ref-back` the Back arrow at the top works above the error.
- `ref-mini` Close on the corner card works while the film loads and after it failed.
- `ref-retry` Retry starts the film once the server answers.
- `ref-keys` Space pauses and plays after Retry, without a click on the picture first.

## How to get to it (user POV)

- Open the player address of a title that was deleted.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive player-refused
node --no-warnings $V drive player-refused --phone
```

- **Proof.** `PASS` in `steps.log`, and the screenshot of each step.
