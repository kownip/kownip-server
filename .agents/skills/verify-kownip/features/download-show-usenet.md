# A server downloads requested series episodes from Usenet into a library

An admin requests a whole season and two single episodes of a series that no library has, and two episodes of an
anime by their absolute numbers. moss searches the indexers and grabs a season pack for the season and one release per
episode, the built-in Usenet engine downloads them, and the import puts each file in its season folder under the
naming scheme, matched to its episode. The series title page shows the episodes as owned, and a viewer plays one.

Each run uses a series and an anime that no earlier run used, and first deletes the previous run's series and anime
with their files, so the library and the NAS do not grow. This is the series half of
[download-movie-usenet.md](./download-movie-usenet.md): the same server, plumbing and rules (`server/download.py`).

## Sub-features

- `sh-pick` `download_show.py pick` takes a series and an anime from `series-pool.json` that no earlier run used (the
  used lists `download-show-usenet` and `download-show-usenet-anime` in `rotation.json`), and makes the run's
  evidence folder.
- `sh-cleanup` `download_show.py cleanup` deletes the previous run's series and anime with their files
  (`DELETE /api/v1/admin/series/<id>?delete_files=true`), removes their open grabs and cancels their open requests.
  `verify` checks that none of their files is left (`previous-deleted`).
- `sh-season` a request for one whole season (`season: N`, 6 to 10 episodes) is searched as a season pack first (3 or
  more wanted episodes, `POST /api/v1/admin/series/<id>/search` rules): one grab names the season and imports every
  episode.
- `sh-episodes` a request for two episodes of another season (`season: M, episodes: [a, b]`) grabs one release per
  episode, or a pack that holds them.
- `sh-absolute-off` anime, Episode numbering `Seasons and episodes` and series type `standard` (the toggle off): the
  release search of each target episode (`POST /api/v1/admin/episodes/<id>/release-search`) accepts no release that
  is named only by an absolute number ("Show - 26").
- `sh-absolute-on` anime, Episode numbering `Absolute` and series type `anime` (the toggle on): every episode is in
  season 1, numbered by its absolute number (absolute 26 is S01E26); the release search accepts releases named by the
  episode's absolute number and no other; the episode search (`POST /api/v1/admin/episodes/<id>/search`) grabs one.
- `sh-import` every grab reaches `imported`; the two series requests become `available`; the queue is empty.
- `sh-files` each target episode has one file (`GET /api/v1/admin/series/<id>/files`, `episodes` names it): its folder
  and name are those that `POST /api/v1/admin/naming/test` (`episode_id`) gives (series folder, season folder,
  episode file; the anime format for the anime); no `*.kownip-partial`.
- `sh-owned` `GET /api/v1/series/<id>/episodes` has each target episode `playable`, and the series title page shows
  its row as playable (`li[data-ep]` with `data-episode-playable`), in its season.
- `sh-history` the series history has `grabbed` and `imported` and no `download_failed`.
- `sh-play` a viewer opens the series from search (hit, details dialog, Open), presses the episode's Play, and the
  picture moves.

## How to get to it (user POV)

- Admin: search for the series, open its card under "Not in your library", the options button, choose the seasons or episodes,
  Request. For an anime: the title page, More actions › Edit, Episode numbering `Absolute`; then an episode's
  actions › Search (or Manual Search to see the releases). Watch Admin › Download.
- Viewer: Search, the series, Open, the season chip, the episode's Play.

## Driving it with verify-kownip

Preconditions:

- The server and the admin as in download-movie-usenet.md (kn-dev by default, the seed admin, ssh to the host, a
  Usenet client within the host's connection budget).
- A show library named `VERIFY_SHOW_LIBRARY` (default `Shows`) whose root the server can write (kn-dev:
  `/mnt/chubby/shows`), with a default quality profile (the requests use it). The viewer (`VERIFY_VIEWER`, default
  `family`) is granted it.
- Room for one season and two episodes at 1080p (about 10 to 30 GB).

```sh
D=.agents/skills/verify-kownip/server
S="python3 -I $D/download_show.py"
$S pick        # this run's series, anime and evidence folder
$S cleanup     # delete the previous run's series and anime with their files
$S baseline
$S request     # the series: a whole season and two episodes of another season
$S anime       # the anime: toggle off, release search; toggle on, release search, episode search
$S watch       # until every grab is imported or one fails
$S verify      # one PASS/FAIL line per check, then the triage of a failure
VERIFY_LIBRARY=Shows VERIFY_EVIDENCE=$($S evidence) VERIFY_EPISODES="$($S play-args)" node $D/play.mjs
```

moss allows a few online searches per user and minute (`rate_limited`, `crates/search/src/online.rs`); `request`
and `anime` each search once, and wait 61 s when moss answers 429.

Triage: a failure is never skipped or retried. `verify` and `anime` print a `TRIAGE` line (also in `triage.txt` and
on the used lists): `release/indexer` when no release was accepted or a grab failed in the download, `product` when
moss matched, named, imported or showed it wrong.

Proof: the run's evidence folder (`$S evidence`) holds `00-cleanup-usenet/`, `00-cleanup-anime/`, `00-baseline/`,
`01-request/`, `02-anime/` (the episodes in both orders, both release searches of each episode, the toggles, the
episode searches, `checks.json`), `watch-show.log`, `10-verify-show/` (grabs, files, naming answers, episodes,
history, `filesystem.txt`, `checks.json`) and `11-play/`.

Last run (2026-12-17, kn-dev, evidence `server-download-show-usenet-2026-12-17T11-39-08`):

- Series: The Bear. The S1 pack `The.Bear.S01.2022.Complete.1080p.DSN…` was imported as 8 episodes in
  `The Bear/Season 1`. S2E01 and S2E02 came from an admin episode search (`The.Bear.S02E01/E02.MULTi.VFF.1080p.WEBRip…`),
  because the request found nothing (Gotchas). Folders and episode matches pass. All 10 rows are playable on the
  title page, and S01E01 plays (1920x1080). `play.mjs`: 11/11.
- Anime: Mushoku Tensei, absolute 24 and 25 (= S03E01 and S03E02). The toggle-off check passes. After the toggle,
  seasons 2 and later lose their rows, so there was no grab.
- `verify`: 27/42. Triage: product (the request, the file names and the anime; Gotchas).
  `queue-empty` is counted from this run's grabs since this run: another user's grab was in the queue.

## Gotchas

- App bug (2026-12-17, open): imported files have no episode title. They are named `The Bear - S01E01 - WEBDL-1080p`,
  but the scheme says `The Bear - S01E01 - System WEBDL-1080p`. This happens for the season pack and for the episode
  search grabs. When a grab has no wanted episodes, the import matches the file's numbers with an empty title
  (`crates/acquisition/src/import.rs:458-464`, `match_episodes`).
- App bug (2026-12-17, open): an episodes request on a series that was just added searched before the guide had that
  season (wanted 0). It then waits for its next search, 6 h later. Its episodes were imported through another grab
  (an admin episode search), but the request stays `wanted`, "no release found yet". `watch` would wait for it, so it
  was stopped by hand after the grabs were imported.
- App bug (2026-12-17, open): after `PATCH /admin/series/{id}/settings` `{episode_order: absolute, series_type:
  anime}`, only 14 of the 67 episode rows of Mushoku Tensei keep their ids (S1 1–11 and the specials). Seasons 2 and
  later go missing from `GET /series/{id}/episodes`, but the spec says the rows keep their ids.

- The absolute toggle is the series setting `episode_order` (kow: Edit title › "Episode numbering",
  `kow/apps/app/src/title/EditTitleDialog.tsx:172`; spec `SeriesSettings.episode_order`). A release named only by
  an absolute number matches an episode only for an anime series or one in absolute order
  (`crates/acquisition/src/wanted.rs:895`), and an anime series names its files with the anime episode format,
  which holds `{absolute}` (`crates/release/src/naming/episode.rs:150-183`). The anime case turns both on, so it
  proves the pair, not each alone.
- The anime is requested with `search: false` and `monitor: none` (season 1, episode 1, the smallest request the API
  takes): only the episode searches grab, so the run downloads two anime episodes, not a season.
- A finished request or an imported grab cannot be deleted through the API (download-movie-usenet.md, Gotchas);
  deleting the series leaves those rows.
- The season chips are named by the season's title (`Season N` unless the guide names it). `play.mjs` clicks
  `^Season N`, so a series with named seasons needs another locator. A press on the chip of the season already shown
  opens that season's details dialog, which covers the page, so `play.mjs` presses only a chip that is not pressed.
- An episode row has two `Play …` buttons when it is expanded (the disc and the row tools). `play.mjs` uses the
  first one, the disc.
