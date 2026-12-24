//! Fuzz harnesses ported from the Go native fuzz targets. The Go code was
//! removed (git tag `go-final`); "Go" below names the provenance of each port.
//!
//! The seven Go targets (`mp4.FuzzMP4`, `mkv.FuzzMKV`, `mkv.FuzzMKVExtra`,
//! `ebml.FuzzEBML`, `subtitles.FuzzBuildASSFile`, `subtitles.FuzzConverters`
//! and `subtitles.FuzzBuildPGSFile`) each assert a documented error class and a
//! set of structural invariants. This crate keeps the assertions in one place
//! so the libFuzzer targets (`fuzz_targets/*.rs`, run with `cargo fuzz`) and
//! the stable-toolchain smoke driver (`src/bin/fuzz_smoke.rs`) cannot drift.
//!
//! Seeds live in `seeds/<target>/`. MP4 and MKV seeds are decoded copies of
//! the Go checked-in corpus; the Go ASS/converters/PGS seeds are tuples, so
//! their framing is described on the decoder below. The Go `FuzzMKVExtra`
//! seeds were built in Go test code and never checked in; `generated_seeds`
//! rebuilds the same three files (full file, no SeekHead, first half)
//! byte-for-byte from ports of the Go fixture helpers, and a test pins the
//! checked-in copies to them.

use std::cell::Cell;

mod serve;

pub const TARGETS: [&str; 12] = [
    "FuzzMP4",
    "FuzzMKV",
    "FuzzMKVExtra",
    "FuzzEBML",
    "FuzzBuildASSFile",
    "FuzzConverters",
    "FuzzBuildPGSFile",
    "FuzzServe",
    "FuzzRequest",
    "FuzzMoov",
    "FuzzWebVTT",
    "FuzzIndex",
];

/// Run the target's property function over one input.
pub fn check(target: &str, data: &[u8]) -> Result<(), String> {
    match target {
        "FuzzMP4" => check_mp4(data),
        "FuzzMKV" => check_mkv(data),
        "FuzzMKVExtra" => check_mkv_extra(data),
        "FuzzEBML" => check_ebml(data),
        "FuzzBuildASSFile" => check_ass_file(data),
        "FuzzConverters" => check_converters(data),
        "FuzzBuildPGSFile" => check_pgs_file(data),
        "FuzzServe" => serve::check_file(data),
        "FuzzRequest" => serve::check_request(data),
        "FuzzMoov" => serve::check_compressed_moov(data),
        "FuzzWebVTT" => check_webvtt(data),
        "FuzzIndex" => serve::check_index(data),
        other => Err(format!("unknown fuzz target {other}")),
    }
}

/// The checked-in seeds for `target`, read from `seeds/<target>/`, plus the
/// generated ones when the Go target built them in code.
pub fn seeds(target: &str) -> Vec<Vec<u8>> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("seeds")
        .join(target);
    let mut out = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut paths: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path.is_file() {
                if let Ok(data) = std::fs::read(&path) {
                    out.push(data);
                }
            }
        }
    }
    out.extend(if out.is_empty() {
        generated_seeds(target)
    } else {
        Vec::new()
    });
    out
}

/// Seeds the Go targets add with `f.Add` instead of a file. Only
/// `FuzzMKVExtra` does this: its corpus was built by `mkv_test.go` helpers.
pub fn generated_seeds(target: &str) -> Vec<Vec<u8>> {
    if target != "FuzzMKVExtra" {
        return Vec::new();
    }
    generated_mkv_extra()
}

// ---------------------------------------------------------------- MP4

fn check_mp4(data: &[u8]) -> Result<(), String> {
    use vod::media;
    // Never fails, and stays inside the file.
    vod::mp4::read_chapters(data.len() as i64, |off, dst| read_slice(data, off, dst));
    let opts = vod::mp4::ParseOptions {
        // 64k frame budget like the Go target: the worst case is a ~65k
        // iteration emit loop, not the 1M default.
        max_frame_count: 1 << 16,
        max_frames_size: 1 << 60,
        ..Default::default()
    };
    match vod::mp4::parse_file(data, opts) {
        Err(e) => {
            if e.is(&vod::mp4::ERR_BAD_DATA)
                || e.is(&vod::mp4::ERR_FRAGMENTED)
                || e.is(&media::ERR_PROTECTED)
                || e.is(&media::ERR_NOT_THIS_FORMAT)
            {
                Ok(())
            } else {
                Err(format!("undocumented MP4 error class: {e}"))
            }
        }
        Ok(tracks) => {
            if tracks.tracks.len() > media::MAX_TRACK_COUNT {
                return Err(format!(
                    "{} tracks exceed MAX_TRACK_COUNT",
                    tracks.tracks.len()
                ));
            }
            for track in &tracks.tracks {
                for (i, frame) in track.frames.iter().enumerate() {
                    if media::frame_size_exceeded(frame.size) {
                        return Err(format!(
                            "track {} frame {i} size {} exceeds MAX_FRAME_SIZE",
                            track.index, frame.size
                        ));
                    }
                }
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------- MKV

fn check_mkv(data: &[u8]) -> Result<(), String> {
    let params = vod::media::ParseParams {
        codecs_mask: u64::MAX,
        max_frame_count: vod::media::DEFAULT_MAX_FRAME_COUNT,
        ..Default::default()
    };
    match vod::mkv::parse_all_with_metadata(data, &params) {
        Err(e) => {
            if e.is(&vod::mkv::ERR_BAD_DATA)
                || e.is(&vod::mkv::ERR_BAD_REQUEST)
                || e.is(&vod::media::ERR_PROTECTED)
                || e.is(&vod::media::ERR_UNSUPPORTED_COMPRESSION)
                || e.is(&vod::ebml::ERR_BAD_DATA)
            {
                Ok(())
            } else {
                Err(format!("undocumented MKV error class: {e}"))
            }
        }
        Ok(parsed) => {
            let window_end = parsed
                .read_offset
                .checked_add(parsed.frame_window.len() as u64);
            for track in &parsed.tracks {
                for (i, frame) in track.frames.iter().enumerate() {
                    let end = frame.offset.checked_add(frame.size as u64);
                    if vod::media::frame_size_exceeded(frame.size) {
                        return Err(format!(
                            "track {} frame {i} size {} exceeds MAX_FRAME_SIZE",
                            track.index, frame.size
                        ));
                    }
                    match end {
                        Some(end) if end <= data.len() as u64 => {}
                        _ => {
                            return Err(format!(
                                "track {} frame {i} [{},+{}) escapes input of {}",
                                track.index,
                                frame.offset,
                                frame.size,
                                data.len()
                            ))
                        }
                    }
                    let inside_window = end.is_some_and(|end| {
                        frame.offset >= parsed.read_offset
                            && window_end.is_some_and(|window_end| end <= window_end)
                    });
                    if !inside_window {
                        return Err(format!(
                            "track {} frame {i} [{},+{}) escapes window [{},+{})",
                            track.index,
                            frame.offset,
                            frame.size,
                            parsed.read_offset,
                            parsed.frame_window.len()
                        ));
                    }
                }
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------- MKV extras

// `extras.rs` caps: 1000 attachments, 10000 chapters, SimpleTag nesting 8.
const EXTRA_MAX_ATTACHMENTS: usize = 1000;
const EXTRA_MAX_CHAPTERS: usize = 10_000;
const EXTRA_MAX_DEPTH: usize = 8;

/// Fills `dst` from `data` at `off`; false when `data` does not hold all of it.
fn read_slice(data: &[u8], off: i64, dst: &mut [u8]) -> bool {
    let bytes = usize::try_from(off)
        .ok()
        .and_then(|start| data.get(start..start.checked_add(dst.len())?));
    bytes.is_some_and(|bytes| {
        dst.copy_from_slice(bytes);
        true
    })
}

fn check_mkv_extra(data: &[u8]) -> Result<(), String> {
    let extra = vod::mkv::read_extra(data.len() as i64, |off, dst| read_slice(data, off, dst));
    if extra.attachments.len() > EXTRA_MAX_ATTACHMENTS {
        return Err(format!(
            "attachments = {}, over the cap",
            extra.attachments.len()
        ));
    }
    if extra.chapters.len() > EXTRA_MAX_CHAPTERS {
        return Err(format!("chapters = {}, over the cap", extra.chapters.len()));
    }
    for (i, a) in extra.attachments.iter().enumerate() {
        if a.index != i {
            return Err(format!("attachment {i} has Index {}", a.index));
        }
        // i64 arithmetic on purpose: the Go assertion adds the two signed
        // fields with wrapping overflow, so a negative or overflowing pair
        // must behave the same way here.
        let end = a.offset.wrapping_add(a.size_bytes);
        if a.size_bytes < 0 || a.offset < 0 || end > data.len() as i64 {
            return Err(format!(
                "attachment {i} payload [{},+{}) escapes the {}-byte file",
                a.offset,
                a.size_bytes,
                data.len()
            ));
        }
    }
    for tag in &extra.tags {
        check_simple_depth(&tag.items, 1)?;
    }
    Ok(())
}

fn check_simple_depth(items: &[vod::mkv::SimpleTag], depth: usize) -> Result<(), String> {
    if depth > EXTRA_MAX_DEPTH {
        return Err(format!("simple tags nest deeper than {EXTRA_MAX_DEPTH}"));
    }
    for item in items {
        check_simple_depth(&item.children, depth + 1)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- EBML

fn check_ebml(data: &[u8]) -> Result<(), String> {
    use vod::ebml::{Cursor, Spec};
    let n = Cell::new(0usize);
    let nr = &n;
    let mut specs = vec![
        Spec::uint(0x2AD7B1, |v| nr.set(nr.get().wrapping_add(v.uint as usize))),
        Spec::float(0x4489, |_| nr.set(nr.get() + 1)),
        Spec::string(0x86, |v| nr.set(nr.get() + v.str.len())),
        Spec::binary(0x63A2, |v| nr.set(nr.get() + v.str.len())),
        Spec::master(0xAE, vec![Spec::uint(0xD7, |_| nr.set(nr.get() + 1))]),
        Spec::custom(0xBB, |c, end| {
            nr.set(nr.get() + (end - c.pos));
            Ok(())
        }),
    ];
    let mut cursor = Cursor::over(data);
    if let Err(e) = cursor.parse_master(&mut specs) {
        if !e.is(&vod::ebml::ERR_BAD_DATA) {
            return Err(format!("undocumented EBML error class: {e}"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- ASS file
//
// Input framing: start_ms i64 LE (8 bytes), duration_ms i64 LE (8), codec
// private length u32 LE (4), codec private, then the event payload. Short
// inputs decode as zero/empty, which is what a fuzzer should explore anyway.

fn check_ass_file(data: &[u8]) -> Result<(), String> {
    let (start_ms, duration_ms, codec_private, payload) = decode_ms_dur_bytes(data);
    let blocks = [
        vod::subtitles::Block {
            start_ms,
            duration_ms,
            data: payload.to_vec(),
        },
        vod::subtitles::Block {
            start_ms: 0,
            duration_ms: 1000,
            data: payload.to_vec(),
        },
    ];
    let out = vod::subtitles::build_ass_file(codec_private, &blocks);
    let header = ass_header(codec_private);
    if !out.starts_with(&header) {
        return Err(format!(
            "output does not start with the header {:?}",
            String::from_utf8_lossy(&header)
        ));
    }
    let blank = std::str::from_utf8(codec_private).is_ok_and(|s| s.trim().is_empty());
    if blank && !out.starts_with(b"[Script Info]") {
        return Err("empty CodecPrivate: output does not start with [Script Info]".into());
    }
    for line in out[header.len()..].split(|&b| b == b'\n') {
        if line.is_empty() {
            continue;
        }
        let Some(body) = line.strip_prefix(b"Dialogue: ") else {
            return Err(format!(
                "event line lacks Dialogue prefix: {:?}",
                String::from_utf8_lossy(line)
            ));
        };
        let fields = body.split(|&b| b == b',').count();
        if fields < 10 {
            return Err(format!(
                "event has {fields} fields, want >= 10: {:?}",
                String::from_utf8_lossy(line)
            ));
        }
    }
    Ok(())
}

/// Go's `assHeader`: the default header when the CodecPrivate is empty or
/// whitespace, otherwise the bytes with trailing CR/LF stripped and one "\n".
fn ass_header(codec_private: &[u8]) -> Vec<u8> {
    if std::str::from_utf8(codec_private).is_ok_and(|s| s.trim().is_empty()) {
        return vod::subtitles::DEFAULT_ASS_HEADER.as_bytes().to_vec();
    }
    let end = codec_private
        .iter()
        .rposition(|&b| b != b'\r' && b != b'\n')
        .map_or(0, |i| i + 1);
    let mut header = codec_private[..end].to_vec();
    header.push(b'\n');
    header
}

// ---------------------------------------------------------------- converters
//
// Input framing: kind byte (data[0] % 3 selects SRT/ASS/WebVTT) then the blocks,
// with a 0x1e byte between two. The first has a duration and the others end at
// the next one.

fn check_converters(data: &[u8]) -> Result<(), String> {
    let kind = data.first().copied().unwrap_or(0);
    let payload = data.get(1..).unwrap_or(&[]);
    let mut blocks: Vec<_> = payload
        .split(|&b| b == 0x1e)
        .enumerate()
        .map(|(i, data)| vod::subtitles::Block {
            start_ms: i as i64 * 1000,
            duration_ms: if i == 0 { 1000 } else { 0 },
            data: data.to_vec(),
        })
        .collect();
    if blocks.len() == 1 {
        blocks.push(vod::subtitles::Block {
            start_ms: 2000,
            duration_ms: 0,
            data: payload.to_vec(),
        });
    }
    let doc = match kind % 3 {
        0 => vod::subtitles::from_srt_blocks(&blocks),
        1 => vod::subtitles::from_ass_blocks(&blocks),
        _ => vod::subtitles::from_webvtt_blocks(&blocks),
    };
    // Serving must not panic on whatever came out either.
    let _ = vod::subtitles::segment_body(&doc, 0, 4000);
    Ok(())
}

// ---------------------------------------------------------------- WebVTT

fn check_webvtt(data: &[u8]) -> Result<(), String> {
    let Ok(doc) = vod::subtitles::parse(data) else {
        return Ok(());
    };
    let _ = vod::subtitles::new_track(&doc, data.len());
    for start in [0, doc.duration_ms.saturating_sub(4000)] {
        let body = vod::subtitles::segment_body(&doc, start, start + 4000);
        // The text of the cues can be 16 times the file (`MAX_CUE_COPIES`).
        let limit = 18 * data.len() + 64 * (doc.cues.len() + 1);
        if body.len() > limit {
            return Err(format!("{} bytes from {}", body.len(), data.len()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- PGS
//
// Input framing: start_ms i64 LE (8 bytes) then the Matroska display-set
// segments. The Go target fuzzes `(ms int64, data []byte)`; i64 LE is a
// lossless fixed-width encoding of the same pair.

fn check_pgs_file(data: &[u8]) -> Result<(), String> {
    let start_ms = data
        .get(..8)
        .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
        .unwrap_or(0);
    let payload = data.get(8..).unwrap_or(&[]);
    let out = vod::subtitles::build_pgs_file(&[vod::subtitles::Block {
        start_ms,
        duration_ms: 0,
        data: payload.to_vec(),
    }]);
    let want_pts = if start_ms > 0 {
        if start_ms > u32::MAX as i64 / 90 {
            u32::MAX
        } else {
            (start_ms * 90) as u32
        }
    } else {
        0
    };
    let mut consumed = 0usize;
    let mut rest = out.as_slice();
    while !rest.is_empty() {
        if rest.len() < 13 {
            return Err(format!("truncated header at {}", out.len() - rest.len()));
        }
        if &rest[..2] != b"PG" {
            return Err(format!("bad magic at {}", out.len() - rest.len()));
        }
        let pts = u32::from_be_bytes(rest[2..6].try_into().unwrap());
        if pts != want_pts {
            return Err(format!("PTS = {pts}, want {want_pts}"));
        }
        let dts = u32::from_be_bytes(rest[6..10].try_into().unwrap());
        if dts != 0 {
            return Err(format!("DTS = {dts}, want 0"));
        }
        let size = u16::from_be_bytes(rest[11..13].try_into().unwrap()) as usize;
        if 13 + size > rest.len() {
            return Err(format!("payload overruns at {}", out.len() - rest.len()));
        }
        consumed += 3 + size;
        rest = &rest[13 + size..];
    }
    // Only whole segments are emitted, so the consumed segment bytes can
    // never exceed the block.
    if consumed > payload.len() {
        return Err(format!(
            "consumed {consumed} bytes of a {}-byte block",
            payload.len()
        ));
    }
    Ok(())
}

/// Decode the ASS framing (see `check_ass_file`). Missing bytes are zero.
fn decode_ms_dur_bytes(data: &[u8]) -> (i64, i64, &[u8], &[u8]) {
    let start_ms = data
        .get(..8)
        .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
        .unwrap_or(0);
    let duration_ms = data
        .get(8..16)
        .map(|b| i64::from_le_bytes(b.try_into().unwrap()))
        .unwrap_or(0);
    let cp_len = data
        .get(16..20)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .unwrap_or(0);
    let rest = data.get(20..).unwrap_or(&[]);
    let cp_len = cp_len.min(rest.len());
    let (codec_private, payload) = rest.split_at(cp_len);
    (start_ms, duration_ms, codec_private, payload)
}

// ---------------------------------------------------------------- MKVExtra seeds

// Byte-for-byte ports of the Go helpers `el`/`u`/`cat`/`simple`/`tags`/
// `chapters`/`attachments`/`file` from `internal/mkv/extras_test.go` and
// `internal/mkv/probe_fields_test.go`. The Go fuzz seeds for `FuzzMKVExtra`
// were built by these helpers in `extras_fuzz_test.go` and never checked in,
// so rebuilding them from the same constructors is the only way to carry the
// exact bytes; `generated_seeds` is what the smoke driver runs, and the test
// below proves the checked-in `seeds/FuzzMKVExtra/` copies agree.

/// Go's `testEBMLID`: the id's minimal big-endian bytes.
fn ebml_id(id: u32) -> Vec<u8> {
    let bytes = id.to_be_bytes();
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(3);
    bytes[first..].to_vec()
}

/// Go's `testEBMLUint`: the shortest big-endian payload, `0x00` for zero.
fn ebml_uint(v: u64) -> Vec<u8> {
    if v == 0 {
        return vec![0];
    }
    let bytes = v.to_be_bytes();
    let first = bytes.iter().position(|&b| b != 0).unwrap_or(7);
    bytes[first..].to_vec()
}

fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
    parts.concat()
}

/// Go's `sizedEBML`: the element's size VInt is the shortest that holds the
/// payload.
fn sized_ebml(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = ebml_id(id);
    let n = payload.len() as u64;
    let mut w = 1;
    while w < 8 && n >= (1u64 << (7 * w)) - 1 {
        w += 1;
    }
    let size = n | 1u64 << (7 * w);
    for i in (0..w).rev() {
        out.push((size >> (8 * i)) as u8);
    }
    out.extend_from_slice(payload);
    out
}

/// Go's `testUint`.
fn test_uint(id: u32, v: u64) -> Vec<u8> {
    sized_ebml(id, &ebml_uint(v))
}

/// Go's `fixed4`: a four-byte big-endian SeekPosition, so the SeekHead's size
/// does not depend on the offsets.
fn fixed4(v: u64) -> Vec<u8> {
    v.to_be_bytes()[4..].to_vec()
}

/// Go's `mkvBytes`: an EBML header plus a sized Segment around `children`.
fn mkv_bytes(children: &[Vec<u8>]) -> Vec<u8> {
    use vod::mkv::*;
    let header = sized_ebml(IDEBML, &sized_ebml(0x4282, b"matroska"));
    cat(&[header, sized_ebml(ID_SEGMENT, &cat(children))])
}

/// Go's `testInfo`: one Info section with a timescale, title, muxing app and
/// writing app.
fn test_info() -> Vec<u8> {
    use vod::mkv::*;
    sized_ebml(
        ID_INFO,
        &cat(&[
            test_uint(0x2AD7B1, 1_000_000),
            sized_ebml(ID_TITLE, b"Feature title"),
            sized_ebml(ID_MUXING_APP, b"mux"),
            sized_ebml(ID_WRITING_APP, b"write"),
        ]),
    )
}

/// Go's `testTracks`: one video and one audio track.
fn test_tracks() -> Vec<u8> {
    use vod::mkv::*;
    let video = sized_ebml(
        ID_TRACK_ENTRY,
        &cat(&[
            test_uint(ID_TRACK_NUMBER, 1),
            test_uint(ID_TRACK_UID, 0x1111),
            test_uint(ID_TRACK_TYPE, TRACK_TYPE_VIDEO as u64),
        ]),
    );
    let audio = sized_ebml(
        ID_TRACK_ENTRY,
        &cat(&[
            test_uint(ID_TRACK_NUMBER, 2),
            test_uint(ID_TRACK_UID, 0x2222),
            test_uint(ID_TRACK_TYPE, TRACK_TYPE_AUDIO as u64),
        ]),
    );
    sized_ebml(ID_TRACKS, &cat(&[video, audio]))
}

/// Go's `testCluster`: a Cluster holding one timecode.
fn test_cluster() -> Vec<u8> {
    use vod::mkv::*;
    sized_ebml(ID_CLUSTER, &test_uint(ID_CLUSTER_TIMECODE, 0))
}

/// Go's `simpleTag`: one SimpleTag holding a name, a value and nested children.
fn simple_tag(name: &[u8], value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    use vod::mkv::*;
    let mut parts = vec![
        sized_ebml(ID_TAG_NAME, name),
        sized_ebml(ID_TAG_STRING, value),
    ];
    parts.extend_from_slice(children);
    sized_ebml(ID_SIMPLE_TAG, &cat(&parts))
}

/// Go's `testTags`: a global ARTIST tag and a per-audio-track COMMENT with one
/// nested SimpleTag.
fn test_tags() -> Vec<u8> {
    use vod::mkv::*;
    let global = sized_ebml(
        ID_TAG,
        &cat(&[
            sized_ebml(ID_TARGETS, &[]),
            simple_tag(b"ARTIST", b"vod corpus", &[]),
        ]),
    );
    let audio = sized_ebml(
        ID_TAG,
        &cat(&[
            sized_ebml(
                ID_TARGETS,
                &sized_ebml(ID_TAG_TRACK_UID, &ebml_uint(0x2222)),
            ),
            simple_tag(
                b"COMMENT",
                b"per-stream",
                &[simple_tag(
                    b"PARENT",
                    b"p",
                    &[simple_tag(b"CHILD", b"c", &[])],
                )],
            ),
        ]),
    );
    sized_ebml(ID_TAGS, &cat(&[global, audio]))
}

/// Go's `testChapters`: two editions, the first with a child and a second
/// (ignored) display, the second hidden.
fn test_chapters() -> Vec<u8> {
    use vod::mkv::*;
    let child = sized_ebml(
        ID_CHAPTER_ATOM,
        &cat(&[
            test_uint(ID_CHAPTER_UID, 2),
            test_uint(ID_CHAPTER_START, 1_000_000_000),
            test_uint(ID_CHAPTER_END, 2_000_000_000),
            sized_ebml(ID_CHAPTER_DISPLAY, &sized_ebml(ID_CHAP_STRING, b"Sub")),
        ]),
    );
    let first = sized_ebml(
        ID_CHAPTER_ATOM,
        &cat(&[
            test_uint(ID_CHAPTER_UID, 1),
            test_uint(ID_CHAPTER_START, 0),
            test_uint(ID_CHAPTER_END, 5_000_000_000),
            sized_ebml(
                ID_CHAPTER_DISPLAY,
                &cat(&[
                    sized_ebml(ID_CHAP_STRING, b"Intro"),
                    sized_ebml(ID_CHAP_LANGUAGE, b"eng"),
                ]),
            ),
            sized_ebml(
                ID_CHAPTER_DISPLAY,
                &sized_ebml(ID_CHAP_STRING, b"ignored second display"),
            ),
            child,
        ]),
    );
    let edition1 = sized_ebml(ID_EDITION_ENTRY, &first);
    let hidden = sized_ebml(
        ID_CHAPTER_ATOM,
        &cat(&[
            test_uint(ID_CHAPTER_UID, 3),
            test_uint(ID_CHAPTER_START, 6_000_000_000),
            test_uint(ID_CHAPTER_END, 7_000_000_000),
            test_uint(ID_CHAPTER_HIDDEN, 1),
            sized_ebml(ID_CHAPTER_DISPLAY, &sized_ebml(ID_CHAP_STRING, b"Other")),
        ]),
    );
    let edition2 = sized_ebml(ID_EDITION_ENTRY, &hidden);
    sized_ebml(ID_CHAPTERS, &cat(&[edition1, edition2]))
}

/// Go's `attachedFile`: one AttachedFile with the four fixed children and an
/// optional description.
fn attached_file(name: &[u8], mime: &[u8], desc: &[u8], data: &[u8]) -> Vec<u8> {
    use vod::mkv::*;
    let mut parts = vec![
        sized_ebml(ID_FILE_NAME, name),
        sized_ebml(ID_FILE_MEDIA_TYPE, mime),
        sized_ebml(ID_FILE_DATA, data),
        test_uint(0x46AE, 7),
    ];
    if !desc.is_empty() {
        parts.push(sized_ebml(ID_FILE_DESCRIPTION, desc));
    }
    sized_ebml(ID_ATTACHED_FILE, &cat(&parts))
}

/// Go's `testAttachments`: a described cover image and a bare font.
fn test_attachments() -> Vec<u8> {
    use vod::mkv::*;
    sized_ebml(
        ID_ATTACHMENTS,
        &cat(&[
            attached_file(b"cover.jpg", b"image/jpeg", b"front", &vec![0u8; 225]),
            attached_file(b"tiny.ttf", b"font/ttf", b"", &vec![0u8; 1024]),
        ]),
    )
}

/// Which optional sections the SeekHead names (Go's `richParts.seek`).
#[derive(Clone, Copy, Default)]
struct RichSeek {
    tags: bool,
    chapters: bool,
    attachments: bool,
}

/// Go's `richChildren`: SeekHead, Info, Tracks, Cluster, Chapters, Tags and
/// Attachments, in that order, with segment-relative SeekPositions.
fn rich_children(seek: RichSeek, no_seek_head: bool) -> Vec<u8> {
    use vod::mkv::*;
    let sections: [(u32, Vec<u8>); 6] = [
        (ID_INFO, test_info()),
        (ID_TRACKS, test_tracks()),
        (ID_CLUSTER, test_cluster()),
        (ID_CHAPTERS, test_chapters()),
        (ID_TAGS, test_tags()),
        (ID_ATTACHMENTS, test_attachments()),
    ];
    let seekhead = |offsets: &[u64; 6]| -> Vec<u8> {
        if no_seek_head {
            return Vec::new();
        }
        let mut entries = Vec::new();
        for (index, (id, _)) in sections.iter().enumerate() {
            if *id == ID_CLUSTER {
                continue;
            }
            let optional = *id == ID_CHAPTERS || *id == ID_TAGS || *id == ID_ATTACHMENTS;
            let wanted = match *id {
                ID_CHAPTERS => seek.chapters,
                ID_TAGS => seek.tags,
                ID_ATTACHMENTS => seek.attachments,
                _ => true,
            };
            if optional && !wanted {
                continue;
            }
            entries.push(sized_ebml(
                ID_SEEK_ENTRY,
                &cat(&[
                    test_uint(ID_SEEK_ID, u64::from(*id)),
                    sized_ebml(ID_SEEK_POSITION, &fixed4(offsets[index])),
                ]),
            ));
        }
        sized_ebml(ID_SEEK_HEAD, &cat(&entries))
    };
    // Pass one measures the SeekHead: its size does not depend on the values.
    let head = seekhead(&[0; 6]);
    let mut offsets = [0u64; 6];
    let mut offset = head.len() as u64;
    for (index, (_, body)) in sections.iter().enumerate() {
        offsets[index] = offset;
        offset += body.len() as u64;
    }
    let mut out = seekhead(&offsets);
    for (_, body) in &sections {
        out.extend_from_slice(body);
    }
    out
}

/// Go's `richFile`: richChildren in a sized Segment.
fn rich_file(seek: RichSeek, no_seek_head: bool) -> Vec<u8> {
    mkv_bytes(&[rich_children(seek, no_seek_head)])
}

fn generated_mkv_extra() -> Vec<Vec<u8>> {
    let all = RichSeek {
        tags: true,
        chapters: true,
        attachments: true,
    };
    let full = rich_file(all, false);
    let no_seek = rich_file(RichSeek::default(), false);
    let half = full[..full.len() / 2].to_vec();
    vec![full, no_seek, half]
}

#[cfg(test)]
mod tests {
    /// The three `f.Add` seeds Go built in test code must be exactly the
    /// checked-in seed files, so libFuzzer and the smoke driver explore the
    /// same corpus.
    #[test]
    fn mkv_extra_generated_seeds_match_the_checked_in_files() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("seeds")
            .join("FuzzMKVExtra");
        let mut paths: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        paths.sort();
        let generated = super::generated_mkv_extra();
        let files: Vec<Vec<u8>> = paths
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect();
        assert_eq!(files, generated);

        // The bytes are not just any file with these sections: they are the
        // fixture Go's `checkRichExtra` asserts over. Pin what the extras
        // reader finds, so a shift in the generator cannot silently turn the
        // seeds into an unrelated (still parseable) file.
        let full = files.first().expect("the full seed");
        let extra = vod::mkv::read_extra(full.len() as i64, |off, dst| {
            let len = dst.len();
            let Ok(start) = usize::try_from(off) else {
                return false;
            };
            let Some(end) = start.checked_add(len) else {
                return false;
            };
            if end > full.len() {
                return false;
            }
            dst.copy_from_slice(&full[start..end]);
            true
        });
        assert_eq!(extra.title, "Feature title");
        assert_eq!(extra.muxing_app, "mux");
        assert_eq!(extra.writing_app, "write");
        assert_eq!(extra.tags.len(), 2);
        assert_eq!(extra.tags[0].track_number, 0);
        assert_eq!(extra.tags[0].items[0].name, "ARTIST");
        assert_eq!(extra.tags[0].items[0].value, "vod corpus");
        assert_eq!(extra.tags[1].track_number, 2);
        assert_eq!(extra.tags[1].items[0].name, "COMMENT");
        assert_eq!(extra.tags[1].items[0].children[0].name, "PARENT");
        assert_eq!(extra.tags[1].items[0].children[0].children[0].name, "CHILD");
        assert_eq!(extra.chapters.len(), 2);
        assert_eq!(extra.chapters[0].title, "Intro");
        assert_eq!(extra.chapters[0].language, "eng");
        assert_eq!(
            (extra.chapters[0].start_ms, extra.chapters[0].end_ms),
            (0, 5000)
        );
        assert_eq!(extra.chapters[0].children[0].title, "Sub");
        assert_eq!(extra.chapters[1].title, "Other");
        assert!(extra.chapters[1].hidden);
        assert_eq!(extra.attachments.len(), 2);
        assert_eq!(extra.attachments[0].name, "cover.jpg");
        assert_eq!(extra.attachments[0].mime_type, "image/jpeg");
        assert_eq!(extra.attachments[0].description, "front");
        assert_eq!(extra.attachments[0].size_bytes, 225);
        assert_eq!(extra.attachments[1].name, "tiny.ttf");
        assert_eq!(extra.attachments[1].size_bytes, 1024);
    }
}
