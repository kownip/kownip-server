# From a file to a playing stream: how vod works

This is a guided tour, written for someone who knows words like *HLS*, *MP4*,
*codec* and *segment*, but has never built a video server. It follows one file
from disk to the player's screen.

If you already know the internals and just want the terse call order, jump to
[Appendix A](#appendix-a-the-exact-pipeline).

The running example is a file called `concert.mp4`: 10.5 seconds long, one H.264
video track, one AAC audio track.

---

## 0. The one idea: repackage, never re-encode

The server does not convert video by default. In remux mode it never decodes a
frame, never re-compresses anything. Every byte of video and audio it sends
**already existed in `concert.mp4`** — the server only wraps those bytes in a
different container and hands them out in small pieces.

Think of converting a `.zip` into a `.tar`: the files inside are untouched, only
the packaging changes. That is what "remux" means, and it is why the server can
answer instantly instead of spending minutes encoding.

```
   input: one file                       output: many small pieces
   ┌──────────────────┐                  ┌───────────────────────────┐
   │ concert.mp4      │   repackaging    │ master.m3u8   (the menu)  │
   │  video + audio   │ ───────────────► │ index.m3u8    (the list)  │
   │  + frame index   │   (no re-encode) │ init.mp4      (setup)     │
   └──────────────────┘                  │ seg-1.m4s …   (the media) │
                                         └───────────────────────────┘
```

---

## 1. Vocabulary, one line each

| Word | What it means here | Why it shows up |
|---|---|---|
| **Container** | The file format that holds tracks plus an index of where each frame's bytes are (MP4, MKV, WebM). | This server reads MP4 and MKV. |
| **Codec** | How a frame's bytes are compressed (H.264/AVC, HEVC, AV1, AAC…). | The player must support it; the server cannot change it. |
| **Track** | One stream inside the file: one video, one audio, one subtitle. | Playlists pick tracks by number (`v1`, `a1`). |
| **Frame** (sample) | One compressed picture or block of audio, stored as bytes at some offset. | Segments are just ranges of frames. |
| **Keyframe** | A frame that can be decoded without earlier frames. | Players seek to keyframes. |
| **Segment** | A few seconds of media — the unit the player downloads. | `seg-1-v1-a1.m4s` |
| **Playlist** (`.m3u8`) | A text file listing segments and their durations. | HLS's native format. |
| **Manifest** (`.mpd`) | DASH's equivalent of a playlist, in XML. | Same job, different syntax. |
| **Init segment** | The decoder settings, downloaded once before any segment. | `init-v1-a1.mp4` |
| **Fragment** | The fMP4 chunk for one moment in time: a header plus media bytes. | What `seg-N` and `fragment-N` return. |
| **Remux** | Change the packaging, keep the compressed bytes. | What this server does. |
| **Transcode** | Decode and re-encode, changing the bytes. | An optional mode (`-ffmpeg`); see Appendix B. |
| **Timescale** | The unit a file counts time in. HLS/DASH use 90,000 ticks per second, so 4 s = 360,000. | Timing math inside segments. |

### 1.1 The names of the moving parts

Four types get called "server" or sound server-ish. When this document says
"the server" without qualification it means the whole process; these are the
pieces inside it:

| Name | Where | One line |
|---|---|---|
| the **Server** | `internal/httpx/server` | The HTTP front end — the only piece that touches the player's connection. Parses routes, authorizes, writes responses; for a `-q` segment it calls the Manager. |
| the **Engine** | `internal/httpx` | The knowledge layer: opens the source, parses it, caches the frame map, picks tracks, builds remux bodies. |
| the **Manager** | `internal/transcode/session` | The transcode factory: owns every ffmpeg run, the segment cache, and their lifecycle. One per process, created at startup, never sees a client. |
| the loopback **Server** | `internal/transcode/loopback` | A private 127.0.0.1 listener whose only client is ffmpeg — it serves the source and receives finished segments. Despite the type name, think "listener". |

---

## 2. The big picture

Three parties: the file on disk, this server, and the player.

```
   [1] a file on disk              [2] vod                           [3] the player
   ──────────────────              ──────────────                    ──────────────
   /srv/media/concert.mp4          reads the file once,              1. "what's available?"
     ├─ video track (H.264)        remembers where every             2. "what's the segment list?"
     ├─ audio track (AAC)          frame's bytes live                3. "give me the decoder setup"
     └─ an index of frames                                           4. "give me seconds 0–4"
                                         │                             5. "give me seconds 4–8"
                                         │                                …
                                         └── answers by copying bytes
                                             out of the original file
```

The important mindset shift: **playback is a conversation, not a download.** The
player does not ask for "the video". It asks a series of small, specific
questions, and the server answers each one from the same source file.

```
 player                                          server
   │  GET master.m3u8                             │
   │─────────────────────────────────────────────►│  "here are the variants"
   │◄─────────────────────────────────────────────│
   │  GET index-v1-a1.m3u8                        │
   │─────────────────────────────────────────────►│  "here are the segments"
   │◄─────────────────────────────────────────────│
   │  GET init-v1-a1.mp4                          │
   │─────────────────────────────────────────────►│  "here are the codec settings"
   │◄─────────────────────────────────────────────│
   │  GET seg-1-v1-a1.m4s                         │
   │─────────────────────────────────────────────►│  "here are frames 0–4 s"
   │◄─────────────────────────────────────────────│
   │  GET seg-2-v1-a1.m4s                         │
   │─────────────────────────────────────────────►│  "here are frames 4–8 s"
   │◄─────────────────────────────────────────────│
```

When the player reaches the end of the list, it stops. That is the whole protocol.

---

## 3. A file becomes a URL

The server has no database and no "add video" call. A file is available simply
because the `Source` can open its ID: with the CLI that means it sits in the
folder you passed with `-root`, and with an embedded engine it means your
`Source` returned a `File`.

Every servable URL has this shape under whatever prefix you mount the handler:

```
/<hls | hlsfmp4 | dash>/<id>/<what-you-want>
  │                       │     │
  │                       │     └─ master.m3u8, index-v1-a1.m3u8,
  │                       │        init-v1-a1.mp4, seg-1-v1-a1.m4s …
  │                       └─ the item ID: one path segment, opaque to vod
  └─ which packaging family (hls = AUTO, hlsfmp4 = forced fMP4,
     dash = MPD + fragments)
```

**Good:** `/hls/concert.mp4/master.m3u8`
**Bad:** `/hls/movies/concert.mp4/master.m3u8` → 404

`Handler()` serves these paths **without** a prefix. The examples here assume
the media server mounts it at `/video/` with `http.StripPrefix`; the manifests
themselves never mention that prefix (see §5). A UUID, a database key or a flat
file name all work as an ID — the ID is compared exactly and never interpreted
as a path. `DirSource` is the one strict implementation: it accepts a plain file
name directly under the root.

The part after the ID is decoded by **prefix + extension**:

| You ask for | You get |
|---|---|
| `master.m3u8` | the menu of variants |
| `index-v1-a1.m3u8` | the segment list for video track 1 + audio track 1 |
| `init-v1-a1.mp4` | decoder settings for those tracks |
| `seg-1-v1-a1.m4s` | segment number 1 for those tracks |
| `seg-1-v1-a1.ts` | the same segment in MPEG-TS (`internal/mpegts`, selected by the container rule) |
| `manifest.mpd` | the DASH equivalent of master + index |
| `fragment-1-v1-x3.m4s` | a DASH fragment |

The `-v1` and `-a1` mean "video track 1" and "audio track 1". A file with two
audio tracks would let you ask for `index-v1-a2.m3u8`, or mark audio 2 as the
default with `master-da2.m3u8`. `Location(id, target)` builds exactly these
names.

---

## 4. The first request builds a map of the file

The first time *any* URL for `concert.mp4` is requested, the server does the only
expensive thing it ever does: it reads the file's metadata and builds a **map**.

A container file is not a raw stream of pictures. It is more like a book: the
pictures are stored somewhere in the middle, and the beginning holds a table of
contents saying "frame 1 is 4,096 bytes at position 2,048; frame 2 is 812 bytes
at position 6,144…".

So the server:

1. opens the `Source` and reads a 64 KiB identification head;
2. asks "is this MP4? MKV?" (it sniffs the bytes);
3. reads the container's metadata with `ReadAt` ranges — codec, resolution,
   timescale, language;
4. walks the container's index and writes down, for every frame: **offset**,
   **size**, **duration**, and whether it is a **keyframe**.

What it keeps is essentially this:

```
Asset
 ├─ Format / DocType = mp4 | matroska | webm
 ├─ FileSize, DurationMillis, ModTime
 └─ Tracks
     ├─ video: codec=avc1.42c01e, 640x360, 30 fps, timescale=90000
     │         frames: [ {offset, size, duration, key}, ... ]
     └─ audio: codec=mp4a.40.2, 2 channels, 44100 Hz
               frames: [ {offset, size, duration, key}, ... ]
```

**No media bytes are retained.** MP4 frames resolve to real file offsets from
the moov tables; MKV frame offsets are rebased to absolute file positions at
parse time. A segment request copies one span out of the held `File` — so a 4 GB
source costs its frame tables in RAM, not 4 GB.

**Why a map and not just the file?** Because a player asks for *time ranges*
("seconds 4 to 8"), and the map is what turns a time range into "these exact
byte ranges of the original file". Without the map, the server would have to
scan the file on every request.

The lookup order for one item is:

```
memory cache (ID + Version)  ──hit──►  serve from the parsed asset
        │ miss
        ▼
index database (optional, MKV) ──hit──►  decode the saved asset
        │ miss / bad blob
        ▼
open File ──► parse metadata ──► build frame map ──► publish cache entry
                                                └──► save index (off the path)
```

The cache is addressed by **ID + File.Version**, up to `CacheSize` entries
(default 64), and an entry is re-checked against `File.Version` once it is older
than `RevalidateAfter` (default 2 s). A request takes a **lease** on the entry;
the entry's `File` stays open until the last lease is released, even if the
entry is evicted or the file is replaced. That is why a response can never mix
old tables with new bytes (`Invalidate(id)` forces the next request to reparse).
`Close` refuses new loads and waits for those leases, bounded by
`CloseTimeout`.

---

## 5. The four things a player asks for

Each of these requests first filters the file's tracks down to the ones the
packaging supports (H.264, HEVC, AV1, AAC, AC-3 and a few others for HLS). If
nothing survives the filter, the request fails with "no matching streams"
instead of returning a broken playlist.

### 5.1 `master.m3u8` — the menu

**What it is:** a tiny text file listing the available "variants" (renditions)
and where each one's segment list lives.

**Why it exists:** a player is usually pointed at a master playlist. With one
variant it is a menu of one, but the player still starts here so it knows where
the segment list lives.

**What this server produces** for a normal single-video file (a line from the
project's test fixtures):

```
#EXTM3U
#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH=2129327,RESOLUTION=640x360,FRAME-RATE=30.000,CODECS="avc1.42c01e,mp4a.40.2"
index-v1-a1.m3u8
```

Read it as: "one variant, about 2.1 Mbit/s, 640×360, 30 fps, H.264 + AAC; its
segment list is at the file next to this one."

**How it is built:** the server takes the cached track metadata and writes the
text. No media bytes are involved. Every URL is a bare artifact name relative to
the manifest's own directory, so the player resolves it against whatever mount
and origin it fetched the master from.

### 5.2 `index-v1-a1.m3u8` — the chapter list

**What it is:** the ordered list of segments, each with a duration.

**Why it exists:** the player needs to know how many segments there are and how
long each one lasts, so it can download ahead and schedule playback.

A real fMP4 index looks like this:

```
#EXTM3U
#EXT-X-TARGETDURATION:4
#EXT-X-ALLOW-CACHE:YES
#EXT-X-PLAYLIST-TYPE:VOD
#EXT-X-VERSION:6
#EXT-X-MEDIA-SEQUENCE:1
#EXT-X-MAP:URI="init-v1-a1.mp4"
#EXTINF:4.000,
seg-1-v1-a1.m4s
#EXTINF:4.000,
seg-2-v1-a1.m4s
#EXTINF:2.500,
seg-3-v1-a1.m4s
#EXT-X-ENDLIST
```

Two lines matter most:

- `#EXT-X-MAP` says "before the first segment, fetch this init file" — that is
  how the player learns where `init-v1-a1.mp4` is.
- Each `#EXTINF` is the segment's duration in seconds.

Every URI is relative: all artifacts of one item live in the same directory as
the manifest that references them, so the ID never appears in a URL and the
manifest works under any mount.

**How it is built:** the server computes the segment count and durations from the
file's total duration and the segment length (4 s by default), then writes the
list. It does not inspect every frame to do this — the durations are arithmetic,
not measurements.

### 5.3 `init-v1-a1.mp4` — the decoder settings

**What it is:** a tiny MP4 containing **no media at all**, only the setup
information: "this is H.264 profile X at 640×360; this is AAC-LC at 44.1 kHz,
2 channels".

**Why it exists:** in fMP4 packaging, each media segment carries only frames and
timing — not the codec configuration. Without the init file the player has bytes
but no idea how to decode them.

```
init-v1-a1.mp4  =  ftyp  +  moov
                    │        └─ codec config, resolution, audio layout
                    └─ "I am an MP4 file"
```

**How it is built:** when the source is MP4, the server reuses the source's own
codec description (`stsd`) verbatim; when the source is MKV, it assembles an
equivalent description from the MKV codec-private data. Either way, no
re-encoding.

### 5.4 `seg-N-v1-a1.m4s` — four seconds of media

**What it is:** a fragment containing the frames whose timestamps fall inside
that segment's time window.

**Why it exists:** this is the only part that actually carries video and audio.
Players fetch these in order, buffer a few, and play.

**What is inside:**

```
┌───────────────────── seg-2-v1-a1.m4s (seconds 4 → 8) ─────────────────────┐
│  moof   a table: "the 120 frames in here have these durations and sizes"  │
│  mdat   the actual compressed frames, copied byte-for-byte from           │
│         concert.mp4 — nothing is re-compressed                            │
└───────────────────────────────────────────────────────────────────────────┘
```

**How it is built:** look up the segment's time window, find the frames whose
start time lands in that window, copy their bytes out of the source `File` with
one `ReadAt` span, and write a fresh `moof` header describing them. That is the
entire "serving" step.

One structural detail (it shows up in bug reports): when the request selects
**one track**, the server writes the DASH-style layout
(`styp + sidx + moof + mdat`); when it selects **several tracks**, it writes the
HLS muxer layout (`moof + mdat` with interleaved track runs). The player does not
care which, but the two are not byte-identical.

---

## 6. How a segment is cut out

Segment boundaries are a grid on the timeline, not fixed byte positions.

```
concert.mp4 is 10.5 s, segment length is 4 s

0 s          4 s          8 s    10.5 s
├────────────┼────────────┼───────┤
│  segment 1 │  segment 2 │ seg 3 │
│   [0, 4)   │   [4, 8)   │[8,10.5)  ← the last one is short
└────────────┴────────────┴───────┘

URL names them 1, 2, 3 (1-based) while the internal code starts at 0.
```

Inside the server, times are converted to **ticks**: HLS and DASH count 90,000
ticks per second, so segment 2 covers ticks 360,000 → 720,000.

Two consequences worth knowing:

- **The last segment is often short.** The count policy is "count the last short
  segment", so a 10.5 s file has segments of 4, 4 and 2.5 seconds.
- **Cuts are not moved to keyframes by default.** The server splits by the clock,
  exactly like the reference implementation. A segment may therefore begin on a
  non-key frame; players normally keep decoding across segment boundaries, so
  this is fine, but a seek lands on the nearest keyframe instead of the exact
  requested time.

A subtle rule: the segment range is computed from **the tracks in the request**,
not from the file's longest track. If you ask for audio only and the audio ends
before the video does, a segment past the audio's end is a 404 — even though the
video track still has content.

---

## 7. Putting it together: the first ten seconds of playback

```
1. GET /video/hls/concert.mp4/master.m3u8
   → 200, one variant
   → the server reads and maps the file here (first request only)

2. GET /video/hls/concert.mp4/index-v1-a1.m3u8
   → 200, three segments (4 s, 4 s, 2.5 s) + a pointer to the init file

3. GET /video/hls/concert.mp4/init-v1-a1.mp4
   → 200, codec settings, no media

4. GET .../seg-1-v1-a1.m4s   → 200, frames for 0–4 s
5. GET .../seg-2-v1-a1.m4s   → 200, frames for 4–8 s
6. GET .../seg-3-v1-a1.m4s   → 200, frames for 8–10.5 s

7. the list ends (#EXT-X-ENDLIST) → playback finishes
```

(`/video/` is the mount prefix in this example; the handler itself serves
`/hls/...`, and the manifests' relative URLs resolve inside the same prefix.)

Requests 4–6 may overlap: players usually fetch the next segment while playing
the current one. The server treats each request independently; it keeps no
per-client state.

DASH is the same conversation with different names: `manifest.mpd` instead of
master + index, `init-v1-x3.mp4`, `fragment-1-v1-x3.m4s`. The `-x3` is a
packaging version token, so a player can be told to re-fetch setup when the
packaging changes.

---

## 8. The HTTP layer

None of this is video-specific, but players depend on it.

| Situation | Response |
|---|---|
| normal request | `200` + `Content-Type`, `Content-Length`, `ETag`, `Accept-Ranges: bytes`, `Access-Control-Allow-Origin: *` |
| `HEAD` | same headers, no body |
| client already has this exact body (`If-None-Match`) | `304 Not Modified`, no body |
| client asks for a byte range (`Range: bytes=…`) | `206 Partial Content` + `Content-Range` |
| range cannot be satisfied | `416` + `Content-Range: bytes */<length>` |
| `If-Range` does not match | ignore the range, send `200` |

Two details explain the rest:

- **Bodies are built in memory before anything is sent**, so `Content-Length` is
  always exact. There is no chunked streaming.
- **The `ETag` is derived from the body's length** (`"-1-<hex length>"`), not from
  the file's modification time. It is enough for caching, but it means a file
  replaced in place with a *same-length* different file can keep a stale cache.

---

## 9. What this server does not do

Everything below is a deliberate limit, not a bug. Each one tells you what to do
instead.

| Limit | In plain terms | What to do instead |
|---|---|---|
| **No transcoding by default** | It cannot change H.264 into HEVC, or VP9 into H.264, unless transcoding is enabled. | Start with `-ffmpeg` and request a `-q` URL (Appendix B), or convert the file first with ffmpeg. |
| **No iframe playlist** | `iframes-*.m3u8` returns `404`; it needs the segmenter simulation pass (backlog A2). | Ignore it; normal playback does not need it. |
| **No ABR ladder** | The master lists one variant per video track in one file; it cannot combine several files. | Produce renditions yourself and write a master playlist pointing at each file's index. |
| **Frame tables in memory** | A 4 GB source costs its frame tables (MBs) plus the held `File`, not the media bytes. `CacheSize` bounds entries (default 64) with an optional estimated-byte cap, `CacheBytes` (default none). A cold Matroska parse still reads the whole file. | Budget RAM for the working set; enable `IndexDB` so restarts warm from the database. |
| **One path segment per ID** | `Movies/2024/foo.mp4` in a URL is a 404 (escape it as one segment for a custom Source; `DirSource` wants a flat name). | Map nested paths in your `Source`, or hardlink into the content root. |
| **VOD, one file, one clip** | No live streaming, no playlists of multiple clips, no discontinuities. | One file = one presentation. |
| **Cache keyed by ID + Version** | Replacing a file is visible within `RevalidateAfter` (default 2 s) or after `Invalidate(id)`; inside the window the old file is served. | Call `Invalidate` when your own catalog knows the content changed. |
| **Subtitles: WebVTT only** | `.vtt` works; `.ttml` returns `404`. | Convert TTML to WebVTT. |

The biggest one is the first: **this is a remuxer**. If a source is not already
in a codec the HLS codec mask accepts, it cannot be served no matter what URL you
invent. The server can *tell* you a file is incompatible (it demuxes it), but it
cannot fix it.

---

## 10. Where to look in the code

Read in this order; it matches the flow above.

| File | Job |
|---|---|
| `src/bin/vod-test-server.rs` | The HTTP server of the tests: it turns a request into the engine call that moss makes. |
| `vod.go` | The public `Engine`/`Options`, `Handler`, `Probe`, `Close`, and the `Source` aliases. |
| `internal/httpx/server/server.go` | HTTP entry point: method check, route dispatch, Authorizer, hooks, response headers. |
| `internal/httpx/router.go` | URL grammar: `/<proto>/<id>/<artifact>`, `-v`/`-a`/`-da`/`-x` tokens. |
| `internal/httpx/engine.go` | The map: open the Source, parse, build frame tables, cache/lease, pick tracks, compute segment ranges. |
| `internal/httpx/indexwire.go`, `indexblob.go` | The persistent MKV index (lookup, save, encode/decode). |
| `internal/indexstore` | The SQL table behind `Options.IndexDB` (no driver import). |
| `internal/httpx/bodies.go` | Init and fragment bytes: slice frames out of the `File`, write `moof`/`mdat`. |
| `internal/media` | The shared data model: `Track`, `Frame`, codec flags, timescales, errors. |
| `internal/mp4`, `internal/mkv` | Demuxers (read the source's index) and muxers (write fresh boxes). |
| `internal/hls` | Playlist text: master and index builders, relative URL naming, config defaults. |
| `internal/dash` | MPD builder and DASH URL naming. |
| `internal/segment` | The time grid: segment durations, tick conversion, last-short rule. |
| `internal/webm` | DASH WebM output. |
| `internal/transcode/spec` | The `-q` token language: parse, validate, output size and bitrate defaults. |
| `internal/httpx/server/transcode.go` | The transcode handlers: `-q` master and index playlists, and the segment handler that calls the Manager and streams the answer. |
| `internal/transcode/session` | The Manager: the plan loop (cache hit → join a run → start a run) and the run lifecycle (merge, pause, reap). |
| `internal/transcode/ffargs` | The exact ffmpeg argv for one run; golden tests pin it element by element. |
| `internal/transcode/loopback` | The 127.0.0.1 listener ffmpeg reads the source from and PUTs finished segments to. |
| `internal/transcode/store` | The finished-segment cache: disk files under the work dir, or memory. |
| `internal/transcode/proc` | Starting ffmpeg, and stopping or pausing (SIGSTOP) it. |

---

## 11. Try it yourself

The repository ships a small test corpus. Start the server on it:

```bash
make test-server
target/release/vod-test-server -root tests/corpus/files -listen 127.0.0.1:8000
```

Then, from another terminal, make the same requests a player would:

```bash
curl -s http://127.0.0.1:8000/hls/avc_aac.mp4/master.m3u8
curl -s http://127.0.0.1:8000/hls/avc_aac.mp4/index-v1-a1.m3u8
curl -o init.mp4     http://127.0.0.1:8000/hls/avc_aac.mp4/init-v1-a1.mp4
curl -o segment1.m4s http://127.0.0.1:8000/hls/avc_aac.mp4/seg-1-v1-a1.m4s
```

The test server also accepts the form that the goldens use,
`/local/hls/content/avc_aac.mp4/master.m3u8`; the library handler does not.

`bash tests/player/run.sh` goes one step further: it feeds the generated
manifests to ffmpeg and checks that the bytes actually decode.

---

## 12. Where a library scanner plugs in

```
scanner finds /media/movies/foo.mp4
        │
        ├─ make it addressable: flat name under -root, or your own Source
        │     /srv/media/foo.mp4   (symlink, hardlink, or copy)
        │
        ├─ probe it, choose a Target, ask Location for the relative path
        │     info  := engine.Probe(ctx, "foo.mp4")
        │     path  := engine.Location("foo.mp4", target)   // hls/foo.mp4/master.m3u8
        │     url   := yourMount + "/" + path               // sign if you like
        │
        └─ done — the server maps the file on the first request
```

There is no registration API by design. A successful `Source.Open` *is* the
registration, and the URL grammar is the entire interface.

---

## Appendix A — the exact pipeline

For when you want names and call order. Same story as above, no analogies.

### A.1 Startup

```
cmd/vod flags
  → vod.New(vod.Options{Source|Root, SegmentDurationMS, CacheSize,
                        RevalidateAfter, IndexDB+IndexDialect, Authorizer,
                        Hooks, Logger, CloseTimeout})
      exactly one of Root/Source; Logger is a *slog.Logger (nil => slog.Default)
  → httpx.NewEngine(src, segmentDuration)
      segment.DefaultConf(): 10 s, no keyframe alignment, last-short,
                             estimate durations  (DurationMax for manifests)
      SegmentDuration = flag (default 4000 ms)
      segment.InitConfig → MaxSegmentDuration
      SetRevalidateAfter, SetCacheSize (0 => 64 entries)
      SetIndexStore(indexstore.New(db, dialect)) when IndexDB is set
  → server.NewWithConfig(engine, logger, cfg).Mux()
      cfg carries the Authorizer and the OnRequest hook converter
  → http.Server{ReadHeaderTimeout: 10s, IdleTimeout: 60s}
```

### A.2 Per-request order

```
method must be GET/HEAD                    → 405
ParseRoute → /<proto>/<id>/<artifact>      → 404 (no item id to report)
Authorizer(r, id)                          → 401 / 403 / 404 / 500, before any open
engine.LoadAsset(ctx, id)                  → one lease, released with ctx
    memory hit (ID + Version, not stale) → Asset
    stale  → one Source.Open + Version compare → refresh or reparse
    miss   → index store lookup → cold parse → publish entry (+ save index)
engine.ServeTracks(route, asset)           → 404 (segment) / 400 (manifest)
dispatch on Route.Kind → body + content type
writeResponse (ETag, CORS, Range, 304)
OnRequest hook (after the response is written)
```

### A.3 Parse (`Engine.parseFile`)

```
head = first 64 KiB (ReadAt)
try demuxers in order: mp4, mkv
  ErrNotThisFormat → next
  no match         → WebVTT sniff → subtitle asset, else 404
ReadMetadata loop (≤ 8 iterations; offsets are file positions)
ParseMetadata(fullParseType)     fullParseType =
    FramesAll | DurationLimits | InitialPTSDelay | ExtraData | SaveRawAtoms
ReadFrames
  MP4: stts/ctts/stsc/stsz/stco/stss → real file offsets (no media read)
  MKV: Cues-selected clusters → ErrAgain + ReadRequest, then one window ReadAt
Asset{Format, DocType, Tracks, ID, FileSize, ModTime, DurationMillis}
  · DurationMillis = max non-subtitle track, subtitle-only falls back
  · fillBitrate() where the container gave none
metaCache.insert(entry{key: ID, file, version, checkedAt})
```

### A.4 Frame model

```go
type Frame struct {
    Offset   uint64 // absolute file position (both MP4 and MKV)
    Size     uint32
    KeyFrame uint32
    Duration uint32 // in the track's timescale
    PTSDelay uint32 // pts − dts
}
```

Everything downstream — segment ranges, `EXTINF`, `tfdt`, `trun`, `Content-Length`
— is derived from these tables. That is why an encoder cannot be inserted
mid-pipeline: re-encoding changes the table itself.

### A.5 ServeTracks

```
keep tracks in the descriptor's codec mask
keep tracks selected by -v/-a; -da<N> must name a served audio track
validate: empty → 404 segment / 400 manifest; SINGLE_TRACK constraints
copy frames + Video/Audio info (cache stays immutable)
attach RFC 6381 codec name (avc1.64001f, mp4a.40.2, …)
resolve 3-letter language to RFC 5646
rescale to descriptor timescale by walking DTS:
    90000 for HLS/DASH, 1000 for WebVTT/TTML
```

### A.6 Bodies

```
InitBody    → mp4.BuildInitSegment(tracks, version, duration, mode)
              MP4 source: reuse stsd verbatim (SaveRawAtoms)
              MKV source: synthesise from codec private data
FragmentBody:
    SegmentRange(total, index) → [startMs, endMs)
    sliceFrames: first frame with start >= startMs, stop at start >= endMs
                 (empty selection is legal: empty traf with tfdt 0)
    one ReadAt span over the held File covers the selected samples
    one track     → styp + sidx + moof + mdat
    several tracks→ moof + mdat, interleaved truns
```

### A.7 Status matrix

| Output | Status |
|---|---|
| HLS fMP4 (master, index, init, `seg-*.m4s`) | implemented |
| DASH fMP4 (MPD, init, `fragment-*.m4s`) | implemented |
| DASH WebM (init, `fragment-*.webm`) | implemented |
| WebVTT (`seg-*.vtt`, `sub-*.vtt`) | implemented |
| HLS MPEG-TS (`seg-*.ts`, PAT/PMT/PCR/ADTS, byte-identical to the reference) | implemented (M4) |
| HLS iframe playlist | 404 |
| HLS encryption key | 400 |
| TTML (`fragment-*.ttml`) | 404 |

### A.8 Boxes you will see named

| Box | Meaning |
|---|---|
| `ftyp` | "this file is an MP4; these brands apply" |
| `moov` | movie metadata: tracks, codec descriptions (`stsd`), timescales |
| `moof` | fragment metadata: which frames follow, their sizes and timing |
| `mdat` | the actual compressed bytes |
| `stsd` | sample description: the codec configuration |
| `trun` | per-frame table inside a `moof` |
| `tfdt` | decode time of the fragment's first frame |
| `sidx` | segment index (byte ranges of the fragment's parts) |

## Appendix B — a transcoded segment request

The tour above is the remux path. A request carrying a `-q` token goes through
the same front end and then to the encoder:

```
GET /hls/concert.mp4/seg-1-v1-a1-qh720r3000.ts

ParseRoute → router.tokenize
    -v1 -a1, then -q<c><H>r<K>[b<B>]
    bad or non-canonical token         → 400
    -q on dash, an iframe playlist or a mismatched artifact (.ts under hlsfmp4,
    .m4s/init under hls) → 404 (ErrUnsupportedFormat)
Authorizer(r, id)                      → 401/403/404/500, before any open
transcoding disabled (Config.Transcode == nil) → 404 (ErrUnsupportedFormat)
engine.LoadAsset(ctx, id)              → one lease, parsed asset (A.2)
KindHLSTS + Route.Transcode != nil     → handleTranscodeSegment
    transcodePlan: selected tracks, the ContainerIndex of video/audio/burn,
                   HDR and burn-format checks (404), StreamKey
    Manager.Segment(ctx, key, opener, N-1)
        cache hit             → store.Open, one reference
        a run reaches k       → wait for it
        otherwise             → open the source (lease), loopback.Register,
                                ffargs.Build, proc.Start, emit "start"
            ffmpeg GETs /in/<token> with Range from the loopback server
            ffmpeg PUTs /out/<token>/seg-<K>.ts when a segment finishes
                → store.Put(stream, K); a duplicate keeps the first copy
            past MaxAhead: SIGSTOP, SIGCONT on use (Windows: stop, restart)
        errors: 404 past end · 502 encoder · 503 busy/timeout/closed
    http.ServeContent on the store.Segment (an io.ReadSeeker, so Range works)
    defer seg.Close() releases the reference
OnRequest hook: Kind "segment", StartMS/EndMS from the fixed grid
```

Two things differ from remux. The bytes do not exist until ffmpeg produces
them, so the handler waits, until the conversion has made no progress for
`SegmentTimeout` (30 s). While it waits, `Request::on_wait` gets bytes that
players skip, every 2 s, and the transport begins the answer. These bytes belong
to the segment for the rest of the session (`httpx/filler.rs`), because players
count them: every answer begins with the same ones, and after a broken line a
range counts them too. A range over other bytes than the player has gets a 416,
and a player that has only filler gets a 200 from the beginning. And the response
carries no `ETag` and no `Last-Modified`, because x264 output is not guaranteed
byte-identical across runs; segments live in a cache, so an evicted one is
produced again on the next request.

