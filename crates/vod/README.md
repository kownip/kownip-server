# vod

A video-on-demand engine in Rust. It serves HLS and DASH from MP4, MKV, WebM
and MPEG transport stream (`.ts`, `.m2ts`) files by **remuxing**: compressed frames are copied out of the source, never
re-encoded. An optional transcode mode re-encodes to H.264/AAC HLS (MPEG-TS or
fMP4) on demand, segment by segment, when ffmpeg is configured. It is a library
crate: the moss media server embeds it, and there is no stand-alone server.

vod began as a port of nginx-vod-module (pinned in `reference/` for reading).
Since 2026-12-09 it is developed on its own terms; its goldens are snapshots of
its own output. The original Go implementation was removed; it lives at the git
tag `go-final` of the old vod repository.

## Try it

`vod-test-server` (`src/bin/vod-test-server.rs`) is a small HTTP server for the
tests. It makes the same engine call as moss. Install the toolchain pinned by
the repository's `rust-toolchain.toml`, then, in this folder (`crates/vod`):

```bash
make test-server
../../target/release/vod-test-server -root tests/corpus/files -listen 127.0.0.1:8000
```

Ask for what a player asks for:

```bash
# URL grammar: /<hls|hlsfmp4|dash>/<id>/<artifact>
curl -s http://127.0.0.1:8000/hls/avc_aac.mp4/master.m3u8
curl -s http://127.0.0.1:8000/hls/avc_aac.mp4/index-v1-a1.m3u8
curl -o seg1.ts http://127.0.0.1:8000/hls/avc_aac.mp4/seg-1-v1-a1.ts
```

Manifests contain only relative URLs, so they work behind any mount path or TLS
terminator. The test server also accepts the paths of the nginx reference,
`/local/<proto>/content/<id>/<x>`, which the goldens use.

Run it without arguments for its options. `-ignore-edit-list` is off by default:
MP4 edit lists are honoured, by track, which differs from nginx-vod-module (see
"Edit lists" in `docs/api.md`).

Transcoding is off unless `-ffmpeg` names a binary. With it on, an HLS URL
carrying the `-q` token is encoded on demand:

```bash
../../target/release/vod-test-server -root tests/corpus/files -listen 127.0.0.1:8000 -ffmpeg ffmpeg
curl -s http://127.0.0.1:8000/hls/avc_aac.mp4/master-v1-a1-qh480r1000.m3u8
```

## Embed it

vod is a member of moss's Cargo workspace, and only `moss-vodengine` depends on
it (`scripts/check-vod-boundary.sh`). Build an engine from the library crate;
`src/api` holds the embedding surface and `src/bin/vod-test-server.rs` is a
complete example.

## Test

```bash
make rust-check     # corpus verify, fmt, clippy, cargo test
make -C tests help  # reference, golden and corpus gates
```

At the repository root, `make check` runs these tests with the rest of the
workspace, and `make vod-check` runs the heavy gate.

`tests/README.md` describes the harness. The pinned media corpus is local; it
is not available in CI. Work to do is in the GitHub issues of
`kownip/kownip-server`; `TODO.md` only holds older items.

## Documentation

- `docs/request-flow.md`: a guided tour from file to playing stream
- `docs/library.md`, `docs/api.md`: embedding guide and public API, written
  against the Go library (historical; the Rust API in `src/api` is current)
- `docs/rust-port-notes.md`: notes from the port (historical)

## Scope

MP4, Matroska/WebM and WebVTT side files are read; HLS (MPEG-TS and fMP4) and
DASH (fMP4 and WebM) are written. ffmpeg is needed only when transcoding is
enabled; transcoded output is H.264/AAC in HLS. No live, no DRM.
