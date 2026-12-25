> **Historical.** Written for the Go library, which was removed (git tag `go-final`). The concepts hold; the code samples are Go. The Rust API is in `src/api`.

# Embedding vod in another Go program

`github.com/kownip/vod` (package `vod`) is the supported library entry point.
`vod.New` returns an `*Engine` whose `Handler()` serves the same URL grammar,
manifests and segment bytes as the `vod` binary — the binary and the library
share one code path, so byte parity with the reference covers both.

Everything else in this module is under `internal/`, which Go makes unreachable
from another module. That is deliberate: the public surface is this package,
and the media maths stays free to change.

## The import

```go
import "github.com/kownip/vod"
```

Until the repository is pushed, a local checkout is consumed with a `replace`
directive:

```
require github.com/kownip/vod v0.0.0
replace github.com/kownip/vod => ../vod
```

## Quick start

```go
e, err := vod.New(vod.Options{
    Source:            vod.DirSource{Root: "/srv/vod"}, // exactly one of Root/Source
    SegmentDurationMS: 4000,                            // 0 => 4000
    RevalidateAfter:   2 * time.Second,                // 0 => 2s
    CacheSize:         64,                              // 0 => 64 parsed assets
    CacheBytes:        0,                               // optional byte cap on top; 0 = none
    Logger:            slog.Default(),                  // nil => slog.Default()
    CloseTimeout:      30 * time.Second,                // 0 => 30s
})
if err != nil {
    log.Fatal(err)
}
defer e.Close() // waits for in-flight requests, bounded by CloseTimeout

mux := http.NewServeMux()
mux.Handle("/video/", http.StripPrefix("/video", e.Handler()))
mux.Handle("/", catalog)
```

`Options.Root` is shorthand for a `DirSource` over that directory and is
resolved to an absolute path; a missing or non-directory root fails `New`
loudly. `Root` and `Source` are mutually exclusive.

## The surface

| Member | What it does |
|---|---|
| `New(Options) (*Engine, error)` | build one instance per source |
| `(*Engine).Handler() http.Handler` | the HTTP handler; serves paths without a prefix |
| `(*Engine).Probe(ctx, id) (*MediaInfo, error)` | read one item's tracks; never touches the serving cache, fires no hook |
| `(*Engine).Capabilities() Capabilities` | the advertised (Target, codec) matrix |
| `(*Engine).CanServe(info, Target) (Verdict, error)` | per-track served/refused verdict |
| `(*Engine).Location(id, Target) (string, error)` | relative manifest path, e.g. `hls/9f3a/master-v1-a2.m3u8` |
| `(*Engine).Invalidate(id)` | drop cached metadata; in-flight requests finish on their own File |
| `(*Engine).Close() error` | refuse new loads, wait for leases/index writes, close Files |
| `vod.CanServe`, `vod.Location`, `vod.CapabilityMatrix` | the same decisions without an Engine |

The DTOs (`MediaInfo`, `Track`, `Target`, `TranscodeSpec`, `Verdict`,
`Capabilities`, `RequestEvent`, `LoadEvent`, `TranscodeEvent`) are flat structs
with JSON tags where they have a wire form, deliberately not re-exports of
`internal/media`. See `docs/api.md` for the exact declarations.

## Source and File

```go
type Source interface {
    Open(ctx context.Context, id string) (File, error) // ErrNotFound for unknown IDs
}
type File interface {
    io.ReaderAt
    io.Closer
    Size() int64
    ModTime() time.Time
    Version() string // equal Version => identical bytes; keys the cache
}
```

A media server maps its own storage:

- local files — `vod.DirSource{Root: dir}`;
- other storage — a `Source` that returns the media server's own `File`. vod
  has no reader for web addresses.

`Version` is required, not optional, so cache correctness never depends on mtime
alone. `DirSource` derives it from size, mtime and inode.

## Track selection and Location

A `Target` carries the choice the library page made:

```go
target := vod.Target{
    Protocol: vod.ProtocolHLS,   // "hls" | "dash"
    Packager: vod.PackagerFMP4,  // "mpegts" | "fmp4" | "webm"
    Video: 1, Audio: 2,          // Track.Number, per type, 1-based; 0 = default
    OnlySelected: false,          // true: only those tracks; false: audio 2 is the default
}
if v, err := e.CanServe(info, target); err != nil || !v.OK {
    // unsupported protocol/packager or codec — show the reason, do not retry
}
path, err := e.Location(id, target) // relative, escape-safe, signable
```

`Location` returns a path with **no leading slash and no mount prefix**. The
media server prepends its own origin/mount and signs the result; the manifest it
names carries exactly that selection (the selection travels in the URL, so a
signed link works). `Subtitle > 0` returns an error until MKV/MP4 subtitle
packaging exists (backlog B4).

## Raw subtitle files

An MKV's ASS/SSA track is also served as a whole file beside the manifest, for a
client-side renderer: `sub-t<N>.ass` (`text/x-ssa`), with `N` the 1-based
per-type subtitle number, under any of the three prefixes. No manifest lists it
and `Location` never names it; build the URL from the manifest's directory. The
file is built per request from the parsed block table: nothing extra is cached,
and the `Authorizer` and the usual Range/HEAD behaviour apply. A wrong codec, a
missing track, a non-MKV container or a size-cap overrun is a 404;
`RequestEvent.Kind` is `"subtitle_ass"`. A PGS track is served in segments only
(`seg-<K>-t<N>.sup`).

## Authorizer

```go
Authorizer: func(r *http.Request, id string) error {
    if r.URL.Query().Get("token") == "" {
        return vod.ErrUnauthorized // 401
    }
    if !verify(r.URL.Query().Get("token"), id) {
        return vod.ErrForbidden // 403
    }
    return nil
}
```

It runs on every request the handler serves — manifests, segments, `Range`,
`HEAD`, conditional `304` — after the ID is parsed and **before** the source is
opened, so a denial cannot leak whether an item exists. `ErrNotFound` maps to
404; any other error is a 500. The server sends no `WWW-Authenticate`; the
media server owns the authentication challenge.

## Hooks

```go
Hooks: vod.Hooks{
    OnRequest: func(ev vod.RequestEvent) { /* master/index/segment/... */ },
    OnLoad:    func(ev vod.LoadEvent)    { /* only on a memory-cache miss */ },
}
```

`OnRequest` fires after the response is written: kind, segment number, status,
bytes actually written, `Range`, media time (`StartMS`/`EndMS`) and a typed
error for failures. `OnLoad` reports how the metadata was obtained (`"parse"` or
`"index"`), the bytes read, the duration and, for a cold MKV parse with an index
database, whether the save succeeded.

Events carry no URLs, tokens or storage identifiers. Hooks run synchronously and
outside every engine lock; a panic is recovered, logged through `Logger`, and
never fails the request.

All index saves of an engine run on one thread, and the `OnLoad` of a load that
saved an index runs there too, right after the save. It must return quickly and
must not call the engine: a load or `Close` from there can wait for that same
thread. `Close` returns after the accepted saves and their hooks have finished,
or at its timeout.

## Logging

vod logs through `Options.Logger` and respects its handler's level; there is no
separate vod setting. Lines carry structured attributes, never a URL token, a
storage identifier or the ffmpeg argument list.

| Line | Level |
|---|---|
| one per request: method, id, kind, status, bytes, duration (segment number and Range when set) | `Debug` for 2xx/304, `Info` for 4xx, `Error` for 5xx |
| a body write that failed after a success status | `Warn` |
| transcode run start, normal end, refused (busy) run | `Info` |
| transcode run that failed, with the redacted stderr tail | `Warn` |
| ffmpeg spawn | `Debug` |
| index read, encode or write failure (the file is then parsed cold) | `Warn` |
| subtitle track dropped over the cue or byte cap, or unreadable | `Warn` |

A request the client cancelled before any response gets no line. Hooks remain
the structured-event channel; the log is the operational one.

## Persistent MKV index

```go
db, _ := sql.Open("sqlite", "/var/lib/vod/index.db") // your driver, your handle
e, _ := vod.New(vod.Options{
    Source:       src,
    IndexDB:      db,
    IndexDialect: vod.IndexSQLite, // or vod.IndexPostgres
})
```

The lookup order is memory cache → index database → cold parse. Only a cold MKV
parse writes, off the response path, best effort; a bad or stale blob is a miss,
never an error. `IndexDialect` is required whenever `IndexDB` is set. vod creates
and owns its tables but imports no SQL driver.

### Operating the index

`vod_index` is a cache, never the source of truth. A row is keyed by `(id, version)`,
so to drop a stale or suspect entry delete it, and the next load of that file cold-parses
and rewrites it:

```sql
DELETE FROM vod_index WHERE id = 'example.mkv'; -- every version of one file
DELETE FROM vod_index;                                 -- or the whole cache
```

Two constants in `internal/httpx/indexblob.go` control whether a stored blob is still
served. Bump `IndexParserVersion` when the MKV reader's output changes (a new parsed
field, a different duration rule). Bump `IndexFormatVersion` when the blob layout changes
(a field is added, removed or changes meaning). A blob with a different version is a
miss, so it is never served. A write for a new version of a file replaces that file's
older rows, so after a bump the old rows go on their own as each file is next parsed.

## Transcoding

Transcoding is **off by default**. Set `TranscodeOptions.FFmpegPath` (CLI:
`-ffmpeg`) to turn it on; every other zero value is the documented default.

```go
e, err := vod.New(vod.Options{
    Source: src,
    Transcode: vod.TranscodeOptions{
        FFmpegPath:    "/usr/bin/ffmpeg", // "" disables transcoding
        Storage:       vod.StorageDisk,   // or vod.StorageMemory
        WorkDir:       "/var/cache/vod",  // disk only; "" = os.TempDir()/vod-transcode
        MaxConcurrent: 2,                 // 0 = unlimited
        CacheBytes:    2 << 30,           // 0 = the default below
        MaxAhead:      15,                // 0 = 15 segments
        Threads:       0,                 // 0 = ffmpeg's default
        Preset:        "veryfast",
    },
})
```

A transcode `Target` adds a `TranscodeSpec`, and `Location` appends the `-q`
token after the track tokens:

```go
target := vod.Target{
    Protocol: vod.ProtocolHLS,
    Packager: vod.PackagerMPEGTS,
    Video: 1, Audio: 2,
    Transcode: &vod.TranscodeSpec{
        VideoCodec:    "h264",
        MaxHeight:     720,
        MaxBitrateBPS: 3_000_000, // token r3000; 0 = the height's default
    },
}
path, _ := e.Location("9f3a", target)
// hls/9f3a/master-v1-a2-qh720r3000.m3u8
```

The token is `-q<c><H>r<K>[b<B>]`: `c` is the codec letter (`h` = H.264, `x` =
HEVC, which is a 404 on `hls` and needs `hlsfmp4`), `H`
the maximum height, `K` the bitrate in kbit/s (0 = the default for the output
height) and `B` the burn-in track number. It is canonical — no leading zeros,
no `b0` — so one spec has one URL and one cache key. A burn-in PGS track with no
audio is `master-v1-qh1080r0b1.m3u8`. Only the `hls` and `hlsfmp4` master,
index, init, segment and `.vtt` URLs accept `-q`; on `dash` it is a 404. Set
`Packager: vod.PackagerFMP4` for fMP4 output.

The packager picks the artifact names:

| Artifact | `/hls/` | `/hlsfmp4/` |
|---|---|---|
| media playlist | `index-v1-a2-qh720r3000.m3u8` | same |
| init segment | none (MPEG-TS) | `init-v1-a2-qh720r3000.mp4`, `video/mp4` |
| segment N | `seg-N-v1-a2-qh720r3000.ts`, `video/mp2t` | `seg-N-v1-a2-qh720r3000.m4s`, `video/mp4` |

### Options and resources

| Option | Default | What it bounds |
|---|---|---|
| `MaxConcurrent` | 0 = unlimited | running ffmpeg processes; over it a new request gets 503 + `Retry-After: 5` |
| `Threads` | 0 = ffmpeg default | `-threads` on the encoder |
| `MaxAhead` | 15 | segments a run may get ahead of the last request before it pauses; at most 2 when the source `File::on_demand` (its bytes are downloaded as they are read) |
| `CacheBytes` | disk `min(4 GiB, fs/4)`, memory 512 MiB | finished segments kept (see below) |
| `IdleTimeout` | 60 s | a run no request has used for this long is stopped |
| `SegmentTimeout` | 30 s | how long a request waits for its segment while the conversion makes no progress |

`MaxConcurrent` never takes an encoder away from a viewer who is watching: at
the cap vod reclaims only abandoned runs (a scrub) or runs idle for half of
`IdleTimeout`, and otherwise refuses new work. Viewers of one stream share runs
and segments, so the cap counts ffmpeg processes, not viewers.

### WorkDir ownership

With `StorageDisk`, vod owns `WorkDir` completely:

- if it does not exist, vod creates it and writes the marker `.vod-transcode`;
- if it exists **with** the marker, vod wipes it at startup, leaving only the
  marker (leftovers from a crash);
- if it exists **without** the marker and is not empty, `New` fails: vod never
  deletes a directory it did not create.

`Close` deletes everything in `WorkDir` except the marker. `StorageMemory`
never touches the filesystem, and `WorkDir` is unused.

### What the media server owns

vod owns the encoder. The media server owns policy: which quality to request,
when to fall back from remux, which subtitle to burn in, and whether to cap
viewers or CPU. It never runs an encoder itself.

A run is an **encoder, not a viewer**: two viewers at the same position share
one run and its finished segments, so `TranscodeEvent.Running` counts ffmpeg
processes (the CPU cost). A server that caps viewers counts its own playback
sessions; one that caps CPU uses `MaxConcurrent` or that gauge.

### Where segments live

Finished segments are a **cache**, never durable output. They are evicted past
`CacheBytes`, deleted at `Close`, and (disk mode) wiped at the next start. There
is no way to keep transcoded output.

`Storage` is one server-wide setting, not per stream; one cache serves every
stream:

- `StorageDisk` (default) writes each segment to a file under `WorkDir`. The
  default cap is `min(4 GiB, 1/4 of the filesystem holding WorkDir)`, measured
  with `statfs`; it is 4 GiB when the filesystem cannot be measured (as on
  Windows). An explicit `CacheBytes` is used as given.
- `StorageMemory` keeps segments in vod's own memory, capped at 512 MiB by
  default. `WorkDir` is unused.

In memory mode an upload is not counted until it completes. ffmpeg uploads one
segment at a time per run, and the per-upload limit is 64 MiB, so the worst case
above the cap is `CacheBytes + MaxConcurrent × 64 MiB`.

On a normal disk, RAM storage buys little: the OS file cache already serves
recently written segments from RAM. It is worth it on an SD card (wear), on a
slow or network filesystem, and when the machine has memory to spare.

vod logs one startup line with the effective settings:

```
msg="transcode segments" storage=disk dir=/var/cache/vod ram_backed=false cap_bytes=4294967296
```

`ram_backed` is true for memory storage, and for disk storage on Linux when
`statfs` reports tmpfs or ramfs. It is information, not a warning: a RAM-backed
`WorkDir` can be deliberate.

### Upload token visible in argv

ffmpeg reads the source and uploads segments through a loopback HTTP server in
vod, identified by a 128-bit token in its argv. A local user can read that argv
with `ps` while a run lives, and could then read the source or upload a fake
segment for that run. v1 accepts this: anyone with a shell on the box can
usually read the media anyway. Uploads are still checked — only `seg-<N>.ts` or
`seg-<N>.m4s` names (and `init.mp4` for fMP4) within the stream's segment range,
at most 64 MiB each — and ffmpeg's stderr is scrubbed of the token before it is
logged.

### HTTP statuses

| Situation | Status |
|---|---|
| transcoding disabled, or `-q` on `dash` | 404 (`ErrUnsupportedFormat`) |
| non-canonical or bad `-q` token | 400 |
| selected video, audio or burn subtitle does not exist | 404 |
| burn track is not pgs/vobsub, or the video is HDR | 404 (`ErrUnsupportedCodec`) |
| segment index past the end | 404 |
| over `MaxConcurrent` | 503, `Retry-After: 5` |
| no progress of the conversion for `SegmentTimeout` | 503, `Retry-After: 2` |
| encoder failed | 502 |
| manager closed | 503 |
| client disconnects while waiting | nothing written |

### Known limits

- H.264 + AAC-LC stereo into HLS (MPEG-TS or fMP4) only. DASH, hardware
  encoders, HDR tone mapping and an ABR ladder are not
  supported yet (see `docs/backlog.md`).
- HDR sources are refused with `hdr_tonemap_unsupported` (404), never silently
  washed out.
- A PGS/VobSub cue already on screen when a run starts (for example after a
  seek) is not drawn until the next cue.
- A new run waits for a stopping run to exit: SIGTERM, then SIGKILL after 2 s.
- Windows process handling is only vet-checked. There is no pause there, so a
  run that gets too far ahead is stopped and restarted at the first missing
  segment.
- Anamorphic sources (SAR ≠ 1) are not handled by the output geometry
  (`scale=w=-2` assumes square pixels); they are not in the test corpus.
- ffmpeg is needed only when transcoding is enabled. When it is, `New` fails
  unless the binary has the `libx264` and `aac` encoders, the `scale`, `overlay`
  and `format` filters, and a decoder for every codec the matrix advertises
  (h264, hevc, av1, vp8, vp9).

## Transcode init cache

An fMP4 stream needs its init segment before any media segment, and every segment
of the stream depends on that one init. Its lookup order is memory → index
database → generate (from a run of the stream, or a run started for it), and it
is kept apart from the segment cache:

- The first init of a stream is **pinned**: the segment cache's byte budget never
  evicts it, so a player that already holds segments cannot be handed a
  different init.
- A later run whose init differs byte for byte ends the run with `Reason
  "error"`; the next segment request is a 502 and the `end` event carries `Err`.
- The key is the stream (item id, version, transcode spec, track positions and
  grid) + the ffmpeg version + a hash of the arguments that do not depend on the
  start segment. An ffmpeg upgrade or a preset change misses the old rows
  instead of mixing timelines.
- The database tier is `Options.IndexDB`/`IndexDialect`, the same handle as the
  MKV index and the same driver-free ownership (vod creates the table). Rows are
  bounded by a 30-day TTL and a 10,000-row cap.
- `IndexDB == nil` is memory only and never an error: the library does not
  require a database.

ffmpeg writes the init only when its first segment is ready, so a run started for
an init also makes the segment that the player asks for next. It starts at the
last segment that this viewer asked for, else at `Request::start_ms` (where the
viewer will begin to play), else at the beginning. When nobody asks for one of its
segments within 5 s after the init, it ends with `Reason "init"` (at the next pass
of the reaper, up to 5 s later).

A named viewer that asks for a segment elsewhere while it waits for the init moves
to the run of that segment, and its first run ends (AVPlayer asks for both at once).

## Close

```go
if err := e.Close(); err != nil {
    log.Printf("close: %v", err) // errors.Is(err, vod.ErrCloseTimeout)
}
```

`Close` refuses new loads immediately, then waits for outstanding request leases
and background index writes up to `CloseTimeout`. When that expires it
force-closes the remaining `File`s and returns an error wrapping
`vod.ErrCloseTimeout`; a normal close returns as soon as the leases drain.

## What the media server still owns

| Concern | Owner | Why |
|---|---|---|
| scanning, catalog, search, posters | media server | the handler has no directory listing |
| users, auth, signed URLs | media server / proxy | pass an `Authorizer`; query strings pass through untouched |
| TLS termination | media server or proxy | manifests are relative and carry no scheme, so a TLS proxy is fine |
| thumbnails | media server | not implemented (backlog) |
| per-file protocol choice | media server | ask `CanServe`; HLS refuses VP9/Opus, DASH WebM carries them |
| naming files `seg-…`, `init-…` | avoid | those are artifact names inside a directory |

## Hard constraints, measured

1. **One path segment per ID.** The grammar is
   `/<hls|hlsfmp4|dash>/<id>/<artifact>`, and the ID is one percent-decoded path
   segment. `Movies/nested.mp4` needs `url.PathEscape`, and `DirSource` is
   stricter still (a plain file name). Keep a human tree elsewhere and hardlink
   into the published root.
2. **Everything under `Root` is public.** The handler streams any file a client
   names. It is not an ACL; do not root it at your library. Use your own
   `Source`/`Authorizer` for anything private.
3. **Content is sniffed, not extension-checked.** `.mov` containing MP4 bytes
   serves fine; filter your catalog by probing, not by suffix.
4. **Mount anywhere.** Manifests contain bare artifact names, so
   `http.StripPrefix("/video", e.Handler())` works at any depth. `Location`
   returns the path under that mount.
5. **Memory:** the cache holds frame tables (plus the moov for MP4), never media
   bytes. `CacheSize` bounds entries (default 64); `CacheBytes` adds an optional estimated-byte cap (default 0 = none).
   MP4 manifests read metadata only and segments read one span; a cold Matroska
   parse still reads the whole file (backlog C1), then serves samples on demand.
   With `IndexDB`, a second process reads the index from the database instead.
6. **One engine per source.** Multiple roots mean multiple engines (pick one by
   `r.Host` before delegating) or multiple processes.
7. **Revalidation is always on.** A replaced file is visible within
   `RevalidateAfter` (default 2 s), or immediately after `Invalidate(id)`.
   Sample bytes always come from the same `File` the metadata was parsed from,
   so a response is never a mix of old tables and new bytes.

## Verified from a separate module

`testdata/consumer` is exactly that test: its own `go.mod`, a `replace` to this
checkout, and imports of only the public package. It implements a custom
`Source`, probes a two-audio MP4 and an MKV, calls `CanServe`/`Location` for
every supported target, mounts the handler under `StripPrefix`, verifies an
HMAC-signed query token (401 without, 403 wrong, 200 with, `Range` included),
walks every relative URL of a master playlist, collects hooks, exercises the SQLite index through `IndexDB`, and replaces a
file followed by `Invalidate`. Run it with:

```bash
cd testdata/consumer && go test -race ./...
```

## Licensing, before you ship

This repository has no `LICENSE` file, and the reference it reproduces
(`reference/nginx-vod-module`) is **AGPLv3**. If the port is treated as a
derivative work — it was written by reading that source and reproducing its
output — the AGPL's network-use clause may apply to a hosted service. Decide
this deliberately, with advice, before embedding it in a product. Nothing in
the code prevents it; it is a licensing question, not a technical one.
