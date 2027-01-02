# A new server gets a 4K film on demand and plays it

An admin of a new server requests a film in the Ultra-HD profile. moss searches the indexers, grabs the best
release, and imports it on demand: the library lists the film, but nothing is written to its folder (the file is a
`stream_sources` row and a post list in `<data>/usenet/layouts/`). A viewer then plays the film, and the picture
moves from the start and after a seek to the middle.

Each drive uses a different 4K film (the rotation below), so a drive can find a fault that no fixed film shows.

## Sub-features

- `rot-cleanup` the drive first deletes what an earlier drive of this run added to `Movies 4K`: the titles with their
  files (`DELETE /api/v1/admin/movies/<id>?delete_files=true`), open grabs and open requests.
- `rot-pick` the drive takes a film from `films-4k.json` that no earlier drive used (`bin/rotation.mjs`) and names
  it in `steps.log` and `rot-pick.json`.
- `add-request` the search card of a film that is not in a library: the options button → Request movie, Quality profile
  `Ultra-HD`, Library `Movies 4K`, Request. `POST /api/v1/requests` answers with the request.
- `add-import` the request's grab reaches `imported` (`GET /api/v1/admin/grabs?request=<id>`), and the library
  folder has no file.
- `watch-start` the viewer opens the film from search and presses Play. `POST /api/v1/items/<id>/playback` answers
  200, and the video plays past 2 s with no "Can't play this".
- `watch-seek` a click in the middle of the Seek slider moves the video to about half its length, and it plays on.

## How to get to it (user POV)

- Admin: search for the film, open its card under "Not in your library", the options button, choose the profile, Request.
- Viewer: search for the film, choose it under "In your library", Open in its details dialog, Play. Seek with the
  Seek slider.

## Driving it with verify-kownip

Preconditions:

- A run from `launch --usenet` that `doctor` reports as ready. The seed has a Usenet client and indexers that find
  the film (`launch` sets `on_demand` on every copied client). The `Quality profile` field needs `request_advanced`,
  which the admin has.
- The film comes from the rotation: `films-4k.json` (the pool) and `kow/e2e/.state/verify-kownip/rotation.json` (the
  used list, git-ignored; `VERIFY_ROTATION` names another file). A drive takes a film this feature never used, else
  the one used longest ago, and writes the outcome (`pass`, or `fail` with the triage) on its used-list entry.
  `VERIFY_MOVIE` and `VERIFY_MOVIE_QUERY` choose a film by hand; such a drive does not touch the used list.

Journey: `journeys/watch-on-demand-4k.mjs`. Run it per browser engine:

```sh
node --no-warnings $V launch --usenet && node --no-warnings $V doctor
node --no-warnings $V drive watch-on-demand-4k                         # Google Chrome
VERIFY_BROWSER=webkit node --no-warnings $V drive watch-on-demand-4k   # Safari's engine (an SDR display)
```

A second drive in the same run deletes the first drive's film (`rot-cleanup`) and takes the next film. `stop` deletes
the run's temp folder, so nothing of a drive outlives the run.

Triage: a failure is never skipped or retried. `steps.log` gets a `TRIAGE` line and `triage.json` names the side:
`release/indexer` when no release was grabbed, or the grab failed or stalled in the download (the release or the
indexer is at fault); `product` from the import on (moss or kow is at fault). Read the evidence before you agree with
the side: a grab can fail on a moss bug too.

Proof: `add-request.json` (the request), `add-import.grab.json` (state `imported`, the release),
`add-import.library-folder.json` (empty), `watch-start.playback.json` (mode and what is remuxed or converted),
`watch-start.video.json` (`videoWidth` x `videoHeight`, `currentTime`), `watch-seek.video.json`, and the
screenshots of each step. On a player error the journey saves `<step>-error.png` with the technical details open.

## Gotchas

- 2026-12-17: the journey clicked a search hit and expected the title page. Since `8340a2bc` (2026-12-15) a hit
  opens a details dialog; the journey now clicks Open in it, inside the "In your library" region.
- A pool title can start another title (`Dune`, `Dune: Part Two`): the journey matches the title followed by no `:` or
  letter.

- The import takes about a minute with `verify: header` (launch sets it). A grab that fails is reported with its
  state and message; the indexers' daily grab limits apply.
- Copy runs (`launch`) cannot play on-demand files: the copy has no download client and no `usenet/layouts/`.
- 2026-12-14 (run 2026-12-14T19-12-12): passes in Google Chrome at 3840x2160 (HEVC passed through, TrueHD
  converted to AAC), for the grabbed REMUX-Miles release and for the developer's own Avengers post list
  (from the seed's `usenet-layouts/`). `launch --usenet` copies no post lists (only clients, indexers, custom formats,
  profiles and sizes), so a run cannot repeat that part as it is. In Playwright's Chromium moss converts the video and it plays.
- 2026-12-14, Safari 27 on a Mac with an SDR display (`dynamic-range: high` is false): an HDR10 (PQ) film fails
  with "Can't play this", Media error 3. Headless WebKit (`VERIFY_BROWSER=webkit`) fails the same way. Cause,
  found in real Safari with ffmpeg's own HLS of the same film as a control:
  - kow uses Safari's native HLS. Through a master playlist, Safari treats a variant with no `VIDEO-RANGE` as SDR
    and fails to decode the PQ video; it drops a variant with `VIDEO-RANGE=PQ` on an SDR display and stalls (it
    never loads the media playlist). The media playlist alone plays. So an HDR-only stream has no playable variant.
  - hls.js (ManagedMediaSource) in the same Safari plays the same master at 3840x2160 and seeks to 1:30:45.
  - moss wrote no `VIDEO-RANGE` for this Avengers file (its probe stored `hdr: ""`, though the track is HDR10):
    the MKV has no Matroska Colour element, and moss did not read the HEVC parameter sets for MKV.
- Fixed the same day (runs 2026-12-14T20-28-10 and 20-30-26): moss reads the transfer from the parameter sets when
  the MKV has no Colour transfer, so the master has `VIDEO-RANGE=PQ`. In Safari on a display without HDR, kow reads
  the master first and plays an HDR-only stream with hls.js; other streams keep native HLS. WebKit now passes at
  3840x2160 and seeks; Chrome is unchanged (passes, video passed through). Headless WebKit reports no HDR display,
  so it matches Safari on an SDR display only. Safari itself is checked by hand.
- App bug (2026-12-17, fixed the same day): Top Gun: Maverick was requested in Ultra-HD on `launch --usenet` (run
  `2026-12-17T18-25-58`), and no grab was made in 20 min. The request's search job ended in 6 ms with `wanted 0,
  searched 0`. An interactive search with the same profile finds 90 fitting releases (2 indexers, no errors), so the
  triage is product. The request search builds the film's item and keeps it only when it is not covered and
  `Item::wanted(profile)` (`crates/acquisition/src/titles.rs:1192-1217`, `search_request`); that kept nothing. The
  wanted sweep then logs `title search: no quality profile` for the film. The film has no profile of its own,
  `Movies 4K` has no library profile and the run has no server default, so `profile()` falls through
  (`titles.rs:613-631`). That text is now the request's reason.
  Cause: a request's profile never reached its title. The catalog wrote a request's other title settings onto the
  film row but not its profile, and the request search read the film's own profile (none) before it used the
  request's. Fix: the request's profile is written onto a title that has none (`crates/catalog/src/monitoring.rs`),
  and the request search judges by the request's profile alone (`TitleSearch::title_judged_by`). Run
  `2026-12-17T20-53-48` (The Dark Knight, Ultra-HD): grabbed and imported a 2160p remux in 30 s, played and seeked; the
  film row has the Ultra-HD profile. The `--usenet` launch copies the seed's profiles without a server default, which
  a real server never has (the first profile becomes the default); the journey still passes without one.
- When no grab is made, the journey runs the same search itself, with the request's profile, through
  `POST /admin/release-searches`. It grabs nothing. If a release fits, the triage is `product`; if none fits, it is
  `release/indexer` (`add-import.no-grab.json`). Before 2026-12-17 every missing grab was `release/indexer`.
