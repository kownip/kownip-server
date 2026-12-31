<h1 align="center">kownip</h1>

<p align="center">
  <strong>A self-hosted media server for the films and series you own.</strong><br>
  Browse your libraries, play them in any browser, host a Watch Party, and let other apps read the same files.
</p>

<p align="center">
  <img alt="Status: pre-alpha" src="https://img.shields.io/badge/status-pre--alpha-orange">
  <img alt="Rust 1.100" src="https://img.shields.io/badge/rust-1.100-b7410e">
  <img alt="Image: ghcr.io/kownip/kownip-server:dev" src="https://img.shields.io/badge/image-ghcr.io%2Fkownip%2Fkownip--server%3Adev-2496ed">
</p>

<p align="center">
  <img src="docs/screenshots/home.jpg" alt="The kownip home screen, with Continue watching" width="900">
</p>

> **Pre-alpha.** kownip is under active development. There are no releases yet, settings and the database schema
> still change, and an old data folder is not migrated.

## What it does

- **Plays your files in the browser, mostly without re-encoding.** The built-in vod engine turns MP4, MKV and WebM
  into HLS and DASH by copying the compressed frames. When a device cannot play a file, kownip transcodes it with
  ffmpeg, with hardware encoders (NVENC, VAAPI, QSV, VideoToolbox) when there are any, and tone-maps HDR to SDR.
- **Organises libraries of films and series** with artwork and details from TMDB (and TVDB), a fast in-app search,
  watch state, resume and next-episode.
- **One web app for viewers and admins.** The viewing app (home, libraries, title pages, the player) and the admin
  portal (dashboard, libraries, users, jobs, hardware, settings, logs) are served by kownip itself at `/app/`.
- **Watch Party.** A room keeps everyone's player in step: play, pause and seek reach every device in the
  room, across accounts.
- **Accounts that fit a household:** passkeys and passwords, per-library access, and per-user preferences.
- **Other apps can read the library:** a `.strm` export for Jellyfin, Emby, Kodi and Plex; WebDAV; an NFS export;
  and a local mount (FUSE on Linux).
- **Optional acquisition, off by default:** requests, indexers, download clients (SABnzbd, NZBGet, qBittorrent,
  Transmission, Deluge) and a release engine in the style of Sonarr and Radarr, plus an in-house Usenet engine that
  can stream a release before it is downloaded.

## Screenshots

**Title pages** for series and films: artwork, details, seasons and episodes, and the audio and subtitle tracks.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/title-series.jpg" alt="A series page: Derry Girls"></td>
    <td width="50%"><img src="docs/screenshots/title-anime.jpg" alt="A series page: Frieren"></td>
  </tr>
  <tr>
    <td colspan="2"><img src="docs/screenshots/title-movie.jpg" alt="A film page: Ratatouille"></td>
  </tr>
</table>

**Libraries**: all libraries on the server, and each library as a poster grid with genre filter, find and sort.

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/libraries.jpg" alt="All libraries"></td>
    <td width="50%"><img src="docs/screenshots/library.jpg" alt="The Anime library"></td>
  </tr>
</table>

**The admin portal**: the server's health, libraries, jobs, users, playback and settings.

<p align="center">
  <img src="docs/screenshots/admin-dashboard.jpg" alt="The admin dashboard" width="900">
</p>

## Run it with Docker

Every push to `main` publishes `ghcr.io/kownip/kownip-server:dev` for amd64 and arm64, and `:sha-<7 chars>` to pin one
commit. There is no `:stable` tag until the first release.

```bash
docker run -d --name kownip \
  -p 23976:23976 \
  -p 23976:23976/udp \
  -v /path/to/kownip-config:/config \
  -v /path/to/media:/media:ro \
  -e PUID=1000 -e PGID=1000 \
  ghcr.io/kownip/kownip-server:dev
```

Or with Compose:

```yaml
services:
  kownip:
    image: ghcr.io/kownip/kownip-server:dev
    ports:
      - "23976:23976"
      - "23976:23976/udp"
    volumes:
      - /path/to/kownip-config:/config
      - /path/to/media:/media:ro
    environment:
      PUID: "1000"
      PGID: "1000"
    restart: unless-stopped
```

Then open `http://<host>:23976/app/` and create the first admin.

- **All state is in `/config`:** the database, the settings file, logs and the transcode cache. Back up that folder.
- **kownip never runs as root.** The entrypoint starts it as `PUID`:`PGID` (default 1000:1000) and gives `/config` to
  that user. With `--user` it runs as that user, and `/config` must already belong to it.
- **ffmpeg is in the image** (jellyfin-ffmpeg, with `zscale` and `tonemap`), so transcoding and HDR tone mapping work
  with no GPU. For hardware transcoding pass the device in, for example `--device /dev/dri` (Intel and AMD) or
  `--gpus all` with the NVIDIA runtime.
- **The apps find the server by themselves** on the local network through the UDP port (`-p 23976:23976/udp`). Keep the
  number 23976 for both ports on the host: the apps ask there, and connect to the port the server names. With host
  networking (`network_mode: host`, no `ports`) they also find it through mDNS (Bonjour), which does not pass Docker's
  own network. Without either, people may have to type the address. Do not forward the UDP port in your router.
- **The local mount** needs `--device /dev/fuse --cap-add SYS_ADMIN`.

Build the image yourself with `docker build -t kownip .` (see `Dockerfile`).

## Build from source

Needs the Rust toolchain in `rust-toolchain.toml` (with rustfmt and clippy), Node 22 for the web app, and ffmpeg for
transcoding.

```bash
cargo build --locked --release                 # target/release/moss
(cd kow && npm ci && npm run build -w @kow/app)  # the web app, in kow/dist/app

KOWNIP_SERVER_WEB_DIR=kow/dist/app target/release/moss
```

`target/release/moss --help` lists the command-line options. For development, `./dev` (in the repo root) runs the
server and the web app's dev server together.

## Configuration

Every setting has an environment variable `KOWNIP_<AREA>_<NAME>`, and the list of all of them is the settings
registry (`crates/config/src/registry.rs`). For each setting kownip uses the first of these that has a value:

1. the stored value, set in the admin portal (source `file` or `stored`)
2. the environment variable (source `env`)
3. the default

Five settings can be set only by environment variable, because kownip needs them before it can open its store:

| Variable | Meaning |
|---|---|
| `KOWNIP_SERVER_HTTP_ADDR` | Address kownip listens on. The image sets `0.0.0.0:23976`. |
| `KOWNIP_SERVER_DATA_DIR` | Data directory. The image sets `/config`. |
| `KOWNIP_SERVER_DB_DRIVER` | `sqlite` (default) or `postgres`. |
| `KOWNIP_SERVER_DB_DSN` | Database DSN. Default: `<data dir>/moss.db`. |
| `KOWNIP_SERVER_CONFIG` | Path of the settings file. Default: `<data dir>/settings.toml`. |

All other settings can be changed in the admin portal (or with `PATCH` on the settings API):

- **Plain settings** are saved in the settings file, a TOML file with one table per page (for example `[playback]`,
  `link_ttl = "6h"`). kownip reads it once at start and writes it on each change (mode 0600). A bad file stops the
  start, and the error names the key.
- **Secrets** (for example the TMDB API key) are saved in the database and are never shown again.
- **Start-up settings** (web dir, segment duration, metadata language and country, ffmpeg path, cache sizes, session
  lifetimes, secure cookie, HTTPS and acquisition) are read once at start. After a change the API reports
  `restart_required` until kownip restarts.

`KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES` (default 1 GiB) caps the memory that parsed media files keep between requests.
The files used least recently go first; a file that alone needs more is still played and is the only one kept. A
24-hour file can need several hundred MB.

`KOWNIP_ACQUISITION_USENET_CACHE_BYTES` (default 8 GiB, 0 turns it off) caps the disk space for parts of films that are
played from Usenet, so that a second viewer does not download them again. They are encrypted, in `cache/usenet-articles`
under the data folder, and are deleted at every stop and start. kownip leaves 10 % of the volume free, but at least
5 GiB and at most 50 GiB: on a fuller disk the cache is smaller, or off. A change applies at once.

The TMDB key: kownip uses the key saved in the admin portal, then `KOWNIP_METADATA_TMDB_API_KEY`; without one it
uses its built-in key when it has one; with neither, TMDB lookups are skipped.

The first admin is created at the first-run screen (`POST /api/v1/auth/setup`). That endpoint is open while no user
exists and closes after the first one.

### Acquisition

kownip is a media server for the libraries you have. It can also find and download new media: requests, indexers,
download clients and monitoring. This is off by default.

To turn it on, set `KOWNIP_ACQUISITION_ENABLED=true`, or change the setting in the admin portal, then restart kownip.
While it is off:

- None of it runs, and its API routes answer 404. `GET /api/v1/server` says `acquisition: false`.
- kownip keeps your requests, indexers, download clients and history. They are there again when you turn it on.
- The app shows only the titles and episodes that kownip has. It does not search the metadata providers for others.
- A `.strm` export holds all files.
- Files that stream on demand from Usenet or torrents do not play.

### HTTPS

kownip can serve HTTPS and HTTP/2 on a second port, with your own certificate. It creates no certificates. A proxy in
front of kownip that serves HTTPS needs none of this.

| Setting | Default | Meaning |
|---|---|---|
| `KOWNIP_SERVER_TLS` | `false` | Serve HTTPS. The HTTP port stays on. |
| `KOWNIP_SERVER_TLS_PORT` | `8443` | The HTTPS port, on the host of `KOWNIP_SERVER_HTTP_ADDR`. |
| `KOWNIP_SERVER_TLS_CERT` | | Certificate chain, a PEM file (absolute path). |
| `KOWNIP_SERVER_TLS_KEY` | | Its private key, a PEM file without a password (absolute path). |
| `KOWNIP_SERVER_TLS_REDIRECT` | `false` | Send clients of the HTTP port to HTTPS. |

All of them apply after a restart. A renewed certificate does not need one: kownip reads both files again every
minute, and keeps the old pair until the new one fits. `GET /api/v1/admin/server/tls` shows the certificate in use and
the last problem.

- **A wrong setup** (a missing file, a key that does not fit, a port in use) is refused when you save it in the admin
  portal. At start it stops kownip, and the error names the setting and the file. To start without HTTPS, set
  `tls = "false"` under `[server]` in the settings file, or `KOWNIP_SERVER_TLS=false` when the environment turned it
  on. The settings file wins over the environment.
- **Passkeys** need a certificate that the browser trusts, and a public URL that is the HTTPS address with its port,
  such as `https://media.example.com:8443`.
- **The redirect** does not apply to `/healthz`, to this computer and to trusted proxies. It does apply to links that
  other apps have (`/x/`, `/dav`, `.strm` files): an app that does not follow a `308`, or does not trust the
  certificate, needs an `https://` base URL first.

The playback signing key is new on each start and is not stored, so playback links from before a restart stop
working.

## Database and backup

A standalone instance uses SQLite, stored at `<data dir>/moss.db` unless `KOWNIP_SERVER_DB_DSN` says otherwise.
Postgres is supported by the code but is reserved for a future clustered deployment (issue #4).

To back up, stop kownip and copy the whole data directory. It holds the database and `settings.toml`, and both are
needed: the file holds the plain settings and the database holds the secrets. If you moved either with
`KOWNIP_SERVER_DB_DSN` or `KOWNIP_SERVER_CONFIG`, copy those paths too.

## Development

The repo holds the whole stack. **moss** is the server and API, **vod** the streaming engine it embeds, and **kow**
the web app. These names are internal; anything a user installs or sees says kownip.

```
Cargo.toml, Cargo.lock    the workspace: the moss package at the root and the crates under crates/
src/                      the app and HTTP server (src/lib.rs), the moss binary (src/main.rs), extra binaries (src/bin/)
crates/                   library crates, one per area: platform, config, accounts, catalog, scan, metadata,
                          search, playback, files, jobs, acquisition, download, release, usenet, par2, admin, discovery
crates/vod/               the vod engine (remux to HLS and DASH, optional transcode); see crates/vod/README.md
crates/vodengine/         the one crate that depends on vod (scripts/check-vod-boundary.sh)
mocks/                    kownip-mocks: stand-ins for tests and offline development; never product code
kow/                      the web app (React, TypeScript, Vite); see kow/README.md
api/openapi.yaml          the HTTP API spec, embedded in the binary; kow generates its types from it
migrations/               the SQL schema, embedded in the binary
seed/                     what ./dev fills a development server with; see seed/README.md
Dockerfile, docker/       the container image
tests/, testdata/         integration tests and their fixtures
benches/, examples/       benchmarks and small runnable programs
scripts/                  checks run by make check, and the ./dev helpers
```

```bash
make check          # the gate: fmt, clippy, tests and the boundary checks
make check-quick    # the same, only for the packages your change touches
make vod-check      # the heavy vod gate, for changes under crates/vod
```

`make check` needs an ffmpeg with `zscale` (Homebrew: `ffmpeg-full`; the plain `ffmpeg` has none, and the HDR tests fail
with it) and vod's test media, which it copies from `~/.cache/kownip-vod` (`crates/vod/tests/README.md`). The contract gate (`cargo test --lib spec_gate`) sends a request for every operation
of `api/openapi.yaml` through the router and checks each answer against the spec. Postgres tests are separate: start
a throwaway Postgres, set `KOWNIP_TEST_POSTGRES_DSN`, and run `cargo test -p moss-platform db::tests`.

Commits follow [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `docs:` and so on).

### Offline development: kownip-mocks

`mocks/` (the `kownip-mocks` package) holds every stand-in: a fake TMDB and TVDB API, a canned vod engine and the
request-recording HTTP fakes of the tests. Workspace packages take it only as a dev-dependency, so moss never links it
(`scripts/check-mock-boundary.sh`). Its `kownip-mocks` binary serves the fakes to a local moss:

```bash
make mocks                                               # builds the kownip-mocks binary
cargo run -p kownip-mocks -- --tmdb-addr 127.0.0.1:18090  # serves a small catalogue
KOWNIP_METADATA_TMDB_BASE_URL=http://127.0.0.1:18090/3 KOWNIP_METADATA_TMDB_API_KEY=any target/release/moss
```

`./dev mock` starts a whole instance on an empty throwaway folder: the mocks, kownip with sample films, shows and test
users, and the web app. It needs no keys or accounts; the first run downloads 65 MB of media. `./dev offline` runs
kownip on a throwaway copy of your data with only the fake TMDB and TVDB: no indexer and no download client, because the
copy's libraries are your real folders. What `./dev mock` is filled with is in [`seed/`](seed/README.md).

## Credits and third-party code

- **InfiniDysk** (MIT, `LICENSES/infinidysk-MIT.txt`): parts of `moss-usenet` and `moss-par2` are derived from
  InfiniDysk; each file carries its source path and revision in its header:
  - `crates/usenet/src/`: `nntp/` (`mod.rs`, `article.rs`, `breaker.rs`, `client.rs`, `connection.rs`,
    `downloads.rs`, `metrics.rs`, `missing.rs`, `pool.rs`, `resolve.rs`, `tls.rs`, and `tests/`), `nzb.rs`,
    `layout.rs`, `reader/` (`mod.rs`, `cache.rs`, `gaps.rs`, `tests.rs`), `archive/` (`mod.rs`, `crypt.rs`,
    `member.rs`, `rar.rs`, `sevenzip.rs`, `tests/rar.rs`), `plan/` (`mod.rs`, `archive.rs`, `names.rs`), and
    `testkit/` (`mod.rs`, `corpus.rs`, `server.rs`).
  - `crates/par2/`: `src/` (`lib.rs`, `field.rs`, `plan.rs`, `repair.rs`, `verify.rs`) and `tests/` (`par2.rs`,
    `plan.rs`, `repair.rs`, `verify.rs`).
- **usenet-rs** (MIT, `LICENSES/usenet-rs-MIT.txt`): the yEnc SIMD kernels in `crates/usenet/src/yenc/` (`simd.rs`,
  the SIMD data loop in `mod.rs`, and the kernel agreement tests in `tests.rs`).
- **SharpCompress** (MIT, `crates/usenet/src/archive/testdata/LICENSE-SharpCompress.txt`): archive test fixtures in
  `crates/usenet/src/archive/testdata/`.
- **nfsserve** (BSD-3-Clause, `vendor/nfsserve/LICENSE`): vendored with kownip's fixes (`vendor/nfsserve/KOWNIP-PATCH.md`).
- **TRaSH Guides** (MIT, `LICENSES/trash-guides-MIT.txt`): the presets of quality profiles, custom formats and sizes are a
  copy of their JSON (`crates/acquisition/presets/trash-guides.json`, written by `scripts/refresh-trash-guides.py`). The
  TRaSH Guides do not endorse kownip.
- **liquid-glass-js** (MIT, `LICENSES/liquid-glass-js-MIT.txt`): the bending, the edge light and the tint of the player's
  liquid glass buttons are derived from its shaders (`kow/apps/app/src/player/glass/shaders.ts`).
- **jellyfin-ffmpeg**: the ffmpeg build in the container image, from the Jellyfin project.
- Film and series data and artwork come from [TMDB](https://www.themoviedb.org/). kownip uses the TMDB API but is not
  endorsed or certified by TMDB.
- **Download engine icons** (`kow/apps/app/public/third-party/engine-icons/NOTICE.txt`): the qBittorrent, Transmission, Deluge, SABnzbd and
  NZBGet icons in the web app. They are separate files, not part of kownip's own code, and each keeps the license or
  permission named in that notice (mostly GPL).

## License

kownip is licensed under the [GNU Affero General Public License, version 3](LICENSE) (AGPL-3.0-only). Copyright (c) 2026
the kownip contributors. If you run a modified kownip as a service for other people, the AGPL requires you to offer them
your source.

Third-party code and assets listed under "Credits and third-party code" keep their own licenses; their texts are in
`LICENSES/` or next to the files.
