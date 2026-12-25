> **Historical.** Declarations here describe the removed Go package (git tag `go-final`). The Rust API is in `src/api`.

# Public API — `github.com/kownip/vod`

Status: **implemented (stage 8).** The declarations below match the compiled
package; `go doc github.com/kownip/vod` is authoritative if this page drifts.
The design history and the questions behind it are at the end of §9.

Everything not listed here stays under `internal/`. DTOs are flat structs with
JSON tags, **not** re-exports of `internal/media`, so internals can change without
breaking the media server.

---

## 1. Source and File

```go
// Source opens media items by ID. The ID is opaque to vod.
type Source interface {
    // Open returns ErrNotFound (errors.Is) for an unknown ID.
    Open(ctx context.Context, id string) (File, error)
}

// File is one opened media item. Implementations must be safe for concurrent
// ReadAt, and ReadAt must return an error on a short read (io.ReaderAt contract:
// n < len(p) implies a non-nil error). vod never serves a truncated segment.
type File interface {
    io.ReaderAt
    io.Closer
    Size() int64
    ModTime() time.Time
    // Version identifies this exact content (ETag, or size+mtime+inode).
    // Equal Version => identical bytes. It keys the metadata cache.
    Version() string
}

// DirSource serves files directly under Root; ID is the file name.
type DirSource struct{ Root string }
func (d DirSource) Open(ctx context.Context, id string) (File, error)
```

How an ID becomes bytes (settled in discussion): the client requests
`/hls/<id>/...`, vod calls `Source.Open(id)`, and **the media server's `Source`
maps the ID to storage** (an in-process function call, not a network hop). A
`Source` for remote storage returns its own `File` (vod has no reader for web
addresses; it was deleted, see the V-P1-4 entry in kownip/docs); for local
storage it returns a `File` over `os.File` (`DirSource` does this). Parsed
metadata is cached by `ID + Version`, and the open `File` is kept per item
(refcounted), so N segment requests cost far fewer than N `Open` calls.

Serving model (settled): vod keeps `Handler()` and serves segments to clients
directly; the media server issues signed links and vod verifies them through the
`Authorizer`. The media server MAY proxy the handler behind its own routes; both
work. Streaming (forward-only) parsing is out of scope.

Decisions: `Open` takes a `ctx` so a WebDAV source can cancel; `File` is
`io.Closer` because vod refcounts handles (stage 3); `Version()` is required, not
optional, so cache correctness never depends on mtime alone.

## 2. Engine and Options

```go
type Options struct {
    Root              string        // directory shorthand for DirSource; exactly one of Root/Source
    Source            Source        // required (or Root)
    SegmentDurationMS uint64        // 0 => 4000
    CacheSize         int           // memory tier, parsed-asset entries; 0 => 64 ; CacheBytes adds an optional byte cap (0 = none)
    RevalidateAfter   time.Duration // staleness window; 0 => 2s, negative => every request
    IndexDB           *sql.DB       // optional persistent MKV index (stage 4b): memory -> DB -> cold parse;
                                    // vod owns its table, no driver import; SQLite or Postgres only
    IndexDialect      IndexDialect  // IndexSQLite | IndexPostgres; required when IndexDB != nil
    Authorizer        Authorizer    // nil => allow all
    Hooks             Hooks         // zero value => no-ops
    Logger            *slog.Logger  // nil => slog.Default()
    CloseTimeout      time.Duration // 0 => 30s
    Transcode         TranscodeOptions // zero value disables transcoding (declarations below)
}

// TranscodeOptions configures on-demand transcoding. Every zero value is the
// documented default; a negative duration or count is an error in New.
type TranscodeOptions struct {
    FFmpegPath     string        // "" disables transcoding; checked by New
    Storage        Storage       // where finished segments live; "" = StorageDisk
    WorkDir        string        // StorageDisk only: "" = os.TempDir()/vod-transcode; vod owns it
    MaxConcurrent  int           // running ffmpeg processes; 0 = unlimited
    IdleTimeout    time.Duration // a run no request has used for this long is stopped; 0 = 60 s
    SegmentTimeout time.Duration // how long a request waits while the conversion makes no progress; 0 = 30 s
    CacheBytes     int64         // cap for finished segments; 0 = disk: min(4 GiB, 1/4 of WorkDir's filesystem), memory: 512 MiB
    MaxAhead       int           // segments a run may get ahead of the last request before it pauses; 0 = 15 (at most 2 over an on-demand File)
    Threads        int           // ffmpeg -threads; 0 = ffmpeg's default
    Preset         string        // x264 preset; "" = "veryfast"
}

// Storage is where finished transcoded segments are kept (server-wide). Both
// are caches: nothing is kept past Close.
type Storage string

const (
    StorageDisk   Storage = "disk"   // files under TranscodeOptions.WorkDir
    StorageMemory Storage = "memory" // vod's own memory; WorkDir is unused
)

type IndexDialect string
const (
    IndexSQLite   IndexDialect = "sqlite"
    IndexPostgres IndexDialect = "postgres"
)

type Engine struct{ /* unexported state */ }

func New(opts Options) (*Engine, error)
func (e *Engine) Handler() http.Handler              // see §6 for the URL grammar
func (e *Engine) Probe(ctx context.Context, id string) (*MediaInfo, error)
func (e *Engine) ReadAttachment(ctx context.Context, id string, index int) (io.ReadCloser, error) // §3
func (e *Engine) Capabilities() Capabilities
func (e *Engine) CanServe(info *MediaInfo, t Target) (Verdict, error)
func (e *Engine) Location(id string, t Target) (string, error)
func (e *Engine) Invalidate(id string)               // drop cached metadata; open requests finish on their handle
func (e *Engine) Close() error                       // bounded by CloseTimeout; wraps ErrCloseTimeout
```

`BaseURL`, `ManifestURL` and `CacheValidation` are gone: validation is always on
(the `File.Version` key), and manifests are relative. `Root` stays as the
directory shorthand (exactly one of `Root`/`Source`). `Logger` is a
`*slog.Logger`. `Probe` never goes through the serving cache (handoff §2.11).
When `IndexDB` is set, a `Probe` that has to cold-parse an MKV also saves its
index, so a library scan at ingest warms the index (stage 4b).

The package-level forms of the decisions are kept too:

```go
func CapabilityMatrix() Capabilities      // method form: Engine.Capabilities()
func CanServe(info *MediaInfo, t Target) (Verdict, error)
func Location(id string, t Target) (string, error)
const CapabilitiesVersion = 7 // transcode rows (Mode "transcode") and the Transcode section; hls+fmp4 is a transcode target
```

`Close` refuses new loads immediately, then waits for in-flight leases and
background index writes up to `CloseTimeout`. If the deadline passes it
force-closes the remaining `File`s and returns an error that satisfies
`errors.Is(err, ErrCloseTimeout)`; a normal close returns as soon as they finish.

`Transcode` is off unless `TranscodeOptions.FFmpegPath` is set. When it is set,
`New` resolves the binary, runs `-version`, `-encoders`, `-decoders` and
`-filters` (with a 5 s timeout), and fails unless `libx264` and `aac` encoders,
the `scale`, `overlay` and `format` filters, and a decoder for every codec the
matrix advertises (h264, hevc, av1, vp8, vp9) are present. Misconfiguration is a
startup error, not a first-play surprise. An unknown `Storage`, a negative
duration or count, and a `Preset` that is not an x264 name are also errors.

### Edit lists

An MP4 `elst` box can start a track later than its first sample. vod honours
it unless `ignore_edit_list` is set in the options (the same switch
as nginx-vod-module's `vod_ignore_edit_list`). A leading empty edit is handled
as in nginx-vod-module (the track starts later by the empty duration). A first
non-empty edit with `media_time > 0` and no empty edit before it is handled
per track, by its size, and this is where vod deliberately differs:

- `media_time` of 100 ms or less (B-frame delay, audio priming): every sample
  is kept and the track's timestamps move earlier by its own `media_time`, so
  that presentation time `media_time` is the start of the timeline.
- `media_time` over 100 ms (a file cut at a non-key frame): video starts at the
  first key frame whose presentation time is at or after `media_time`; audio
  starts at its first sample at or after it. Earlier samples are not output.
  Then the track moves earlier by its own `media_time`. The declared duration
  is the sum of the samples that are output.
- A negative composition offset (`ctts` version 1) is undone in the same way:
  the pts of every sample is raised by the delay, so the track moves earlier by
  that delay too.
- No track is moved by another track's offset, so the difference between the
  tracks is the one the source has. A timestamp cannot be negative, so all
  tracks move later by one common constant (never more than the largest shift).
  Only differences between timestamps are meaningful.
- Matroska has no edit list, but its demuxer raises every pts by the B-frame
  delay in the same way (`min_pts_delay`); the same per-track shift is applied.

- The presentation starts at the first video frame. For a file with video,
  audio frames that present before the first video frame are not output
  (timestamps of the rest are unchanged), and every track moves earlier by the
  video's first decode time, so the timeline and segment 0 begin at the video.
  A late video (an empty edit) has no audio-only lead. Audio-only files are
  unchanged. This applies with `-ignore-edit-list` too. The reason: hls.js
  and Safari map time differently when audio starts before video; starting
  both at the first video frame makes them agree.

nginx-vod-module with `vod_ignore_edit_list off` ignores a positive
`media_time` and plays from sample 0, which leaves video about one B-frame
delay (60 to 80 ms) behind the audio on B-frame files, and keeps the pre-roll
of a cut file. vod is not byte-identical to it for these files. The tests that
compare against the reference use `-ignore-edit-list` for exact bytes, and for
the other files they compare each track sample by sample (same count, sizes,
bytes, key frames) with timestamps equal up to one constant per track
(`tests/verifier/verify_goldens.py --timing-tolerant`), and for files with video they may lack the leading audio samples before the first video frame (reported per track). The reason: correct
audio/video timing is worth more than byte parity with the reference.

### Long files

nginx-vod-module refuses a track with more than 1,048,576 frames
(`vod_max_frame_count`). 48 kHz AAC has that after 6 h 12 min. vod has the limit
for another reason and leaves that default on purpose: it bounds the memory of the
frame tables of a file. All tracks of a file together can have 22.4 million frames
(`media::MAX_FRAME_COUNT`, 512 MiB at 24 bytes for a frame), but not more than the
file has bytes, because an MP4 of a few hundred bytes can describe billions. 24
hours of 60 fps video with three 48 kHz AAC tracks have 17.3 million.

| What | Limit |
|---|---|
| The time of a track | 2^32 ms (49 days) |
| Segments of a playlist | 100,000 (111 hours at 4 s) |
| The `moov` of an MP4 | 512 MiB, or 64 MiB inflated when the file stores it compressed |
| The metadata of a Matroska file | 64 MiB (Info, Tracks and Cues) |

A Matroska file of 256 MiB or more with Cues has no frame tables in memory: each
segment reads its own.

## 3. MediaInfo

```go
type MediaInfo struct {
    ID         string        `json:"id"`
    Container  string        `json:"container"`   // "mp4", "matroska", "webm", "webvtt"
    Version    string        `json:"version"`     // File.Version() at probe time
    SizeBytes  int64         `json:"size_bytes"`
    DurationMS uint64        `json:"duration_ms"`
    BitrateBPS uint64        `json:"bitrate_bps"` // 0 if unknown
    Tracks     []Track       `json:"tracks"`
    Extra      *Extra        `json:"extra,omitempty"` // Matroska and WebM: never nil. MP4: only the chapters, nil without any. WebVTT: nil
}

type Track struct {
    Index     int       `json:"index"`          // position in Tracks, stable per Version
    Number    int       `json:"number"`         // 1-based ordinal within Type; the v1/a2 number the URL grammar and Target use
    Type      TrackType `json:"type"`           // "video" | "audio" | "subtitle"
    Codec     string    `json:"codec"`          // RFC 6381, e.g. "avc1.640028", "mp4a.40.2"; empty for subtitles (see SubtitleFormat)
    CodecName string    `json:"codec_name"`     // "h264", "aac", "hevc", ...
    Language  string    `json:"language,omitempty"` // ISO 639-2
    Title     string    `json:"title,omitempty"`
    Default   bool      `json:"default"`
    Forced    bool      `json:"forced,omitempty"`   // subtitles: forced narrative track
    SubtitleFormat string `json:"subtitle_format,omitempty"` // "webvtt", "srt", "ass", "pgs", ... (image-based formats are unservable until transcode)
    DurationMS uint64   `json:"duration_ms"`
    BitrateBPS uint64   `json:"bitrate_bps"`
    Video     *VideoInfo `json:"video,omitempty"` // Width, Height, FrameRate, HDR
    Audio     *AudioInfo `json:"audio,omitempty"` // Channels, SampleRate, Layout
}

type TrackType string // "video" | "audio" | "subtitle"

type VideoInfo struct {
    Width     int     `json:"width"`
    Height    int     `json:"height"`
    FrameRate float64 `json:"frame_rate"` // 0 if variable or unknown
    HDR       string  `json:"hdr"`        // "" (SDR) | "hdr10" | "hlg" | "dolby_vision"
}

type AudioInfo struct {
    Channels   int    `json:"channels"`
    SampleRate int    `json:"sample_rate"`
    Layout     string `json:"layout"` // "mono", "stereo", "5.1", ...
}

// Extra is the container metadata beyond the tracks (backlog B1). Probe sets it
// for Matroska and WebM, where it is never nil (empty when the file has none).
type Extra struct {
    Title       string       `json:"title,omitempty"`        // Info Title
    MuxingApp   string       `json:"muxing_app,omitempty"`   // Info MuxingApp
    WritingApp  string       `json:"writing_app,omitempty"`  // Info WritingApp
    DateUTC     string       `json:"date_utc,omitempty"`     // Info DateUTC, RFC 3339; empty if absent
    Tags        []Tag        `json:"tags,omitempty"`         // one entry per Tag with at least one SimpleTag
    Chapters    []Chapter    `json:"chapters,omitempty"`     // top-level chapters of every edition, in file order
    Attachments []Attachment `json:"attachments,omitempty"`  // in file order; see ReadAttachment
}

// Tag is one Matroska Tag. TrackNumber is the Matroska TrackNumber (not
// Track.Number, which is the per-type ordinal) and 0 when the tag is not about
// one track. That covers the whole file, and chapter, edition and attachment
// targets, which TargetTypeValue tells apart. A tag targeting a track UID that
// the file's Tracks do not list is dropped.
type Tag struct {
    TargetType      string      `json:"target_type,omitempty"`       // "ALBUM", "TRACK", ...
    TargetTypeValue int         `json:"target_type_value,omitempty"` // 50 (the spec default) when absent
    TrackNumber     int         `json:"track_number,omitempty"`      // Matroska TrackNumber, 0 = not one track
    Items           []SimpleTag `json:"items,omitempty"`
}

// SimpleTag is one name/value pair. Language is empty when the file has no
// TagLanguage; Default is true unless the file says false (the Matroska
// default). Children are nested SimpleTags, at most 8 levels deep.
type SimpleTag struct {
    Name     string      `json:"name"`
    Value    string      `json:"value,omitempty"`
    Language string      `json:"language,omitempty"`
    Default  bool        `json:"default,omitempty"`
    Children []SimpleTag `json:"children,omitempty"`
}

// Chapter is one ChapterAtom. StartMS and EndMS are milliseconds (the Matroska
// nanoseconds, rounded down); EndMS is 0 when the file gives none. Edition is
// the 1-based ordinal of its EditionEntry. Title and Language come from its
// first ChapterDisplay.
type Chapter struct {
    Edition  int       `json:"edition,omitempty"`
    UID      uint64    `json:"uid,omitempty"`
    StartMS  uint64    `json:"start_ms"`
    EndMS    uint64    `json:"end_ms,omitempty"`
    Title    string    `json:"title,omitempty"`
    Language string    `json:"language,omitempty"`
    Hidden   bool      `json:"hidden,omitempty"`
    Children []Chapter `json:"children,omitempty"`
}

// Attachment is one attached file. Index is its position in Extra.Attachments,
// the value ReadAttachment takes. Offset is the absolute file offset of the
// FileData payload; Probe does not read the payload.
type Attachment struct {
    Index       int    `json:"index"`
    Name        string `json:"name,omitempty"`
    MimeType    string `json:"mime_type,omitempty"`
    Description string `json:"description,omitempty"`
    SizeBytes   int64  `json:"size_bytes"`
    Offset      int64  `json:"offset"`
}
```

Decisions: tracks are addressed by `Number` (per type, 1-based, the same numbers the
URL grammar uses: `v1`, `a2`); `Index` is the position in `Tracks`, valid for one
`Version`. No stable container IDs (TrackUID / track_ID). The track list carries what a
library page needs to show: language, title, codec, channels/layout, default, forced.

Extra rules (backlog B1):

- **Probe only.** The serving path never reads these sections, and they are not in
  the metadata cache or the index blob. A library scan that calls `Probe` pays for
  them; playback does not.
- **Where they are.** The SeekHead names Tags, Chapters and Attachments. A missing
  or wrong entry is tolerated: the reader walks the Segment's top-level children by
  header and skips Clusters by size.
- **Bounded reads.** A section is read whole up to 16 MiB. Attachment payloads are
  never read: their offset and size come from the element header.
- **Caps.** Exceeding one truncates the list and parsing goes on; nothing fails.
  Caps: 10000 simple tags, 10000 chapters, 1000 attachments, 64 KiB per string,
  nesting depth 8.
- **Corrupt is absent.** A section that is truncated or does not parse contributes
  nothing. `Probe` still succeeds and returns the tracks.
- **Trailing NUL padding** on strings is dropped.

`ReadAttachment` returns the payload of `Extra.Attachments[index]`, read from the
source by `ReadAt` on each `Read` and never cached. Close the reader. An index out
of range, or an unknown id, is `ErrNotFound`. The index is valid for the `Version`
`Probe` reported; a changed file is read as it is now.

## 4. Targets, verdicts, capabilities

```go
type Protocol string // "hls" | "dash"
type Packager string // "mpegts" | "fmp4" | "webm"
type Mode string     // "remux" | "transcode" (a Target with Transcode set answers "transcode")

type Target struct {
    Protocol Protocol `json:"protocol"`
    Packager Packager `json:"packager"`

    // Track selection, made by the media server from MediaInfo before the
    // stream is requested (library page choice or saved preference). Numbers
    // are Track.Number. With all three zero, the manifest lists every track and
    // the container's own defaults apply.
    Video        int  `json:"video,omitempty"`     // 0 = default video track
    Audio        int  `json:"audio,omitempty"`     // 0 = default audio track
    Subtitle     int  `json:"subtitle,omitempty"`  // 0 = no subtitle selected (none is the default)
    OnlySelected bool `json:"only_selected,omitempty"` // true: manifest lists only the selected tracks;
                                                       // false: selected tracks are the defaults, the rest stay listed so a player menu can switch
    // AllSubtitles lists every subtitle track the route can serve (text tracks;
    // picture tracks are never renditions), and Subtitle, when set, is the
    // default one. For clients whose native player shows the stream's own
    // subtitles. It widens only the subtitles: OnlySelected still narrows video
    // and audio.
    AllSubtitles bool `json:"all_subtitles,omitempty"`
    // Transcode, when non-nil, asks for a re-encoded stream (Mode "transcode").
    // It requires Video > 0, and Audio == 0 then means "no audio" rather than
    // "default audio".
    Transcode *TranscodeSpec `json:"transcode,omitempty"`
    // AudioTranscode, when non-nil, converts the selected audio track and keeps
    // the video on the remux path (video and subtitles Mode "remux", that audio
    // "transcode"). hls+fmp4 only; cannot be combined with Transcode. The
    // converted track is its own audio rendition. Location adds a -qa<c><N>r<K>
    // token (e.g. -qaac6r384). Serving is not wired yet (backlog B7, slice 4):
    // CanServe and Location answer, the handler does not.
    AudioTranscode *AudioTranscodeSpec `json:"audio_transcode,omitempty"`
    // On the wire (Location, §6): OnlySelected uses master-v<V>-a<A>-t<T>; with
    // OnlySelected false, Audio/Subtitle become the da<N>/dt<N> default tokens.
    // A transcode appends the -q token and always spells audio -a<N>.
}

// TranscodeSpec asks for a re-encoded stream instead of a remux. The media
// server maps its quality names ("1080p", "720p", ...) to these numbers; vod
// hard-codes no presets beyond the bitrate default.
type TranscodeSpec struct {
    VideoCodec string `json:"video_codec"` // "h264" is the only value this build accepts
    // MaxHeight caps the output height in pixels; 0 keeps the source height.
    // vod never upscales. When set it must be even and in [144, 4320].
    MaxHeight int `json:"max_height,omitempty"`
    // MaxBitrateBPS caps the video bitrate. 0 picks DefaultTranscodeBitrate
    // for the output height. When set it must be a multiple of 1000 in
    // [100_000, 100_000_000], so that the URL token is canonical.
    MaxBitrateBPS uint64 `json:"max_bitrate_bps,omitempty"`
    // BurnSubtitle is the Track.Number of an image-based subtitle (PGS,
    // VobSub) drawn into the picture; 0 burns nothing.
    BurnSubtitle int `json:"burn_subtitle,omitempty"`
}

// DefaultTranscodeBitrate is the video bitrate used when MaxBitrateBPS is 0,
// by output height: <=480: 1_500_000; <=720: 4_000_000; <=1080: 8_000_000;
// above: 20_000_000.
func DefaultTranscodeBitrate(height int) uint64

type Verdict struct {
    OK      bool           `json:"ok"`
    Mode    Mode           `json:"mode"`            // meaningful only if OK
    Tracks  []TrackVerdict `json:"tracks"`          // one per MediaInfo track
}

type TrackVerdict struct {
    Index   int    `json:"index"`
    Served  bool   `json:"served"`
    Reason  Reason `json:"reason,omitempty"` // set when !Served
    Mode    Mode   `json:"mode,omitempty"`   // set when Served: "remux" or "transcode"
    BurnIn  bool   `json:"burn_in,omitempty"` // the track is drawn into the video
}

// Reason is a stable, machine-readable code. Image-based subtitles are refused
// with "subtitle_image_based" unless a transcode burns them in; that track then
// gets a verdict of OK with Mode "transcode" and BurnIn true.
// The list is not exhaustive; compiled in api_types.go as Reason* constants.
type Reason string // "codec_unsupported_for_target" | "no_av_tracks" |
                   // "subtitle_only" | "subtitle_image_based" |
                   // "container_unsupported" | "transcode_unavailable" |
                   // "hdr_tonemap_unsupported" | "burn_in_unsupported" |
                   // "not_selected"

type Capabilities struct {
    Version   int                    `json:"version"` // bumped when the matrix changes
    Entries   []CapabilityEntry      `json:"entries"`
    Transcode *TranscodeCapabilities `json:"transcode,omitempty"` // nil: no ffmpeg
}

// TranscodeCapabilities says which transcodes this engine can run. Nil when
// transcoding is disabled (no Options.Transcode.FFmpegPath). Both HLS packagers
// are targets: the same H.264/AAC output in MPEG-TS or fMP4.
type TranscodeCapabilities struct {
    Targets     []Target `json:"targets"`      // protocol+packager pairs: hls+mpegts, hls+fmp4
    VideoCodecs []string `json:"video_codecs"` // output, e.g. ["h264"]
    AudioCodecs []string `json:"audio_codecs"` // output, e.g. ["aac"]
    AudioOnly   []string `json:"audio_only,omitempty"` // codecs AudioTranscode writes: "aac", plus "eac3" if ffmpeg has the encoder
    BurnIn      []string `json:"burn_in"`      // subtitle formats that can be burned in, e.g. ["pgs", "vobsub"]
    MaxHeight   int      `json:"max_height"`   // 2160
    HDR         bool     `json:"hdr"`          // false: HDR sources are refused
    HWAccel     string   `json:"hwaccel"`      // "" = software
    FFmpeg      string   `json:"ffmpeg"`       // version line, for diagnostics
}

type CapabilityEntry struct {
    Target Target `json:"target"`
    Codec  string `json:"codec"`   // codec_name, e.g. "h264"
    Mode   Mode   `json:"mode"`
}
```

**Packager mapping** (from audit B, 2026-10-21; measured on the corpus, see
the root `docs/vod-packaging-rules.md`; confirmed and implemented in
`internal/capability`, which `CanServe` and `CapabilityMatrix` both read):

| Protocol | Packager | Served by | Valid when |
|---|---|---|---|
| `hls` | `fmp4` | `/hlsfmp4/` | every selected codec is in the HLS mask (AVC, HEVC, AV1, AAC, AC-3, E-AC-3, MP3, DTS, FLAC) |
| `hls` | `mpegts` | `/hls/` | first selected A/V track is AVC or audio. `/hls/` is AUTO and silently emits fMP4 for HEVC, so HEVC is refused for `mpegts` (reason `codec_unsupported_for_target`) unless a forced-TS path is added |
| `dash` | `fmp4` | `/dash/` | AVC, HEVC, AAC, AC-3, E-AC-3 |
| `dash` | `webm` | `/dash/` | VP8, VP9, AV1, Vorbis, Opus (the MPD picks per codec) |
| `hls`+`webm`, `dash`+`mpegts` | | | not supported: `ErrUnsupportedFormat` |

`Target.Transcode` (the `-q` URL token) is accepted on `hls`+`mpegts` and
`hls`+`fmp4`: both carry the same H.264/AAC software output, one in MPEG-TS and
one in fragmented MP4. `dash`+`fmp4`, `dash`+`webm`, `hls`+`webm` and every
other pair still answer `ErrUnsupportedFormat`, and `CanServe` then returns no
verdict. `Engine.Capabilities().Transcode.Targets` lists exactly those two
pairs, and the matrix gains an `h264`/`aac` row (Mode `"transcode"`) for each.

Embedded text subtitles (Matroska SRT, ASS, SSA and WebVTT, task B1b) are
carried by every target as WebVTT renditions: HLS gets an `EXT-X-MEDIA`
subtitle group and per-segment `.vtt` files, DASH a text `AdaptationSet` with a
whole-file `<BaseURL>sub-t<N>.vtt</BaseURL>`. The matrix therefore lists
`webvtt`, `srt`, `ass` and `ssa` for all four targets; for a remux Target,
image-based formats (PGS, VobSub, DVB) are never listed and `CanServe` refuses
them with `subtitle_image_based` (`mov_text`, backlog B1c, is
`codec_unsupported_for_target`). A transcode Target can serve one of them by
naming it in `Transcode.BurnSubtitle` (§4, "Transcode targets"). For an MKV PGS
track the verdict does not change, but its display sets are served in segments,
`seg-<K>-t<N>.sup`, on the grid of `index-t<N>.m3u8`.

There is no `auto` packager: an explicit packager keeps `CanServe` and the URL honest. Not
advertised until fixed: FLAC over HLS/TS (manifest succeeds, `seg-*.ts` is 404), FLAC over DASH
(silently dropped), MP3/DTS over DASH (mask rejects them). The capability table must be generated
from `hls.SelectContainerForTracks` and the DASH `codecInfoFor` plus masks, not copied.

`ClientProfile` (what a client can play) is a **media-server type**, not ours
(decided): vod advertises `Capabilities`; the media server intersects it with its
client. This revises the handoff sketch, which listed it as a vod DTO.

`CanServe` evaluates the whole `Target`: `TrackVerdict.Served` means "this track
would appear in the manifest for this Target". A `Target` naming a `Number` that
does not exist is an error, not a verdict.

### Transcode targets

A `Target` with `Transcode` set asks for a re-encoded stream, not a remux. v1
produces H.264 + AAC-LC stereo into HLS, as MPEG-TS (`hls+mpegts`) or fMP4
(`hls+fmp4`): any other protocol or packager is `ErrUnsupportedFormat`, at `Location` and at `CanServe` alike. The
selection is explicit — `Video > 0` is required, and `Audio == 0` means **no
audio**, not "default audio".

`CanServe` serves the selected video and the selected audio as `Mode
"transcode"`, the burn-in subtitle (pgs/vobsub only) as `Mode "transcode"` with
`BurnIn: true`, and other text subtitles under the remux rules (`Mode "remux"`,
a WebVTT rendition). Other video and audio tracks are `not_selected`, and other
image subtitles are `subtitle_image_based`; neither is in scope, so they do not
fail the verdict. An HDR source is refused with `hdr_tonemap_unsupported` (this
build has no tone mapping), a video codec the encoder cannot decode with
`codec_unsupported_for_target`, and a burn track that is not pgs/vobsub with
`burn_in_unsupported`. On an engine without ffmpeg every track is
`transcode_unavailable`; the package-level `CanServe` answers as if ffmpeg were
present, and an `Engine` answers for its own build. `Verdict.OK` requires the
selected video to be served and every in-scope track to be served.

Validation is an error, not a verdict: `VideoCodec` must be `"h264"`,
`MaxHeight` 0 or even in [144, 4320], `MaxBitrateBPS` 0 or a multiple of 1000 in
[100 000, 100 000 000], `BurnSubtitle` must name a subtitle track, and a
`BurnSubtitle` that `Subtitle` also selects is refused. `DefaultTranscodeBitrate`
is the video bitrate when `MaxBitrateBPS` is 0: 1.5 Mbit/s up to 480 lines,
4 Mbit/s up to 720, 8 Mbit/s up to 1080, 20 Mbit/s above. Audio is always
AAC-LC stereo at 160 kbit/s.

An engine with transcoding enabled appends two `CapabilityEntry` rows to the
matrix (`hls`+`mpegts`, codecs `h264` and `aac`, `Mode "transcode"`) and sets
`Capabilities.Transcode`. An embedder that does not want transcoding advertises
exactly the remux matrix.

The matrix is generated from **one table** that the handler also reads, so
`CanServe` cannot drift from the HTTP status (stage 5).

## 5. Authorizer, Hooks, errors

```go
// Authorizer runs on every request the Handler serves, including segments, Range,
// HEAD and conditional (304) requests. It runs after the route has been parsed
// (the item ID is known) and before the source is opened, so a denial cannot
// reveal whether an item exists. Return a non-nil error to refuse:
// ErrUnauthorized => 401, ErrForbidden => 403, ErrNotFound => 404, anything
// else => 500. The response is a short status text and carries no
// WWW-Authenticate (the media server owns the challenge).
// The root package exports vod.ErrNotFound (an alias of the source error, added
// with the engine item of stage 2a) so callers can return it.
type Authorizer func(r *http.Request, id string) error

// Hooks report what vod did, for logging, metrics and later debugging. Optional;
// the zero value is a set of no-ops. Hooks never carry video bytes, request URLs
// with tokens, or storage URLs (those are credentials).
//
// Called synchronously after the work finished (after the response is written for
// OnRequest). Must return quickly and must not block; hooks run outside every
// engine lock. A panic in a hook is recovered, logged through Options.Logger
// and never fails the request.
// RequestEvent, LoadEvent and TranscodeEvent are in-process payloads: they have
// no JSON tags and no wire form.
type Hooks struct {
    OnRequest   func(RequestEvent)
    OnLoad      func(LoadEvent)
    OnTranscode func(TranscodeEvent)
}

type RequestEvent struct {
    ID       string        // the item ID
    Kind     string        // "master", "index", "iframes", "manifest", "init", "segment", "fragment", "subtitle", "subtitle_ass", "subtitle_pgs_segment", "attachment"
    Segment  int           // segment number for Kind "segment", else 0
    Status   int           // HTTP status written
    Bytes    int64         // body bytes written
    Range    bool          // request carried a Range header
    StartMS, EndMS uint64  // media time covered by a "segment"/"fragment" response, else 0 (optional;
                           // lets the media server map a request to a position; a rough signal only,
                           // players fetch ahead, so real watch time comes from player heartbeats)
    Duration time.Duration // total handler time
    Err      error         // set when Status >= 400; a typed error where one applies
}

type LoadEvent struct {
    ID        string
    Version   string        // File.Version() the metadata belongs to
    Source    string        // "index" (database hit) | "parse" (read from the file: a full cold
                            // parse for MKV, a metadata read for MP4). Fired only on a memory
                            // miss, never per request.
    IndexSaved bool         // Source "parse" of an MKV with IndexDB set: whether the save succeeded
    ReadAtCalls int         // File.ReadAt calls made by this load
    BytesRead int64         // bytes read from the File by this load
    Duration  time.Duration
    Err       error
}

// TranscodeEvent reports the life of one ffmpeg run. Every "start" is followed
// by exactly one "end" for the same RunID, including at Close. "reject" has no
// start or end. Events never carry URLs, paths or ffmpeg's stderr.
type TranscodeEvent struct {
    Kind         string        // "start" | "end" | "reject"
    ID           string        // item ID
    Stream       string        // opaque stream key (hex); the same for every run of one stream
    RunID        uint64        // unique per run within the process; 0 for "reject"
    Spec         TranscodeSpec
    StartSegment int           // 1-based segment the run started at (wire numbering)
    Segments     int           // "end": segments the run finished
    Reason       string        // "end": "idle" | "seek" | "merged" | "ahead" | "evicted" |
                               //        "finished" | "error" | "closed" |
                               //        "source" (a read of the source failed);
                               //        "reject": "busy"
    Duration     time.Duration // "end": process lifetime
    Err          error         // "end" with Reason "error": exit status and a short cause
    Running      int           // runs alive after this event
}

var (
    ErrNotFound          = errors.New("vod: not found")
    ErrUnsupportedFormat = errors.New("vod: unsupported container format")
    ErrUnsupportedCodec  = errors.New("vod: unsupported codec for target")
    ErrUnauthorized      = errors.New("vod: unauthorized")
    ErrForbidden         = errors.New("vod: forbidden")
    ErrCloseTimeout      = errors.New("vod: close timeout")     // Engine.Close gave up waiting
)
```

A run is an **encoder, not a viewer**: two viewers at the same position share one
run, and its finished segments, so `TranscodeEvent.Running` counts ffmpeg
processes (the CPU cost), not sessions. A media server that wants to cap viewers
counts its own playback sessions; one that wants to cap CPU uses
`MaxConcurrent` or this gauge.

## 6. URL grammar and mounting

The handler serves paths **without** a prefix:

```
/<hls|hlsfmp4|dash>/<id>/<artifact>        e.g.  /hls/9f3a/master.m3u8
```

- `Handler()` serves paths **without** a prefix; the media server mounts it with
  `http.StripPrefix("/video", e.Handler())`.
- **Manifests are relative-only.** Every artifact of an item lives in the same
  directory as the manifest that references it, so every URL a manifest emits
  is the bare file name (`index-v1-a1.m3u8`, `init-v1-a1.mp4`,
  `seg-1-v1-a1.ts`, `seg-1-t2.vtt`, `index-t2.m3u8`, `sub-.vtt`, the iframes
  URI, `EXT-X-MAP`, DASH `BaseURL`/`SegmentTemplate`). No scheme, host, mount path, item ID or leading
  slash appears anywhere in a manifest; players resolve each name against the
  manifest's own URL. The same item therefore works behind any mount and any
  origin, and signed query strings are the media server's business.
- `Location(id, Target)` returns the relative path (`hls/9f3a/master.m3u8`); the
  media server prepends its own mount and origin and signs it if it wants.
- `<id>` is a single path segment, percent-decoded then passed to `Source.Open`.
  Slashes in an ID must be escaped by the caller (`url.PathEscape`).
- With a track selection in `Target`, `Location` returns the path of the manifest for
  that selection. The selection is carried in the existing track tokens:
  - `OnlySelected`: `master-v<V>-a<A>-t<T>.m3u8` / `manifest-v<V>-a<A>-t<T>.mpd`;
    a zero `Video`/`Audio`/`Subtitle` omits that token, which means "all tracks
    of that type".
  - `OnlySelected == false` with `Audio = N`: the existing `v`/`a` tokens stay
    available, and the new `da<N>` token ("default audio N") marks audio N as the
    rendition default while every track stays listed. `da` combines with `v`/`a`
    in any order. HLS emits `DEFAULT=YES` on that rendition (the others
    `DEFAULT=NO`); DASH has no default flag, so the selected audio's
    `AdaptationSet` moves to the first audio position. `da` naming a track that
    does not exist is a 400, like any other bad track token.
  - `Subtitle > 0`: `OnlySelected` adds the new `t<N>` subtitle token
    (`master-v1-a1-t2.m3u8`, `manifest-t2.mpd`); without it the `dt<N>`
    token ("default subtitle N") keeps every track listed and marks that
    rendition the default. HLS emits `DEFAULT=YES AUTOSELECT=YES` on it
    (a forced track is `FORCED=YES AUTOSELECT=YES`); DASH moves its text
    `AdaptationSet` to the first text position. Subtitles are off by default
    when neither a `dt` token nor the container's default flag says
    otherwise. `t`/`dt` naming a track that does not exist is a 400. A
    subtitle-only HLS master (`master-t2.m3u8`, no variant) is a 400: HLS
    needs at least one A/V variant.
  - `AllSubtitles`: a bare `t` token lists every subtitle track and `dt<N>`
    marks `Subtitle` the default (`master-v1-a1-t-dt2.m3u8`,
    `master-v1-a1-t.m3u8` with no subtitle selected). The `t` is written only
    after an explicit `v`/`a` token: without one every track is listed
    already, and a lone `t` would drop the video and audio. A transcode
    master honours `dt<N>` the same way, and a bare `t` on a file with no
    subtitle tracks lists none instead of failing.
  - A container default (Matroska `TrackFlagDefault`) applies when no `da` token
    is present; ISO BMFF has no flag and keeps "first track of each type".
- A `Target` with `Transcode` set appends the `-q` token after the track tokens:
  `-q<c><H>r<K>[b<B>]`, where `c` is the output codec letter (`h` = H.264), `H`
  the `MaxHeight` (0 = source height), `K` the `MaxBitrateBPS / 1000` (0 =
  default for the output height) and `B` the `BurnSubtitle` track number
  (omitted when 0). The token is canonical: decimal with no leading zeros, and
  no `b0`. A non-canonical token is a 400, so one spec has one URL and one cache
  key. In transcode mode the audio token is always `-a<N>` (never `-da<N>`),
  because the selection is explicit: `hls/9f3a/master-v1-a2-qh720r3000.m3u8`.
  `-q` is accepted only on `hls` and only for the master, index, `.ts` and `.vtt`
  artifacts; on `hlsfmp4`, `dash` or any other artifact it is a 404 wrapping
  `ErrUnsupportedFormat`, and with transcoding disabled every `-q` URL is a 404.
- The mount path is the media server's; `Location` returns
  `hls/<id>/master.m3u8`, `hlsfmp4/<id>/master.m3u8` or `dash/<id>/manifest.mpd`
  with the ID percent-escaped as one path segment.
- Every URL inside a manifest is a bare artifact file name (`index-v1-a1.m3u8`,
  `init-v1-a1.mp4`, `seg-1-v1-a1.ts`, `sub-.vtt`, iframes URI, EXT-X-MAP URI,
  DASH BaseURL/SegmentTemplate). There is no scheme, host, leading slash or ID
  in any manifest, so the mount path and TLS terminator are entirely the media
  server's business.
- Only `vod-test-server` also accepts `/local/<proto>/content/<id>/<artifact>`,
  the form that the goldens use; the library handler does not.

### Raw subtitle files

An MKV can also serve an embedded ASS or SSA track as a file beside the manifests.
No manifest lists it; it exists under `/hls/`, `/hlsfmp4/` and
`/dash/`:

| Artifact | Track | Body | Content-Type |
|---|---|---|---|
| `sub-t<N>.ass` | `S_TEXT/ASS` or `S_TEXT/SSA` | a complete `.ass` file: `CodecPrivate` header, then the track's events | `text/x-ssa` |

`N` is the 1-based per-type subtitle number, the same as the `t<N>` token. The
file is built on demand from the asset's block table and held `File`, so
nothing new is cached and the byte accounting is unchanged; Range, HEAD and
conditional requests behave like every other response, and the `Authorizer`
runs first. A non-matching track (wrong codec), a missing track, a non-MKV
container and a track over the cue/byte caps are 404. `RequestEvent.Kind` is
`"subtitle_ass"`.

### Transcode URLs (`-q`)

A `Target` with `Transcode` set names a master under `/hls/` (MPEG-TS) or
`/hlsfmp4/` (fragmented MP4); the packager picks the container of the same
H.264/AAC output. The token follows the selection tokens and precedes `-x<N>`:

```
-q<c><H>r<K>[b<B>]      c = "h" (h264), H = max height (0 = source height),
                        K = max bitrate / 1000 (0 = default for H),
                        B = burn-in subtitle number (omitted when 0)
```

For id `9f3a`, video 1, audio 2, 720p, 3 Mbps:

| Artifact | `/hls/` (MPEG-TS) | `/hlsfmp4/` (fMP4) |
|---|---|---|
| master | `master-v1-a2-qh720r3000.m3u8` | same name |
| media playlist | `index-v1-a2-qh720r3000.m3u8` | same name |
| init segment | — (MPEG-TS has none) | `init-v1-a2-qh720r3000.mp4`, `video/mp4` |
| segment N | `seg-N-v1-a2-qh720r3000.ts`, `video/mp2t` | `seg-N-v1-a2-qh720r3000.m4s`, `video/mp4` |
| subtitle rendition | `index-v1-a2-t3-qh720r3000.m3u8`, `seg-N-v1-a2-t3-qh720r3000.vtt` | same names |

- The artifact follows the location: `.ts` only under `/hls/`, `.m4s` and
  `init-….mp4` only under `/hlsfmp4/`. A mismatching spelling is a 404 wrapping
  `ErrUnsupportedFormat`, so one container's key never answers the other's
  artifact. Remux is unchanged: both locations still serve `.m4s`, and `.ts`
  parses on both.
- A non-canonical token (`qh0720r3000`, `qh720r03000`, `b0`) is a 400; `-q` on
  `/dash/` or on an iframe playlist is a 404 wrapping `ErrUnsupportedFormat`.
  With transcoding disabled every `-q` URL is that same 404.
- The fMP4 media playlist carries `#EXT-X-VERSION:6` and
  `#EXT-X-MAP:URI="init-<the same tokens>.mp4"`; the MPEG-TS one keeps
  `#EXT-X-VERSION:3`. Both masters advertise the same `CODECS` and `BANDWIDTH`:
  the 10% container headroom is sized for MPEG-TS, the larger container, so one
  selection does not change its band with the location.
- A transcoded stream's timeline starts at +10 s (the MPEG-TS splice offset), so
  its WebVTT renditions carry `X-TIMESTAMP-MAP=MPEGTS:900000,…`; the remux
  renditions of the same track do not.
- Error rows: 503 + `Retry-After: 5` over the concurrency cap, 503 +
  `Retry-After: 2` when the conversion makes no progress for `SegmentTimeout`, 502 when
  ffmpeg fails (including an init that differs from the pinned one), 404 past
  the end of the grid. A client that disconnects while waiting gets no response.

## 7. The test server

There is no stand-alone server. `vod-test-server` (`src/bin/vod-test-server.rs`)
serves the engine's handler for the tests; run it without arguments for its
options.

## 8. Not in this API (deferred, logged)

Thumbnails, DASH transcode output, hardware
encoders (VideoToolbox, VAAPI, NVENC, QSV), HDR tone mapping, burning in text subtitles, adaptive bitrate ladders, kept transcoded
output (segments are a cache), the Matroska Colour, Projection and
ContentEncodings elements and MP4 metadata (backlog B1 left them out), AES-128,
live/growing files.

## 9. Design history

Resolved (owner, 2026-10-21; all six questions):
1. **URL grammar:** drop `/local/` and `content/`; the media server mounts the handler
   under any prefix it likes (manifests are relative).
2. **Track addressing:** per-type 1-based `Number`, matching the URL grammar's `v1`/`a2`;
   no stable container ids.
3. **Track selection:** `Target` carries it (made before the stream request from the
   library page / saved preferences); `OnlySelected` chooses between listing only those
   tracks or marking them default while keeping the rest listed.
4. **`ClientProfile`:** lives in the media server.
5. **`Hooks`:** kept, so the media server gets information back for later debugging.
   `OnRequest` and `OnLoad` as in §5; `OnLoad` fires on a memory miss only and
   `LoadEvent.Source` distinguishes an index (database) hit from a parse, and
   `ReadAtCalls`/`BytesRead` make a slow remote source visible. No tokens or storage URLs in events.
6. **IDs (§6):** the media server uses a UUID per video item. vod treats the ID as an
   **opaque string** (one percent-decoded path segment, compared exactly, no UUID
   validation) so the scheme can change later. The media server must always send one
   canonical form (lowercase), because upper- and lower-case spellings would be two
   cache entries. A UUID is not an access check: segment requests still carry a signed
   token verified by the `Authorizer`. Only `DirSource` is stricter (a plain file name).

All six were verified in the stage-5/5b/6 work: `master.m3u8` and `manifest.mpd`
accept the `v`/`a` tokens, `da<N>` is the default-audio token, and the Packager
mapping in §4 is generated from the same table the handler reads
(`internal/capability`). The `/hls/` location is AUTO (MPEG-TS for AVC/audio,
fMP4 for HEVC), `/hlsfmp4/` forces fMP4, and DASH WebM is chosen per codec, so
`Target{hls, mpegts}` refuses HEVC instead of promising TS the engine would not
emit.
