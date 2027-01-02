# A server downloads a requested 4K film from Usenet into a library

An admin requests a 4K film that no library has. moss searches the indexers, grabs one release, and the
built-in Usenet engine downloads it in download mode (`on_demand: false`): it checks every article first
(`verify: full`), writes only the playable files, and the import moves them into the library folder under the naming
scheme. The request becomes available, the library counts and Insights grow by the film, a viewer can find and play
it, and nothing is left behind (no queue entry, no partial file, no job folder).

Each run uses one film that no earlier run used, and first deletes the previous run's film with its files, so the
library and the NAS do not grow.

This feature runs against a real server, not a private `launch`: by default **kn-dev**
(`https://kn-dev.kownip.com`, CT 220 on roku, `kownip/.agents/notes/test-host-kn-dev.md`), with the tools in
`server/`. It uses the real indexers and the real Usenet account and downloads whole films.

## Sub-features

- `dl-pick` `download.py pick` takes a film from `films-4k.json` that this feature never used (else the one used
  longest ago), writes it to the used list (`rotation.json`) and makes the run's evidence folder.
- `dl-cleanup` `download.py cleanup` deletes the previous run's film with its files
  (`DELETE /api/v1/admin/movies/<id>?delete_files=true`), removes its open grab and cancels its open request.
  `verify` then checks that no file of that film is left (`previous-deleted`).
- `dl-request` the film from online search is requested into the library in the `VERIFY_PROFILE` profile (default
  `Ultra-HD`; `POST /api/v1/requests`): an admin's request is `wanted` at once, approved by that admin, with `search`
  on.
- `dl-duplicate` a second request for a film whose request is still open answers 409 `request_exists` and makes no
  second grab.
- `dl-grab` within seconds the request is `grabbed`: one grab, `protocol: usenet`, a 2160p quality
  (`GET /api/v1/admin/grabs`).
- `dl-check` the queue shows `checking` / "Checking articles" with `step_percent`, then `downloading` with
  `remaining_bytes` falling (`GET /api/v1/admin/download-queue`, the admin Download page).
- `dl-cap` the server never holds more Usenet sockets than its client's `connections` (counted in the container's
  network namespace on the host).
- `dl-import` the grab reaches `imported` ("imported 1 file(s)") and the request `available`; the queue is empty and
  nothing was blocklisted since the baseline.
- `dl-files` the film has one file, named as `POST /api/v1/admin/naming/test` (`movie_id`) says, owned by the server's
  user; no `*.kownip-partial`; the engine's job folder is gone (`remove_completed`). `ffprobe` finds video and audio.
- `dl-library` `GET /api/v1/libraries` counts one more film and file than the baseline (`unprobed` 0, `unmatched` 0);
  `size_bytes` grows by the film's file and equals the files on disk. It is smaller than the grab size: PAR2 files and
  archive overhead are never downloaded.
- `dl-history` each film's history (`GET /api/v1/admin/movies/<id>/history`) has `grabbed` and `imported`, and no
  `download_failed`. `imported` is written by the library scan after the import, so it can lag by a few seconds.
- `dl-indexers` the indexers' `grabs_used` goes up by 1 and `queries_used` goes up.
- `dl-insights` Admin › Insights › Library `added.movies` goes up by 1, and `added.bytes` by the film's file size. Insights has no download, grab or byte-rate figures (moss records none).
- `dl-dashboard` Admin › Dashboard `library_counts` matches the library.
- `dl-search` the film is a library hit in `GET /api/v1/search?q=<title>`, for the admin and for a viewer granted the
  library.
- `dl-play` a viewer granted the library sees the film in it, opens it from search (hit → details dialog → Open),
  presses Play, and the picture moves; a seek to the middle plays on. Admin › Playback then has the viewer's row.

## How to get to it (user POV)

- Admin: Library settings → add a movie library on a writable folder, set its quality profile. Search for a film,
  open its card under "Not in your library", the options button, Request. Watch Admin › Download, then Admin › Download ›
  History, Requests, Libraries, Insights.
- Viewer: Browse libraries → the library; or Search → the film → Open → Play.

## Driving it with verify-kownip

Preconditions:

- The server runs the image under test and answers at `KOWNIP_URL`. Its admin is the seed admin
  (`VERIFY_SEED_DIR/users.json`; on kn-dev the five seed users exist).
- A built-in Usenet client (`kind: usenet`) with `on_demand: false`, `verify: full`, and `connections` inside this
  host's budget: Newshosting allows 100 connections over every client, starr's nzbdav holds 50, and the rest is split
  between the developer's moss and kn-dev (25 each since 2026-12-17). Count them before you start.
- A movie library named `VERIFY_LIBRARY` (default `Movies`) whose root the server can write (kn-dev:
  `/mnt/chubby/movies` on the NAS). The checks count from the baseline, so other films may be in it. A quality profile
  named `VERIFY_PROFILE` (default `Ultra-HD`). A 4K remux is 40 to 80 GB: the NAS needs that room.
- Room for the downloads where the engine writes: `<data_dir>/usenet/<category>/<release>/` (not configurable;
  `completed_folder` is for blackhole clients only). On kn-dev `/config/usenet` is a symlink to
  `/mnt/chubby/movies/.kownip-usenet` (the scanner skips dot folders), so a 20 GB film does not fill the 24 GB data
  disk and the import is a hardlink on the same mount.
- The viewer (`VERIFY_VIEWER`, default `family`) is granted the library (`PUT /api/v1/admin/users/<id>/libraries`): a
  new library is granted to nobody.
- `ssh` to the container's host (`VERIFY_SSH`) for the socket, disk and file checks; `npm install` in `kow/` and
  Google Chrome for `play.mjs`.

```sh
D=.agents/skills/verify-kownip/server
python3 -I $D/download.py pick       # this run's film and evidence folder
python3 -I $D/download.py cleanup    # delete the previous run's film and files
python3 -I $D/download.py baseline
python3 -I $D/download.py request
python3 -I $D/download.py watch      # until the request is available or the grab fails; logs sockets against VERIFY_USENET_CAP
python3 -I $D/download.py verify     # dl-grab .. dl-search, one PASS/FAIL line each, then the triage of a failure
VERIFY_EVIDENCE=$(python3 -I $D/download.py evidence) node $D/play.mjs "$(python3 -I $D/download.py film)"
```

`pick` comes before `cleanup`: `pick` moves the last film to `previous` in `rotation.json`, and `cleanup` deletes
`previous`. `cleanup --titles <name>...` deletes films by name instead, once, for films that no run recorded.

Triage: a failure is never skipped or retried. `verify` prints a `TRIAGE` line (also in `triage.txt` and on the used
list): `release/indexer` when no grab was made or the grab failed in the download, `product` otherwise. Read the
evidence before you agree with it.

`dl-duplicate`: while a request is still `grabbed`, `POST /api/v1/requests` with the same `metadata_id` and library
must answer 409 `request_exists`.

Proof: the run's evidence folder (`download.py evidence`; `kow/e2e/.state/verify-kownip/evidence/server-download-movie-usenet-<time of pick>`, or `VERIFY_EVIDENCE`)
holds `00-cleanup/`, `00-baseline/`, `01-request/`, `watch.log`, `10-verify/` (every API answer, `filesystem.txt`, `ffprobe.txt`,
`checks.json`) and `11-play/` (screenshots, ARIA snapshots, playback answers, video facts, `checks.json`).

## Gotchas

- 2026-12-17, first rotating run: cleanup deleted 12 Angry Men, Schindler's List and The Shawshank
  Redemption with their files (all 204). The pick was Jurassic Park (1993):
  `Jurassic.Park.1993.REPACK.2160p.UHD.Blu-ray.Remux.DV.HDR.HEVC.DTS-X.7.1-CiNEPHiLES` (75.2 GB grab, 66.3 GB file,
  `Remux-2160p Proper`). `verify` 23/23, `play.mjs` 10/10 (3840x2160 in Chrome, seek to 63 min). That run used the
  old shared folder `server-download-2026-12-17`.
- The blocklist is server-wide and kn-dev had 48 entries from earlier work: `verify` checks only for entries added
  since the baseline.
- A finished request (`available`) and an imported grab cannot be deleted through the API: `DELETE /requests/<id>`
  cancels only open requests, and `DELETE /admin/grabs/<id>` answers 409 `grab_closed`. Deleting the film leaves
  those rows; Admin › Requests and Download › History keep growing by one row per run.

- 2026-12-17 on kn-dev (`sha-dc2fc41`), before the rotation: three films (12 Angry Men 7.1 GB, The Shawshank Redemption 10.5 GB,
  Schindler's List 18.2 GB, all `bluray-1080p` x265) went from request to `available` in 2 to 12 minutes at about
  100 MB/s with 25 connections (peak 25). `verify` 25/25, `play.mjs` 12/12. Evidence:
  `kow/e2e/.state/verify-kownip/evidence/server-download-2026-12-17/` and `kownip/.agents/reports/kn-dev-usenet-2026-12-17/`.
- `repair: on` does nothing in download mode: PAR2 repair is only used by health checks of on-demand files, and a
  download with missing articles fails and is blocklisted (then searched again when `redownload_failed`).
- Compressed or encrypted archives are refused and blocklisted; only stored (store-mode) archive members are read.
- The admin Download page shows no download rate or time left for the built-in engine (it reports neither): TODO DR.
- Since `8340a2bc` (2026-12-15) a search hit opens a details dialog; the title page is behind its Open link
  (`getByRole('dialog').getByRole('link', { name: 'Open' })`). The search must also be scoped to the "In your
  library" region: the online results load first, and a click on them opens a request card.
- `page.waitForURL` waits for a load event that a hash route never fires: poll `page.url()` or use
  `expect(page).toHaveURL`.
- A Usenet socket count taken in the CT (or any Docker host) without `nsenter` into the container's network
  namespace reads 0.
- Admin › History is the Playback history (plays), not import history; imports are in Admin › Download › History.
