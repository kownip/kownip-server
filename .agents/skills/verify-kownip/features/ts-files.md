# Transport stream files

`.ts` files (broadcast recordings) and `.m2ts`/`.mts` files (Blu-ray, cameras) play like any other film.

## Sub-features

- `ts-scan` the library scan takes the files in.
- `ts-play` a film plays from the start, after a jump ahead and back, and to its end. The films are H.264 with AAC whose
  clock starts again after 9 s and whose first bytes are missing (`.ts`), H.264 with AC-3 (`.m2ts`), HEVC with AC-3, and
  MPEG-2 with MP2, which the server converts.
- `ts-damaged` a file with nothing to play in it gives a message, and the player does not wait.

## Driving it with verify-kownip

Preconditions: `launch --fresh` (the journey makes its films with ffmpeg and removes them), and `doctor` is all `ok`.

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V drive ts-files
```

- **Proof.** `PASS` in `steps.log`, the two screenshots of each film, and the start answers in `ts-play-*.json`.
