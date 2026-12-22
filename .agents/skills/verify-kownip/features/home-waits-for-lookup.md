# Home waits for a title's first metadata lookup

A new title is not on Home until moss has tried to find its metadata once. If the lookup finds nothing, Home lists the
title anyway. The library page lists a new title at once.

## Sub-features

- `hw-wait` with the provider down, a scanned title is in `GET /api/v1/rows/just_added` but not in
  `.../just_added?looked_up=true`, and not on the Home page.
- `hw-library` `GET /api/v1/libraries/{id}/titles` and the library page list it at once.
- `hw-live` when the provider is back and the lookup ends, the title appears on the open Home page with no reload.
- Not in the journey: a library with `auto_metadata` off (never waits), a title whose lookup finds nothing (the stub does
  not know "Brand New Film", so the journey ends on this case), and a cancelled lookup.
  `looked_up_waits_for_the_first_lookup` (`crates/catalog/src/tests/browse.rs`) and
  `an_outage_or_a_cancel_is_not_a_finished_lookup` (`crates/metadata/src/service_tests.rs`) cover them.

## How to get to it (user POV)

Add a library on a server whose metadata provider is slow or down. The titles show on the library page. They show on Home
once their lookup has ended.

## Driving it with verify-kownip

Preconditions:

- `launch --fresh` and a `kownip-mocks` binary built (`make mocks`) that `launch` can find. The run's `doctor` is all `ok`.
- The journey stops the TMDB stub, adds the library `Late`, and starts the stub again. It takes about 4 minutes.

```sh
node --no-warnings $V drive home-waits-for-lookup
```

- **Proof:** `PASS` in `steps.log`; `hw-home-rows-waiting.json` has no `Brand New Film`; `hw-home-waiting.png` Home
  without it; `hw-library-page.png` the library page with it; `hw-home-rows-after.json` and `hw-home-filled.png` Home
  with it.

## Gotchas

- An outage is not a finished lookup. moss pauses the metadata lane for 3 minutes, so after the stub is back the title
  appears up to 3 minutes later. The first titles of `launch --fresh` can also wait: the stub may not be up when the first
  scan asks it.
- The viewer sees only the libraries it was given at launch, so the journey gives it the new library. Without that, the
  library page redirects to `#/library`.
- The journey starts the stub again from the binary `launch` used (`stubBin` in the run's state). Before 2026-12-17 it
  used `target/debug/tmdb-stub` under the current folder, which a worktree has not built. The stub then never came back,
  the film never appeared, and `doctor` reported the stub's pid as gone.
