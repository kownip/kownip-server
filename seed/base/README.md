# Base seed

The seed layer that is the same everywhere (in the repo, nothing secret): sample media and a catalogue of metadata
and images, so a dev instance has a library and needs no TMDB key. A machine's own extra layer (real indexers,
clients, users) lives outside the repo.

| File | What it is |
|---|---|
| `media.toml` | the media to fetch or generate, pinned by size and hash, and the `lite` and `full` sets |
| `catalogue/titles.json` | one record per film, show and made-up edge case, for the TMDB/TVDB fake |
| `catalogue/images/` | posters, backdrops and stills the records name (webp, under 300 KB each) |
| `catalogue/unmatched.json` | files on disk that no record matches |
| `users.toml`, `libraries.toml`, `profiles.toml`, `provision.toml`, `seed.toml` | the rows (`../README.md`); the passwords are public |
| `mocks-api-key` | the dev key of kownip-mocks; it opens nothing else |
| `CREDITS.md` | licence and credit of every film, show and image |

## Fetching the media

    node scripts/dev/seed-media.mjs fetch [--set lite|full] [--dest DIR]
    node scripts/dev/seed-media.mjs verify|tree [--set lite|full] [--dest DIR]
    node scripts/dev/seed-media.mjs path [--dest DIR]

`fetch` downloads what the set needs into the cache, checks size and sha256, unpacks the zips, makes the generated
clips with ffmpeg and links everything into `<cache>/library/{Movies,Shows}` in moss's default naming (`./dev`
links its own copy of that tree per data folder: `${SEED_MEDIA}`). A complete cache makes no request. `verify` re-checks every file (no network) and
names the ones that fail, which the next `fetch` replaces; it deletes nothing. `tree` relinks the library; `path` prints it. `lite` (default) is Big Buck Bunny 320x180, 65 MB;
`full` adds the other films and Pioneer One, 1.8 GB. Generated clips are in both.

`<cache>/library.json` records the files the tool put into `<cache>/library`. Only those are removed (when they are not
in the set) or replaced; another file there is left alone, and one at a path the set needs is an error that names it.

The cache is `.seed-cache/` in the main checkout (every worktree shares it), or `$KOWNIP_SEED_MEDIA_CACHE`, or
`--dest DIR` on a host without a checkout. Needs Node 22, and ffmpeg and ffprobe with libx264. Tests:
`node --test scripts/dev/*.test.mjs`.

Downloads go to `<file>.partial`, resume with `Range`, and are renamed only after their size and hash match. A
mirror that serves wrong bytes is skipped and its bytes deleted; when all fail, the error names each URL and why.
Generated clips, and Pioneer One clips rebuilt from archive.org when R2 fails, are checked with ffprobe (duration
and streams), not by hash.

## `media.toml`

Top-level `mirrors`, tried in order (`{path}` is the entry's path on Blender's server, `{file}` its file name);
an entry's own `mirrors` replaces them. `[[film]]`: `id`, `set`, `tmdb` (its catalogue record), `title`, `year`,
`path`, `size`, `sha256`, optional `unpacks_to = {file, size, sha256}` for a zip, optional `subtitles` (each
`lang`, `path`, `size`, `sha256`; linked as `<video name>.<lang>.srt`), `licence`, `credit`. `[[show]]` with
`[[show.episode]]`: clips by `file`, `size`, `sha256`, and how to rebuild one (`rebuild_from`, `source`,
`source_size`, `source_sha1`, `cut_s`, `duration_s`, `streams`). `[generated]` and `[[generated.title]]`: clips made
from a lavfi `source` for `seconds`, named after their catalogue record; `files` is `"all"` or a list such as
`"S01E01"` and `"S01E01-E02"`; `naming = "absolute"` names files by absolute episode number.

## `catalogue/titles.json`

`{"titles": [...]}`. Each record has the fields of the TMDB fake's `Title` (`id` = TMDB id, `kind` = `movie` or
`tv`, `title`, `original_title`, `language`, `date` (`YYYY-MM-DD`, or `""` for none), `overview`, `tagline`,
`genres`, `keywords`, `companies`, `networks`, `collection`, `popularity`, `aliases` (`country`, `title`, `type`),
`seasons`, `cast`, `directors`; any may be left out) and these:

- `tvdb_id`, `imdb_id`: the other ids (real titles have real ones);
- `runtime`: minutes;
- `images`: `poster` and `backdrop` slots; an episode has a `still` slot. A slot is one of
  `{"file": "x.webp"}` (a file in `images/`), `{"status": 404}` (the image URL answers with that status),
  `{"generate": "plain", "width": W, "height": H}` (a small one-colour image the fake makes) or
  `{"generate": "huge", "width": W, "height": H}` (a large image of random pixels, so it does not compress, that the
  fake makes). A missing slot, or `null`, means no image;
- `case`: on every made-up record (and some episodes), the edge case it is there for;
- `changes_to`: fields that replace the record's own after the fake is told to change it (a refresh test).

`seasons` maps a season number (as a string) to its episodes: `number`, `name`, `overview`, `air_date`, `runtime`,
`still`, and `absolute` (anime-style numbering) and `case` where used.

Ids: real titles use their real TMDB, TVDB and IMDb ids. Made-up titles use **990000000 to 990999999** on both TMDB
and TVDB (the same number on both), far above any real id; they have no IMDb id.

## Edge cases

Each made-up record names its case. Shows: `plain-show` (the two ordinary generated shows), `many-seasons` (20),
`season-0-specials`, `missing-season` (season 2 in the catalogue, not on disk), `episode-no-still`,
`double-episode` (one file `S01E01-E02`), `absolute-numbering` (files `001` to `008` over two seasons). Movies:
`no-poster` (no poster, backdrop or overview), `poster-404`, `huge-poster` (1000x15000), `same-name` (two Echoes,
1994 and 2023), `long-title` (231 characters, one 68-character word), `one-character-title`,
`right-to-left-title`, `cjk-title`, `emoji-combining-title`, `punctuation-title` (`/`, `:`, quotes, `&`),
`long-overview`, `runtime-zero`, `future-year` (2031), `missing-release-date`, `metadata-changes`. Episode cases:
`runtime-mismatch` (Pioneer One S01E04 says 34 minutes for a 2:33 clip). `unmatched` is a file on disk with no record
(`catalogue/unmatched.json`).

## Images

`scripts/dev/seed-art.mjs --films <cache>` makes any image `titles.json` names that is missing: frames from the films
for the real titles, gradient art for the made-up ones.
