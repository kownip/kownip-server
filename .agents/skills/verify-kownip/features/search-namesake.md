# An outside result with the name and year of a library title

A library title without metadata is not known to be the same as a result under "Not in your library". When their kind,
name and year are the same, the result says so and links to the library title. The request buttons stay.

## Sub-features

- `sn-no-access` a user without access to the library gets no line and no library name.
- `sn-row` the line "<library> has a title with this name and year." with Open, under the result (list and cards).
- `sn-card` the same line on the result's card. Its Open closes the card and opens the library title.
- `sn-back` Back from that title goes to the results.

## How to get to it (user POV)

- Search for a title that a library holds without metadata, with acquisition on.

## Driving it with verify-kownip

Preconditions: `launch --fresh`, `doctor` is all `ok`, and acquisition is on (`set-acquisition`).

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
ACQUISITION=on node --no-warnings $V drive set-acquisition
node --no-warnings $V drive search-namesake
node --no-warnings $V drive search-namesake --phone
```

The journey adds the library `Unsorted` with metadata lookups off and one film, Dune (1984). The TMDB stub has Dune (1984) and Dune (2021).

- **Proof.** `PASS` in `steps.log`, `sn-no-access.json`, `sn-access.json`, and the screenshots.
