# Leaving a page that was opened by a link

A tab counts the pages of other sites in its history. kow goes back only to a page of its own (`goBack`,
`kow/packages/shared/src/shell/origin.ts`). When the page before is not kow's, it goes to Home in place of the page.

## Sub-features

- `lv-minimise` Minimise on a player opened by a link shows Home, and the film plays in the corner.
- `lv-reload` the same after a reload on the player page.
- `lv-back` Back closes the film and shows Home.
- `lv-inside` a player opened from a title page goes back to the title, also after a reload.
- `lv-delete` Delete on a title page opened by a link shows Home, and the server has deleted the title.

## How to get to it (user POV)

- In a tab that shows another site, open the address of a player or a title page.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`. The journey deletes `Test Movie`, keeps its files, and scans it in again.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive player-leave
node --no-warnings $V drive player-leave --phone
```

- **Proof.** `PASS` in `steps.log`, and the screenshot of each step.
