# What a title page says is true

Continue watching, the watched mark, the season count and the message for a title that cannot be opened.

## Sub-features

- `tt-start`, `tt-gone`, `tt-back` a started film whose file is deleted leaves Continue watching, and its page says why there is no Play. The
  film comes back at its place when the file does.
- `tt-replay` a watched film that is played again for some seconds stays watched, resumes, and is not in Continue watching. Further in, it is.
- `tt-seasons` a series with Specials says the same number of seasons on its title page and on its search card.
- `tt-quiet` opening a series and a film gives no 404 answer from moss.
- `tt-refused` a viewer who cannot open the library sees one message and one app frame, on a phone inside the sheet too.

## How to get to it (user POV)

- Start a film, delete its file, scan the library, and open Home.
- Mark a film as watched, press Play, and leave the player after some seconds.
- Open the link of a title in a library that is not shared with you.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, and `doctor` is all `ok`. The journey makes its own films, adds a special to `Breaking Bad`, and takes the library `Shows` from the viewer for its last step.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive title-truth
node --no-warnings $V drive title-truth --phone
```

- **Proof.** `PASS` in `steps.log`, the screenshot of each sub-feature, and `tt-quiet.json` (every answer of moss with its status).
