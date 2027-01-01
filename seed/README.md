# Seed layers

What `./dev` fills a data folder with, so a dev instance has users, libraries, media and (with the mocks) an indexer
and a download client. moss knows nothing about it: the rows go in through moss's own API.

    ./dev mock                 a whole throwaway instance from the base layer; no network, keys or accounts
    ./dev seed                 fill .data (or $DEV_DATA_DIR); a second run changes nothing
    ./dev seed --layers base   without this machine's extra layer
    ./dev reset                move .data to .data-old/<stamp>, then seed a new one
    ./dev seed-export          write this machine's extra layer from .data

In a worktree (not the main checkout), `./dev`, `moss`, `slow` and `public` run on a throwaway copy of `.data` without its
indexers and download clients, and `seed` and `reset` are refused: the branch's moss would migrate the real database.
`--real-data` turns that off; a `DEV_DATA_DIR` is used as it is.

| Layer | Where | What |
|---|---|---|
| base | `seed/base/` (see its README) | the same everywhere, nothing secret: sample media, users with public passwords, a quality profile, the mocks |
| extra | `$KOWNIP_SEED_DIR`, else `.secrets/moss-seed/` beside the main checkout | this machine's own rows. Never in a repo |

`./dev offline` seeds nothing: it runs on a throwaway copy of `.data`, without its indexers and download clients, and
with only the fake TMDB and TVDB. The copy's libraries are the real folders, so a mock download could replace a real file.

The extra layer goes over the base: a row with the same name (ignoring case) replaces the base row, and `drop` removes
one. `./dev mock` never reads the extra layer.

**A folder with no `seed.toml` is a legacy one** (`seed.sql`, `secret.key`, `users.json`): it is applied alone, as
before there were layers. To move to TOML, export into a new folder: `KOWNIP_SEED_DIR=<new folder> ./dev seed-export`.

## Files of a layer

All but `seed.toml` may be left out. An unknown key is an error.

| File | Rows |
|---|---|
| `seed.toml` | `name`; `hosts`: the machines it may run on (needed in an extra layer; with or without the domain); `drop`: `"indexer:NAME"`, `"client:NAME"`, `"profile:NAME"`, `"user:NAME"`, `"library:NAME"` |
| `provision.toml` | `[[indexer]]` and `[[download_client]]` (with `[[download_client.account]]`), with the field names of `api/openapi.yaml`. `download_client` pins an indexer to a client by name. `requires = "mocks"`: only in `./dev mock`, where the mocks run |
| `profiles.toml` | `[[quality_profile]]`: `name`, `qualities` (worst first), `cutoff`, `upgrade_allowed` |
| `users.toml` | `[[user]]`: `username`, `display_name`, `kind` (`admin`, `power`, `family`, `kids`, `guest`), `libraries` (`"all"` or names) and a password |
| `libraries.toml` | `[[library]]`: `name`, `kind` (`movies`, `shows`), `root`, and optionally `scan_schedule`, `auto_metadata`, `watch_party_sharing` |
| `catalogue/` | more titles for the TMDB/TVDB fake, as in `seed/base/catalogue`, for `./dev offline` |
| `seed.sql` | custom formats, quality profiles and quality sizes, from `./dev seed-export --sql`: one `BEGIN; … COMMIT;` of plain `INSERT`, `REPLACE`, `UPDATE` and `DELETE` on those tables; anything else is refused |
| `usenet-layouts/` | copied into the data folder |

`${SEED_MEDIA}` is the data folder's own tree of the sample media (hard links into the shared cache, so moss may rename
and delete in it) and `${MOCKS_PORT}` the port of the mocks.

**Secrets are references:** `api_key_file = "secrets/x"` (relative to the layer) or `api_key_env = "NAME"`, and the same
for `secret` and `password`. A value in the file is refused, except the base users' passwords. When an indexer or client
moves to another address its secret must be named, because moss does not send a stored secret to a new address.

## What a seed changes

Everything is read, fetched and built first. Then conflicts are looked for before the data folder is written to: a
missing library root, two libraries at one root, an indexer whose client is not there, an admin who cannot sign in, a
library with the same name elsewhere, a changed address without its secret. In a folder that has a database, moss runs on
it for that check, and may migrate the database and do its scheduled jobs; the seed itself has written nothing then.

What the check cannot see is a row that moss refuses when it is sent (a quality it does not know, say):

- **`./dev seed`** stops there and keeps what came before; the next `./dev seed` goes on from there. A `seed.sql` goes in
  whole or not at all. (A legacy layer makes its users only in a folder that has none: when that stops half way, run
  `./dev reset`.)
- **`./dev reset`** puts the old folder back as it was and deletes the new one.

Ctrl-C (or TERM, HUP) does the same: the download or build stops, moss is stopped (30 s, then killed), and `./dev` says
what is in the folder and exits non-zero. If `./dev reset` itself is killed (SIGKILL, power), the old data is in
`.data-old/<stamp>`.

How rows are changed:

- Rows are found by name. Rows no layer names are left alone, and nothing is deleted.
- An indexer or client changed in the app goes back to what the layer says; fields the layer does not name are kept.
- A profile that exists, a password changed in the app, and users the seed did not make are kept. Library access is only
  added.

`<data>/dev-seed-state.json` remembers what was sent (as keyed hashes, no values).

## Public passwords

The base users' passwords are in `seed/base/users.toml` for everyone to read. While a data folder has one, `--lan`,
`./dev public` and `scripts/dev/phone-preview.sh` are refused, and kow listens on 127.0.0.1. `phone-preview.sh` and
`./dev kow` forward to a moss they did not start: they look up the data folder of the one that listens on the port, and
when they cannot tell, they refuse or stay on 127.0.0.1.

The other way round, `./dev` does not start a moss with public passwords (`./dev mock`, or any preset on such a folder or
a copy of it) while a phone preview or a kow already forwards the network to its port. It looks at what listens beyond
127.0.0.1 on :4174 and on this instance's own preview and kow ports, and at the `KOW_API_TARGET` of that process; when that
cannot be read, it refuses too. The message names the port and what to stop, or the port offset to use. `./dev seed` and
`./dev reset` are refused while any process has the folder's `moss.db` open, so a moss that runs never gets these users.

To open a folder up, change the passwords or disable the users in the app, or replace or `drop` them in the extra layer
before the folder is seeded.

## A second instance

`KOWNIP_DEV_PORT_OFFSET=1000 ./dev mock` adds 1000 to every port. The other presets also need `DEV_DATA_DIR`.
`./dev mock --scenario NAME` picks how the indexer and SABnzbd behave (`mocks/scenarios/`), `--media full` the big set.

Tests: `node --test scripts/dev/*.test.mjs`.
