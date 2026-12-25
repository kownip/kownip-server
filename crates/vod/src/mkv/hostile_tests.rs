//! Files with numbers that no muxer writes.
use super::{build::*, extras::read_extra, reader::SourceTags, repack::*, *};
use crate::{error::Error, media};

fn parse(file: &File) -> Result<Vec<media::Track>, Error> {
    parse_bytes(&file.bytes())
}
fn parse_bytes(data: &[u8]) -> Result<Vec<media::Track>, Error> {
    parse_all(
        data,
        &media::ParseParams {
            codecs_mask: u64::MAX,
            ..Default::default()
        },
    )
}
/// One AAC track with a 4-byte key frame at each (cluster time, relative time).
fn audio(times: &[(u64, i16)]) -> File {
    let clusters = times
        .iter()
        .map(|&(time, rel)| cluster(time, &[block(1, rel, 0x80, b"data")]));
    File {
        scale: MS,
        tracks: aac(1),
        clusters: clusters.collect::<Vec<_>>().concat(),
        ..Default::default()
    }
}
fn refused(file: &File) {
    let e = parse(file).unwrap_err();
    assert!(
        e.is(&ERR_BAD_DATA) || e.is(&crate::ebml::ERR_BAD_DATA),
        "{e}"
    );
}

#[test]
fn block_times() {
    let last = u32::MAX as u64;
    let tracks = parse(&audio(&[(last - 20, 0), (last, 0)])).unwrap();
    assert_eq!(tracks[0].first_frame_time_offset, last - 20);
    assert_eq!(tracks[0].frames[0].duration, 20);
    for time in [last + 1, i64::MAX as u64, u64::MAX] {
        refused(&audio(&[(0, 0), (time, 0)]));
    }
    refused(&audio(&[(0, -1)]));
}

/// The blocks run backwards, and the last one in time is not the last stored.
#[test]
fn backwards_times() {
    let tracks = parse(&audio(&[(1000, 0), (500, 0), (0, 0)])).unwrap();
    let t = &tracks[0];
    let durations: Vec<_> = t.frames.iter().map(|f| f.duration).collect();
    assert_eq!(durations, [500, 500, 500]);
    assert_eq!(t.total_frames_duration, 1500);
}

/// A tick is 1 ns, so a duration of 32 bits ends at 4.3 s.
#[test]
fn durations_past_32_bits() {
    let mut file = audio(&[(0, 0), (5_000_000_000, 0), (5_000_000_100, 0)]);
    file.scale = 1;
    let t = &parse(&file).unwrap()[0];
    assert_eq!(t.frames[0].duration, u32::MAX);
    let sum: u64 = t.frames.iter().map(|f| f.duration as u64).sum();
    assert_eq!(t.total_frames_duration, sum);
}

#[test]
fn durations_of_the_info() {
    for duration in [f64::NAN, -5.0, 0.0] {
        let mut file = audio(&[(0, 0), (20, 0), (40, 0)]);
        file.duration = duration;
        assert_eq!(parse(&file).unwrap()[0].media_info.duration, 60);
    }
    for duration in [f64::INFINITY, 1e30] {
        let mut file = audio(&[(0, 0)]);
        file.duration = duration;
        refused(&file);
    }
}

#[test]
fn track_numbers_of_any_size() {
    let mut file = audio(&[(0, 0), (20, 0)]);
    // Its low 32 bits are the number of the real track.
    file.tracks = [aac(1 << 32 | 1), aac(1)].concat();
    let tracks = parse(&file).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].frames.len(), 2);

    let long = uint_element(ID_TRACK_DEFAULT_DURATION, u64::MAX);
    let private = element(ID_TRACK_CODEC_PRIVATE, &[0x11, 0x90]);
    let channels = element(ID_TRACK_AUDIO, &uint_element(ID_AUDIO_CHANNELS, 65537));
    let extra = [long, private, channels].concat();
    file.tracks = track(1, TRACK_TYPE_AUDIO, b"A_AAC", &extra);
    file.scale = 1;
    let tracks = parse(&file).unwrap();
    assert_eq!(tracks[0].frames[1].duration, u32::MAX);
    assert_eq!(tracks[0].media_info.audio.as_ref().unwrap().channels, 2);

    let size = [
        uint_element(ID_VIDEO_PIXEL_WIDTH, 65536 + 640),
        uint_element(ID_VIDEO_PIXEL_HEIGHT, 360),
    ];
    let extra = [
        uint_element(ID_TRACK_DEFAULT_DURATION, 40 * MS),
        element(ID_TRACK_VIDEO, &size.concat()),
    ];
    file.tracks = track(1, TRACK_TYPE_VIDEO, b"V_VP9", &extra.concat());
    file.scale = MS;
    refused(&file);
}

/// A release with a video, an audio and a subtitle track for each of many languages
/// opens, with all of its tracks.
#[test]
fn a_film_with_a_hundred_tracks() {
    let subtitles = |n: u64| (2..=n).map(|i| track(i, TRACK_TYPE_SUBTITLE, b"S_TEXT/UTF8", &[]));
    let mut file = audio(&[(0, 0), (20, 0)]);
    file.tracks = std::iter::once(aac(1))
        .chain(subtitles(100))
        .collect::<Vec<_>>()
        .concat();
    let tracks = parse(&file).unwrap();
    assert_eq!(tracks.len(), 100);
    assert_eq!(tracks[99].index, 98, "the 99th subtitle track");

    // A hostile file is still refused before it makes vod keep much.
    file.tracks = subtitles(media::MAX_TRACK_COUNT as u64 + 2)
        .collect::<Vec<_>>()
        .concat();
    refused(&file);
}

#[test]
fn tiny_elements_do_not_grow() {
    let mut file = audio(&[(0, 0)]);
    file.tracks = [aac(1), [0xae, 0x80].repeat(1 << 20)].concat();
    refused(&file);
    // Empty cue positions are 2 bytes each, and are no cues.
    let positions = element(ID_CUE_POINT, &[0xb7, 0x80].repeat(1 << 20));
    assert!(reader::parse_cues(&positions).unwrap().is_empty());
}

#[test]
fn cue_positions() {
    let mut file = audio(&[(0, 0), (1000, 0), (2000, 0)]);
    file.duration = 3000.0;
    let at = file.clusters_at();
    file.cues = [cue(1, 0, at, 0), cue(1, 1000, at + 40, 0)].concat();
    assert_eq!(parse(&file).unwrap()[0].frames.len(), 3);

    for (start, relative) in [(u64::MAX - 1, 0), (at, u64::MAX)] {
        file.cues = [cue(1, 0, start, 0), cue(1, 3000, u64::MAX, relative)].concat();
        refused(&file);
    }
    refused_bytes(&file.bytes_with_cues_at(u64::MAX));
}
fn refused_bytes(data: &[u8]) {
    let e = parse_bytes(data).unwrap_err();
    assert!(e.is(&ERR_BAD_DATA), "{e}");
    // The probe reads the same SeekHead.
    read_extra(data.len() as i64, |off, b| {
        let off = off as usize;
        data.get(off..off + b.len())
            .map(|d| b.copy_from_slice(d))
            .is_some()
    });
}

/// The data, and how many bytes of it were read.
struct Slice<'a>(&'a [u8], usize);
impl WindowReader for Slice<'_> {
    fn read_window(&mut self, dst: &mut [u8], off: u64) -> Result<usize, Error> {
        let rest = &self.0[(off as usize).min(self.0.len())..];
        let n = dst.len().min(rest.len());
        dst[..n].copy_from_slice(&rest[..n]);
        self.1 += n;
        Ok(n)
    }
}

fn subtitles(data: &[u8]) -> (Result<(Vec<media::Track>, SubtitleSource), Error>, usize) {
    let layout = get_file_layout(data).unwrap();
    let parts = frames::metadata_parts(data, &layout, u64::MAX).unwrap();
    let params = media::ParseParams {
        codecs_mask: u64::MAX,
        ..Default::default()
    };
    let mut md = reader::parse_metadata(&params, &parts, &SourceTags::default()).unwrap();
    md.layout = layout;
    let base = MkvBaseMetadata {
        inner: std::sync::Mutex::new(md),
    };
    let mut reader = Slice(data, 0);
    let got = Demuxer.read_subtitle_blocks(&base, &mut reader, data.len() as u64);
    (got, reader.1)
}

/// A cued subtitle block: wrong positions and times fall back to the walk.
#[test]
fn cued_subtitles() {
    let mut file = File {
        scale: MS,
        duration: 1000.0,
        tracks: [aac(1), srt(2)].concat(),
        clusters: cluster(0, &[block(1, 0, 0x80, b"a"), block(2, 5, 0, b"text")]),
        ..Default::default()
    };
    let at = file.clusters_at();
    // After the Timestamp (17 bytes) and the first block (14).
    for (cluster_pos, relative, time, source) in [
        (at, 31, 5, SubtitleSource::Cues),
        (at, 31, u64::MAX, SubtitleSource::Walk),
        (u64::MAX, 31, 5, SubtitleSource::Walk),
        (at, u64::MAX, 5, SubtitleSource::Walk),
    ] {
        file.cues = [cue(1, 0, at, 17), cue(2, time, cluster_pos, relative)].concat();
        let data = file.bytes();
        let (got, _) = subtitles(&data);
        if let Ok((tracks, from)) = got {
            assert_eq!(from, source, "{cluster_pos} {relative} {time}");
            assert_eq!(tracks[1].subtitle_blocks.len(), 1);
        } else {
            // The walk plans its range from the same cues.
            assert_eq!(cluster_pos.max(relative), u64::MAX);
        }
    }
}

/// A block as large as the file: its bytes are not read.
#[test]
fn a_block_over_the_read_limit() {
    struct Sparse<'a>(&'a [u8], usize);
    impl WindowReader for Sparse<'_> {
        fn read_window(&mut self, dst: &mut [u8], off: u64) -> Result<usize, Error> {
            self.1 = self.1.max(dst.len());
            dst.fill(0);
            Slice(self.0, 0).read_window(dst, off)?;
            Ok(dst.len())
        }
    }
    let mut file = audio(&[(0, 0)]);
    file.duration = 1000.0;
    let data = file.bytes();
    let layout = get_file_layout(&data).unwrap();
    let parts = frames::metadata_parts(&data, &layout, u64::MAX).unwrap();
    let params = media::ParseParams {
        codecs_mask: u64::MAX,
        ..Default::default()
    };
    let mut md = reader::parse_metadata(&params, &parts, &SourceTags::default()).unwrap();
    let mut head = ID_CLUSTER.to_be_bytes().to_vec();
    head.extend((1u64 << 56 | 1 << 50).to_be_bytes());
    head.push(ID_SIMPLE_BLOCK as u8);
    head.extend((1u64 << 56 | 1 << 49).to_be_bytes());
    let mut r = Sparse(&head, 0);
    let e =
        window_stream::parse_frame_window_stream(&mut md, &mut r, 0, 1 << 52, 4096).unwrap_err();
    assert!(e.is(&ERR_BAD_DATA), "{e}");
    assert_eq!(r.1, 4096);
}

/// One key frame and 700 more: a long GOP (a screen recording) is no error.
#[test]
fn a_long_gop_is_read_whole() {
    let blocks: Vec<_> = (0..701)
        .map(|i| block(1, i, if i == 0 { 0x80 } else { 0 }, b"f"))
        .collect();
    let file = File {
        scale: MS,
        duration: 701.0,
        tracks: aac(1),
        clusters: cluster(0, &blocks),
        ..Default::default()
    };
    let params = media::ParseParams {
        codecs_mask: u64::MAX,
        max_frame_count: u32::MAX,
        ..Default::default()
    };
    let md = frames::parse_all_impl(&file.bytes(), &params, &SourceTags::default()).unwrap();
    assert_eq!(md.tracks[0].frames.len(), 701);
}

/// A track that is not the first has a key frame and another frame before the
/// first track's key frame: both are kept.
#[test]
fn a_gop_of_the_second_track_before_the_first_key_frame() {
    let file = File {
        scale: MS,
        duration: 20.0,
        tracks: [aac(1), aac(2)].concat(),
        clusters: cluster(
            0,
            &[
                block(2, 0, 0x80, b"k"),
                block(2, 1, 0, b"n"),
                block(1, 5, 0x80, b"a"),
                block(2, 6, 0x80, b"k"),
                block(1, 10, 0x80, b"a"),
            ],
        ),
        ..Default::default()
    };
    let params = media::ParseParams {
        codecs_mask: u64::MAX,
        max_frame_count: u32::MAX,
        ..Default::default()
    };
    let md = frames::parse_all_impl(&file.bytes(), &params, &SourceTags::default()).unwrap();
    let durations: Vec<_> = md.tracks[1].frames.iter().map(|f| f.duration).collect();
    assert_eq!(durations.len(), 3);
    assert_eq!(&durations[..2], [1, 5]);
}
