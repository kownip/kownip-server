# kownip

The kownip web app. It manages the kownip media
server and its server-side data (library, formats, metadata), in the style of
sonarr, radarr and seerr. It is one web app served at `/app/`: the viewing screens
(browse, title detail, player) and, under `/app/#/admin/`, the admin portal for the
person running the server. The portal is its own package, loaded only when someone
opens an admin route.

## Status

Early. The admin portal has an app shell, a typed kownip API client, and the Dashboard,
Libraries (with library items), Jobs (with job detail), Settings, Users and API docs pages.
Inspector, Policy, Acquisition and Logs are placeholders. The client has sign-in, Home, library and
title pages, search, preferences and the player. Open work: the GitHub issues of `kownip/kownip-server`.

## Getting started

### Prerequisites

React, TypeScript and Vite with plain CSS. Node 22 and npm.

### Install

From `kow/`: `npm install` (one install covers every workspace).

### Build, test, run

<!-- Exact commands. These must match the ones in AGENTS.md. -->

- Build: `npm run build` (output in `dist/app/`)
- Test: `npm test`
- Run: `npm run dev` (port 5174; the client is at `/`, the admin portal at `/#/admin`)

All from `kow/`. Lint is `npm run lint`; regenerate API types with `npm run gen:api`.

## Browser tests

`npm run e2e` runs the Watch Party browser suite (`e2e/`, Playwright). It is not part of `npm test`.

Before a merge run only the specs of what you changed, in Chromium, 10 minutes at most: `npm run e2e -- phone.spec.ts:42
--project=chromium`. The whole suite takes about 30 minutes and runs once in the evening. When a change of the app makes a
case outdated, correct the case in the same change: a red case that nobody looks at hides the next real fault.
Each case opens two browsers (a host and a guest), reads their player positions and checks that the room
plays in sync. The cases are in `join`, `sync`, `control`, `membership`, `resume`, `autoplay`, `hidden` and
`layout` specs. Chromium runs every case. Firefox runs the `sync` and `control` cases.

One-time setup:

- `npx playwright install firefox`. Chromium runs as the system Chrome when it is installed, because the bundled
  Chromium cannot play H.264 or HEVC. Without Chrome, run `npx playwright install chromium` too.
- Build moss: `cargo build -p moss --bin moss` in the repo root.

The global setup copies the moss data folder without its download clients and indexers (like `./dev clean`; the
original is never touched), starts moss
and the kow dev server on free ports (never 8080, 5174 or 18080), points kow at that moss, and creates fresh
users through the admin API. The teardown stops both and deletes the copy. Logs are in `e2e/.state/`.

| Variable | Default |
|---|---|
| `E2E_MOSS_BIN` | `target/debug/moss` in the repo root |
| `E2E_DATA_SRC` | the `.data` folder above kow (it holds `moss.db`) |
| `E2E_MOVIE` | `The Biggest Little Farm: The Return` (found through the search API) |
| `E2E_ADMIN_USER`, `E2E_ADMIN_PASSWORD` | `admin`, `password12341234` |
| `E2E_CHROMIUM_CHANNEL` | `chrome` when installed, else bundled Chromium |

Run one area or one browser with `npm run e2e -- sync --project=firefox`. Sync results are only
meaningful on a quiet machine: close other browsers and test runs first.
The sync limit is a 200 ms median in every browser: the app leaves a player alone that is at most 100 ms from the room
(`START_TOL`), so two players can be 200 ms apart. Set `E2E_NO_AUDIO=1` only when the machine's audio output is
hung (a video freezes after a few frames): Chromium then uses a null audio sink and Firefox mutes its elements. It is
off by default because it hides the audio warm-up behaviour. State in a report when it was used.

## Project layout

- `apps/app/`: the web app, served at `/app/`; it mounts the admin portal at `/app/#/admin/`
- `apps/app/src/admin/`: the admin portal, loaded by the app as a separate chunk
- `packages/shared/`: components, tokens, styles and sign-in shared by the app and the portal
- `design/`: approved prototypes

## Contributing

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/)
(`type(scope): subject`), checked by commitlint. See AGENTS.md for the allowed
types and the rules for worktrees and subagents.

## Agent notes

Coding agents working in kow read [AGENTS.md](AGENTS.md). CLAUDE.md imports
it, so Claude Code picks up the same rules.

### Playback transport

Supported non-Safari browsers, including Chrome and Firefox, use HLS.js through
Media Source Extensions. Safari and iOS browsers keep native HLS; browsers without HLS.js
support also use the native path. Codec capabilities sent to the server are probed
against the selected transport (MP4/MSE for HLS.js, native HLS otherwise).
Subtitle documents are
still drawn by kownip with the viewer's Preferences styles.
