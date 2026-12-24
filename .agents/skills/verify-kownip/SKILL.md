---
name: verify-kownip
description: Drive the real kownip web app (kow on a private moss) in a browser to prove that a feature works as a user sees it, with screenshots, ARIA snapshots and API answers as evidence. Use it after a change to kow or moss that a user can see (the map covers search, the Home layout on wide windows, the rows of Home and their order, the badges on posters, the settings pages at every width, the Segments tab of the Library settings, reduce motion, the calendar, player seeking, the page scroll under the mini player, the Player settings page and the player following it, the player's quality names and PGS subtitles drawn in the browser, the player's debug info panel, the acquisition switch, what is hidden while it is off, reporting a problem with a title or a playback error to the admin's Issues page, signing in a TV with a code from Preferences, a new server that requests a 4K film from Usenet on demand and plays it, a real server (kn-dev) that downloads requested films, seasons, episodes and absolute-numbered anime from Usenet into a library, the admin Insights page after a recorded play, the admin Libraries cards with a running job, the admin page of one user, every button and menu entry of a title page, every control, key and settings row of the player, and one account with several devices in a Watch Party room), when asked to "verify in the app", or to check a bug report. Never use it against the developer's own servers on 8080, 5174 or 4174; the only real server it drives is the test host kn-dev, through `server/`.
---

# verify-kownip

This skill starts a private moss and kow dev server for one run, drives them with Playwright as a signed-in user,
and saves evidence. The feature map in `features/` says what to drive and what result proves each feature.

All commands run from the repo root. `V` is the helper:

```sh
V=".agents/skills/verify-kownip/bin/verify-kownip.mjs"
node --no-warnings $V launch    # start a private moss + kow, wait until usable, print the URLs
node --no-warnings $V launch --fresh   # the same on an empty install, with no copy of your data
node --no-warnings $V launch --usenet  # a new server with the seed's Usenet client and indexers (4 connections)
node --no-warnings $V doctor    # read-only: is this run worth driving?
node --no-warnings $V drive search-pane          # run journeys/search-pane.mjs, desktop 1280x800
node --no-warnings $V drive search-page --phone  # the same at 390x844 with touch
node --no-warnings $V drive ultrawide --webkit  # in Playwright's WebKit (Safari's engine) instead of Chrome
node --no-warnings $V drive /path/to/my-journey.mjs
node --no-warnings $V measure shot.png '[["blur","edges",{"x":0,"y":160,"width":900,"height":100}]]'  # pixel checks on any PNG
VERIFY_BROWSER=webkit node --no-warnings $V drive watch-on-demand-4k   # chrome (default), chromium or webkit
node --no-warnings $V fuzz acquisition-off --admin --phone --time 4m   # Bombadil: random exploration against properties
node --no-warnings $V stop      # stop this run, delete its data copy, keep the evidence
```

## Launch

Needs: `npm install` done in `kow/`, and a moss debug binary in cargo's target folder (it asks
cargo where that is; `cargo build -p moss --bin moss`, or set `VERIFY_MOSS_BIN`). Chrome is used when installed, else Playwright's
Chromium.

`launch` does this, and fails (after it stops what it started) if any step fails:

1. Copies the data folder (`.data` above this repo, or `VERIFY_DATA_SRC`) into a new `kownip-verify-*` folder in the
   OS temp dir. `moss.db` is copied with `VACUUM INTO`, so the copy is consistent while the real moss writes.
   `settings.toml`, `oidc`, `segments` and `images` are APFS clones. Backups, logs, the Usenet cache and transcode
   output are not copied.
2. Deletes every download client and indexer from the copy, as `./dev clean` does. A moss on a copy starts
   background work by itself, and with those rows it would use the real Usenet account, which has a hard limit of
   100 connections over all clients. Never start a moss on a copy that still has them.
3. Starts moss and Vite, each on a free port of its own, never 8080, 5174, 4174, 5175, 18080, 18090, 18091 or 23976.
   When another process answers on the port, `launch` fails and leaves that process alone. Each server is
   in its own process group. Its log is `moss.log` or `kow.log` in the evidence folder.
4. Waits until it is usable, not only up. moss `/healthz` answers, kow serves `/app/`, and the admin signs in
   (`admin` / `password12341234`, or `VERIFY_ADMIN_USER`, `VERIFY_ADMIN_PASSWORD`). The admin API shows no download
   clients and no indexers. A new viewer exists with access to every library, and moss search finds a library by
   its name for that viewer.
5. Prints the run id, both URLs, the moss binary, the evidence folder and the two user names. The passwords are only in the state
   file.

`launch --fresh` is for what a new install does. It needs no data folder, but it needs `ffmpeg` and the TMDB stub
(the `kownip-mocks` binary: `make mocks`). Instead of steps 1 and 2 it makes two movies (`Test Movie`, and `Track Test` with three audio and two subtitle tracks, library `Films`) and two series
(`Test Show` and `Breaking Bad`, library `Shows`, one episode each), does the first-run setup, and starts the stub as the metadata provider. No `KOWNIP_`
variable of your shell reaches that moss, so every setting has its default. Acquisition is thus off. A run on a copy
always has it on.

`launch --usenet` is for the path from a new server to a film on screen with the real Usenet account: request,
search, grab, on-demand import, play. It needs the local seed (`.secrets/moss-seed/` above the main checkout, or
`VERIFY_SEED_DIR`) with `seed.sql` and `secret.key` (`./dev seed-export` writes them). It does this:

1. Puts the seed's `secret.key` in a new data folder, starts moss once to make the schema, and stops it.
2. With moss stopped, copies the seed's download clients, indexers, custom formats, quality profiles and sizes (not
   its libraries: they point at the real media). The Usenet clients share 4 connections (`USENET_CAP` in the
   helper: each gets 4 divided by the number of clients, at least 1), `verify: header` and `on_demand: true`. The provider allows 100 connections over every client, and the
   developer's own moss holds 50 of them.
3. Starts moss again with acquisition on and the shell's `KOWNIP_` settings (the real TMDB key), does the first-run
   setup, and adds the empty library `Movies 4K` in the run's temp folder.
4. Starts kow and makes the viewer, as for a copy.

This run downloads real data: headers and the segments a player reads. Use it for the journeys that need it
(`watch-on-demand-4k`), then `stop`.

One run for each checkout: `launch` refuses while a run of the same `kow/` is up. Runs of different checkouts can be up
together, also with `--fresh`: the ports, the data and the state of each run are its own. Only `--usenet` is one at a time on this Mac: two would share
the account. The run's state is
`kow/e2e/.state/verify-kownip/state.json` (git-ignored).

Vite allows one dev server per checkout. If a dev server of the same `kow/` is already running, the kow log says
`Found another Vite dev process for this project` and `launch` fails. Verify a worktree (below), or stop that server
only if you started it. Do not pass `--bypass-lock`: the two servers would share Vite's dependency cache.

A moss that has the acquisition switch starts with acquisition off, and its admin routes then answer 404, so `launch`
fails at the download-client check. Set `KOWNIP_ACQUISITION_ENABLED=true` in the shell of `launch`: moss gets the
shell's environment.

To verify a branch, set `VERIFY_KOW_DIR=<worktree>/kow` on every command of the run (`launch`, `doctor`, `drive`, `stop`).
The run then serves that checkout's kow, and its state and evidence go to that folder's `e2e/.state/verify-kownip/`. The
worktree needs `npm install` in its `kow/`. If it has no moss build above it, the run uses the moss of the checkout that the
skill files are in: check `mossBin` in the output of `launch`.

## Doctor

`doctor` is read-only. Run it after `launch`, before the first drive, and again after any drive that failed in a
way you did not expect. Every line must say `ok`. It checks these items:

- Both process groups are alive, and each port is held by this run's process group, not by another server.
- moss health and the kow page answer.
- The moss binary did not change after launch, and it is newer than the last commit that changed moss's own files. A stale binary tests
  old code: rebuild, then `stop` and `launch`.
- The admin and the viewer can sign in.
- There are no download clients and no indexers, or acquisition is off. After `launch --usenet` instead: the Usenet
  clients have 4 connections at most, all together.
- moss has no open connection to a Usenet port (119 or 563). After `launch --usenet`: at most 4.

If one line is `FAIL`, do not drive. Fix the cause or `stop` and `launch` again.

## Drive

A journey is an ES module with a default export. `drive` gives it these arguments:

- `page`: a Playwright page, signed in as the viewer, desktop size (phone size with `--phone`).
- `open(who, { phone, viewport })`: a new signed-in page in its own browser context. `who` is `'viewer'` or `'admin'`.
  `viewport` (`{ width, height }`) sets a desktop size other than 1280x800.
- `app(route)`: the URL of a hash route, for example `app('/search?q=Frieren')`. kow uses the hash router.
- `expect`: Playwright's `expect`. It works outside the test runner.
- `step(text)`: writes a line to `steps.log`. Give each step the sub-feature id from the map.
- `evidence(page, label, { fullPage })`: saves `<label>.aria.txt` (the URL and the ARIA snapshot) and `<label>.png`,
  the whole scroll height with `fullPage: true`.
- `evidenceDir`: the journey's evidence folder, for a file of its own (such as a contact sheet).
- `saveJson(label, body)`: saves `<label>.json`, for an API answer that the step depends on.
- `state`: `fresh`, `usenet`, `appUrl`, `mossUrl`, and `root` (the run's temp folder; `launch --usenet` puts the
  library folder `movies/` in it).
- `api(who)`: a moss API session, the admin's if you leave `who` out: `get`, `post`, `put`, `patch`, `del`, and
  `status(path)` for a route that can be absent. Sign in again after a restart.
- `restartMoss()`: stops this run's moss and starts it on the same data and port, for a setting that applies at start.
- `phone`, `webkit` (true when the engine is WebKit), `state` (`appUrl`, `mossUrl`, `fresh`, `usenet`, `root`).

`VERIFY_BROWSER` chooses the engine: `chrome` (Google Chrome, the default when it is installed), `chromium`
(Playwright's build, without H.264/HEVC, so moss converts the video) or `webkit` (Safari's engine; kow then uses
native HLS, or HLS.js for an HDR-only stream, as headless WebKit has no HDR display). The first line of `steps.log` names the engine, and its evidence folder gets the suffix
(`watch-on-demand-4k-webkit`). Headless WebKit has no real display: treat an HDR failure there as a lead to check in
Safari, not as proof (features/watch-on-demand-4k.md, Gotchas).

`drive` first takes the viewer and the admin out of the Watch Party room that an earlier journey left them in, because Play and
Back work in another way in a room.

A journey fails on the first failed `expect`. `drive` then saves `failure.aria.txt`, `failure.png` and the stack
in `steps.log`, and exits with code 1. `PASS` as the last line of `steps.log` means every step passed.

Rules for journeys:

- Use the user's path: routes, buttons, keys and fields. Do not call internal functions or set app state.
  You can set `localStorage` only to skip a one-time tip, and say why in a comment.
- Find elements by role and accessible name first. Use placeholder text or a class only where the app gives no
  accessible handle, and record that in the feature's Gotchas.
- Assert the result that a user sees, and the API answer behind it (`page.waitForResponse` and `saveJson`).
- Never remove or loosen a check so that a journey passes. If the app is wrong, the journey fails, and the
  reason goes in that feature's Gotchas.

Existing journeys are in `journeys/`. Each one names its feature file.

Some layout bugs show only in the pixels (a blur drawn tile by tile, a black square behind a button, art that is not
drawn). `bin/pixels.mjs` measures a screenshot: `edges` (the sharpest column step against the typical step), `mean`
(luminance) and `corners` (a box's corners against the page around it). A journey passes its source to
`page.evaluate` (see `journeys/ultrawide.mjs`). For a browser that `drive` cannot run, such as real Safari through
the Safari MCP tools, save a screenshot and score it with `measure <png> <jobs>`. Prove a new pixel check against a
screenshot of the bug before you trust it.

## Fuzz

`fuzz <spec>` runs [Bombadil](https://github.com/antithesishq/bombadil) with `bombadil/<spec>.ts` against this run.
Bombadil clicks, types, scrolls and goes back at random, and checks the spec's properties in every state it reaches,
so it finds states that no journey thought of. A journey proves the paths you name; a fuzz run looks for the ones
you did not.

```sh
node --no-warnings $V fuzz acquisition-off                  # as the viewer, 1280x800, 3 minutes
node --no-warnings $V fuzz acquisition-off --admin --phone  # as the admin, 390x844 (kow's phone layout is by width)
node --no-warnings $V fuzz acquisition-off --time 10m
node --no-warnings $V fuzz acquisition-off --admin --expect-violation   # a control: passes only on a violation
```

- Needs `bombadil` on `PATH` (or `BOMBADIL`): `curl -L -o ~/.local/bin/bombadil
  https://github.com/antithesishq/bombadil/releases/latest/download/bombadil-x86_64-linux && chmod +x
  ~/.local/bin/bombadil` (`bombadil-aarch64-darwin` on a Mac). It uses Playwright's Chromium, or `CHROME`.
- It signs in through the API and gives Bombadil the `moss_session` cookie, so the run starts signed in.
- Output, in `<evidence>/bombadil/`: `<label>.trace` (replay it with the `--reproduce` command in `<label>.log`, or
  open it with `bombadil browser inspect`), `<label>.trace.txt`, `<label>.summary.json` (states, pages reached,
  violations), and `<label>.screens/` with a screenshot of each violation and of one state in 40.
- A spec exports properties and action generators only. An extractor runs in the page, so it cannot use the
  spec's top-level constants: keep its patterns inside it. Filter out clicks that would end the session or delete
  the data (see `bombadil/acquisition-off.ts`).
- A spec with no control proves little: run it once where the property must fail (`--expect-violation`).

## Evidence

Everything for run `<run>` is in `kow/e2e/.state/verify-kownip/evidence/<run>/`:

- `moss.log` and `kow.log`: the server logs.
- `<journey>[-phone]/steps.log`: each step with its time, then `PASS` or `FAIL` and the stack.
- `<journey>/*.png`, `*.aria.txt`, `*.json`: the evidence of each step.
- `bombadil/`: the output of each `fuzz` run (Fuzz).

A new drive of the same journey in the same run replaces that journey's folder. A proof states the run id, the
journey, the viewport, and the files that show each claim. It shows the action and the result, not only the
last screen.

What these runs do not isolate:

- Online search (`/api/v1/search/online`) and title details call the real metadata providers (TMDB, TVDB) with the
  keys in `~/.config`. Only the search words leave the machine.
- A request (Quick request, Request…) is written to the copy only. With no indexers and no download clients,
  nothing is searched or downloaded.
- The media files in `.content` are read, never written. moss can scan them, as the real moss does.
- `launch --usenet` uses the real indexers and the real Usenet account (4 connections at most; `doctor` checks
  it). Its grabs and downloads count against the indexers' limits.

## Cleanup

`stop` sends SIGTERM to this run's two process groups, waits up to 10 seconds, then sends SIGKILL. It deletes the
run's `kownip-verify-*` temp folder, but only a folder of that name directly in the OS temp dir. Then it deletes
the state file. It never touches the evidence folder, another server, or `.data`. It never stops a process by
name.

Run `stop` after the last drive, and after a failed `launch` if `doctor` shows anything left. To delete old
evidence, delete `kow/e2e/.state/verify-kownip/evidence/<run>/` by hand.

## A real server (`server/`)

Most features run on a private `launch`. Two features drive a server that is already running instead, the test host
kn-dev by default, because they download whole films and seasons with the real Usenet account into a real library:
`features/download-movie-usenet.md` and `features/download-show-usenet.md`. Their tools do not use `launch`,
`doctor`, `drive` or `stop`:

```sh
D=.agents/skills/verify-kownip/server
python3 -I $D/download.py pick|cleanup|baseline|request|watch|verify|film|evidence        # one 4K film
python3 -I $D/download_show.py pick|cleanup|baseline|request|anime|watch|verify|play-args|evidence  # a series and an anime
node $D/play.mjs <film title>...     # or VERIFY_EPISODES="$(… play-args)" for episodes
```

Each run picks a title that no earlier run used, from `films-4k.json` or `series-pool.json` (the used lists are in
`kow/e2e/.state/verify-kownip/rotation.json`, git-ignored; `VERIFY_ROTATION` moves it). `pick` makes the
earlier run's title the "previous" one, and `cleanup` then deletes it with its files, open requests and grabs, so the
library does not grow. A run's evidence folder is new each run (`server-<feature>-<time>`). A failure is never
skipped or retried: `verify` triages it as `product` or `release/indexer` (`triage.txt`) and records the outcome on
the used list. `journeys/watch-on-demand-4k.mjs` uses the same rotation (`bin/rotation.mjs`) on a `launch --usenet`
run.

They sign in as the seed admin (`VERIFY_SEED_DIR/users.json`) and never print a password or token. `KOWNIP_URL`,
`VERIFY_LIBRARY`, `VERIFY_VIEWER`, `VERIFY_SSH`, `VERIFY_CONTAINER`, `VERIFY_USENET_CAP` and `VERIFY_EVIDENCE` are
described at the top of each script. Never point them at the developer's own servers. Before a run, count every
client of the Usenet account (feature file, Preconditions): the provider allows 100 connections over all of them.
kn-dev is shared: its queue and history can hold other users' grabs, so the checks count only the run's own.

## Feature map

Read `features/README.md` first. It lists the features, the data each one needs, and the journeys. When the app
changes, update the map in the same change. `/pstack:maintain-verification-skill` checks the map against the app.
