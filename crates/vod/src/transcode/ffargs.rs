//! Construction of ffmpeg arguments for transcoding.
use sha2::{Digest, Sha256};

use super::spec::{self, AudioSpec, Spec};

mod detect;
mod pace;
mod profile;
mod tonemap;
pub use detect::*;
pub use pace::*;
pub use profile::*;
pub use tonemap::*;

/// How a conversion of a transport stream seeks. ffmpeg starts such a file at
/// the first key frame after the position it is given, so all pictures between
/// that position and the key frame are lost. It is therefore sent to a place
/// before the key frame, and the filters cut what comes before the start.
///
/// The filters see the time stamps of the file (`-copyts`). ffmpeg's own shift
/// to 0 depends on which streams are mapped, and is wrong when the first one to
/// start is not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TsSeek {
    /// The time of the source's 0 in the time stamps of the file, in ms.
    pub zero_ms: u64,
    /// When the key frames of the video are presented, in ms from the source's
    /// 0. `None` for a conversion without video.
    pub keys: Option<std::sync::Arc<[u32]>>,
}

/// The way from the position to the key frame: the streams of one time are up to
/// a second apart in the file.
const TS_LEAD_MS: u64 = 1000;

impl TsSeek {
    /// The arguments before the input for an output that starts at `at_ms` in the
    /// source.
    fn input_args(&self, at_ms: u64) -> [String; 6] {
        let key = match &self.keys {
            Some(keys) => {
                let after = keys.partition_point(|&key| u64::from(key) <= at_ms);
                after.checked_sub(1).map_or(0, |i| u64::from(keys[i]))
            }
            None => at_ms,
        };
        let from = secs((self.zero_ms + key).saturating_sub(TS_LEAD_MS));
        let args = ["-copyts", "-noaccurate_seek", "-seek_timestamp", "1", "-ss"];
        let [a, b, c, d, e] = args.map(String::from);
        [a, b, c, d, e, from]
    }

    /// The filters that make `at_ms` the time 0, for a picture or (`a`) sound.
    fn cut(&self, kind: &str, at_ms: u64) -> String {
        let at = secs(self.zero_ms + at_ms);
        format!("{kind}trim=start={at},{kind}setpts=PTS-{at}/TB")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Job {
    pub ffmpeg: String,
    pub input_url: String,
    pub start_segment: i64,
    /// Where the presentation starts in the source, in ms: the first video
    /// frame. Input seeking begins here, so output time 0 is that frame.
    pub source_start_ms: u64,
    /// Where the first video frame is presented in the output, in ms: where
    /// the remux presents it, for an fMP4 output, so that renditions of both
    /// kinds play together.
    pub served_start_ms: u64,
    /// The source's edit list cuts a track. ffmpeg then skips the edit's
    /// media_time of audio after every seek (the AAC decoder applies the
    /// demuxer's start skip to the first packet it reads), so the decoder is
    /// told to leave the skip to the output's own trimming.
    pub source_cut: bool,
    /// How to seek in a transport stream; `None` for the other containers.
    pub ts_seek: Option<TsSeek>,
    pub segment_ms: u64,
    pub video_pos: i64,
    pub audio_pos: i64,
    pub burn_pos: i64,
    pub src_width: i64,
    pub src_height: i64,
    pub spec: Spec,
    pub preset: String,
    pub threads: i64,
    pub output_base: String,
    pub fmp4: bool,
    pub encoder: Profile,
    pub tone_map: String,
}

/// The mp4 muxer options of every fMP4 transcode (`-hls_segment_options`).
///
/// `use_editlist=0`: every run of a stream must write the same init (the
/// session pins the first one and refuses a run whose init differs). The
/// muxer writes an edit list for a track only when that track has a sample
/// before the init is written, and the list is always the identity (one
/// entry, media time 0): timing is in each fragment's tfdt. So a run that
/// starts where one track has nothing left (audio that ends before the last
/// video segment) wrote an init without it, and every other run of the stream
/// then failed with "init differs from the pinned one".
const FMP4_SEGMENT_OPTIONS: &str = "movflags=+frag_discont+negative_cts_offsets:use_editlist=0";
/// Keeps the version of ffmpeg out of the init, where it stands twice as text.
/// An ffmpeg that is updated while the server runs then writes the same init,
/// and a stream that began before the update goes on. It is an option of the
/// muxer: the encoders do not see it.
const FMP4_WITHOUT_VERSION: [&str; 2] = ["-fflags", "+bitexact"];

/// The AAC encoder's first packet holds no sound and comes one frame before
/// the start. Where that is before zero, the muxer moves the whole run later to
/// fit it in, off the clock of the stream's other runs and renditions. So that
/// packet is dropped from an fMP4 output that starts within a frame of zero.
const DROP_BEFORE_START: [&str; 2] = ["-bsf:a", "noise=drop=lt(pts\\,0)"];
/// One AAC frame at the lowest rate a film has, in ms.
const AAC_FRAME_MS: u64 = 64;

/// Cuts the last line or column of a picture with an odd size, which no encoder
/// takes in 4:2:0. The size is the one ffmpeg hands over, which can differ from
/// the one the file states: ffmpeg turns a picture and cuts its borders.
const CUT_TO_EVEN: &str = "crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0";

fn add(argv: &mut Vec<String>, args: &[&str]) {
    argv.extend(args.iter().map(|s| (*s).to_owned()));
}

pub fn build(j: &Job) -> Vec<String> {
    let mut j = j.clone();
    let mut argv = Vec::new();
    add(
        &mut argv,
        &[
            &j.ffmpeg,
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
        ],
    );
    if j.threads > 0 {
        add(&mut argv, &["-threads", &j.threads.to_string()]);
    }
    if j.burn_pos >= 0 {
        j.encoder.full = false;
    }
    argv.extend(j.encoder.init_args());
    argv.extend(tone_map_init(&j.tone_map));
    let start_ms = (j.start_segment as u64).wrapping_mul(j.segment_ms);
    let source_ms = start_ms.wrapping_add(j.source_start_ms);
    if let Some(seek) = &j.ts_seek {
        argv.extend(seek.input_args(source_ms));
    } else if j.start_segment > 0 || j.source_start_ms > 0 {
        if j.source_cut {
            add(&mut argv, &["-flags2", "+skip_manual"]);
        }
        add(&mut argv, &["-ss", &secs(source_ms)]);
    }
    add(
        &mut argv,
        &[
            "-reconnect",
            "1",
            "-reconnect_on_network_error",
            "1",
            "-reconnect_delay_max",
            "5",
            "-i",
            &j.input_url,
        ],
    );
    let (_, h) = spec::output_size(j.src_width, j.src_height, j.spec.max_height);
    let on_gpu = j.encoder.full && j.encoder.backend == BACKEND_VIDEOTOOLBOX;
    let size = match (spec::scales_down(j.src_height, j.spec.max_height), on_gpu) {
        (true, false) => format!("scale=w=-2:h={h}:flags=bicubic"),
        (true, true) => format!("scale_vt=w=-2:h={h}"),
        (false, false) => CUT_TO_EVEN.to_owned(),
        // VideoToolbox cuts the frame itself, and no filter does it on the GPU.
        (false, true) => String::new(),
    };
    let burn = j.burn_pos >= 0;
    let mut px = j.encoder.pixel_filter().to_string();
    let mut tm = j.tone_map.as_str();
    if burn && tone_map_hardware_output(tm) {
        tm = TONE_MAP_NONE;
    }
    let hdr = tone_map_chain(tm);
    if tm != TONE_MAP_NONE && tone_map_hardware_output(tm) {
        px.clear();
    }
    let cut = match &j.ts_seek {
        Some(seek) => seek.cut("", source_ms) + ",",
        None => String::new(),
    };
    if burn {
        if !hdr.is_empty() {
            px = format!("{hdr},{px}");
        }
        let fc = format!(
            "[0:{}][0:{}]overlay=eof_action=pass[ov];[ov]{cut}{size},{px}[v]",
            j.video_pos, j.burn_pos
        );
        add(&mut argv, &["-filter_complex", &fc, "-map", "[v]"]);
    } else {
        let mut parts = vec![cut.trim_end_matches(','), size.as_str(), hdr, px.as_str()];
        parts.retain(|part| !part.is_empty());
        add(&mut argv, &["-map", &format!("0:{}", j.video_pos)]);
        if !parts.is_empty() {
            add(&mut argv, &["-vf", &parts.join(",")]);
        }
    }
    if j.audio_pos >= 0 {
        add(&mut argv, &["-map", &format!("0:{}", j.audio_pos)]);
        if let Some(seek) = &j.ts_seek {
            add(&mut argv, &["-af", &seek.cut("a", source_ms)]);
        }
    }
    let bitrate = if j.spec.max_bitrate_bps == 0 {
        spec::default_bitrate(h)
    } else {
        j.spec.max_bitrate_bps
    };
    let seg = secs(j.segment_ms);
    argv.extend(
        j.encoder
            .encoder_args(&j.preset, spec::level(h), bitrate, &seg),
    );
    if j.audio_pos >= 0 {
        add(&mut argv, &["-c:a", "aac", "-ac", "2", "-b:a", "160k"]);
        if j.fmp4 && start_ms + j.served_start_ms < AAC_FRAME_MS {
            add(&mut argv, &DROP_BEFORE_START);
        }
    }
    add(
        &mut argv,
        &[
            "-output_ts_offset",
            &secs(start_ms + spec::base_offset_ms(j.fmp4) + j.served_start_ms),
            "-muxdelay",
            "0",
            "-muxpreload",
            "0",
            "-f",
            "hls",
            "-hls_time",
            &seg,
            "-hls_list_size",
            "0",
            "-hls_playlist_type",
            "event",
        ],
    );
    let ext = if j.fmp4 {
        add(&mut argv, &FMP4_WITHOUT_VERSION);
        add(
            &mut argv,
            &[
                "-hls_segment_type",
                "fmp4",
                "-hls_fmp4_init_filename",
                "init.mp4",
                "-hls_segment_options",
                FMP4_SEGMENT_OPTIONS,
            ],
        );
        ".m4s"
    } else {
        add(&mut argv, &["-hls_segment_type", "mpegts"]);
        ".ts"
    };
    add(
        &mut argv,
        &[
            "-method",
            "PUT",
            "-http_persistent",
            "1",
            "-start_number",
            &j.start_segment.to_string(),
            "-hls_segment_filename",
            &format!("{}/seg-%d{ext}", j.output_base),
            &format!("{}/ffmpeg.m3u8", j.output_base),
        ],
    );
    argv
}

pub fn fingerprint(j: &Job) -> String {
    let mut j = j.clone();
    j.start_segment = 0;
    j.input_url = "in".into();
    j.output_base = "out".into();
    j.ffmpeg = "ffmpeg".into();
    hash_argv(build(&j))
}

fn hash_argv(argv: Vec<String>) -> String {
    let mut hash = Sha256::new();
    for arg in argv {
        hash.update(arg.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

#[derive(Clone, Debug, Default)]
pub struct AudioJob {
    pub ffmpeg: String,
    pub input_url: String,
    pub start_segment: i64,
    /// Where the presentation starts in the source, in ms: the first video
    /// frame. Input seeking begins here, so output time 0 is that frame.
    pub source_start_ms: u64,
    /// Where the first video frame is presented in the output, in ms: where
    /// the remux presents it, for an fMP4 output, so that renditions of both
    /// kinds play together.
    pub served_start_ms: u64,
    /// The source's edit list cuts a track. ffmpeg then skips the edit's
    /// media_time of audio after every seek (the AAC decoder applies the
    /// demuxer's start skip to the first packet it reads), so the decoder is
    /// told to leave the skip to the output's own trimming.
    pub source_cut: bool,
    /// How to seek in a transport stream; `None` for the other containers.
    pub ts_seek: Option<TsSeek>,
    pub segment_ms: u64,
    pub audio_pos: i64,
    pub spec: AudioSpec,
    pub threads: i64,
    pub output_base: String,
}

fn secs(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Silence where the source has no audio, from the start of the run on. A
/// source's audio can start after its video, and the HLS muxer counts its
/// segments from the first packet it gets: all segments of the rendition were
/// late by that much, and a player that needs both tracks at 0 never started.
const FILL_SILENCE: &str = "aresample=async=1:first_pts=0";

pub fn build_audio(j: &AudioJob) -> Vec<String> {
    let mut argv: Vec<String> = [
        j.ffmpeg.as_str(),
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-y",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    if j.threads > 0 {
        argv.extend(["-threads".into(), j.threads.to_string()]);
    }
    let start_ms = (j.start_segment as u64).wrapping_mul(j.segment_ms);
    let source_ms = start_ms.wrapping_add(j.source_start_ms);
    if let Some(seek) = &j.ts_seek {
        argv.extend(seek.input_args(source_ms));
    } else if j.start_segment > 0 || j.source_start_ms > 0 {
        if j.source_cut {
            argv.extend(["-flags2".into(), "+skip_manual".into()]);
        }
        argv.extend(["-ss".into(), secs(source_ms)]);
    }
    argv.extend([
        "-reconnect".into(),
        "1".into(),
        "-reconnect_on_network_error".into(),
        "1".into(),
        "-reconnect_delay_max".into(),
        "5".into(),
        "-i".into(),
        j.input_url.clone(),
        "-map".into(),
        format!("0:{}", j.audio_pos),
        "-vn".into(),
        "-sn".into(),
        "-dn".into(),
        "-af".into(),
        match &j.ts_seek {
            Some(seek) => format!("{},{FILL_SILENCE}", seek.cut("a", source_ms)),
            None => FILL_SILENCE.into(),
        },
        "-c:a".into(),
        j.spec.codec.clone(),
        "-ac".into(),
        j.spec.channels.to_string(),
        "-b:a".into(),
        j.spec.bitrate_bps.to_string(),
    ]);
    if j.spec.codec == "aac" && start_ms + j.served_start_ms < AAC_FRAME_MS {
        argv.extend(DROP_BEFORE_START.map(str::to_owned));
    }
    argv.extend([
        "-output_ts_offset".into(),
        secs(start_ms + j.served_start_ms),
        "-f".into(),
        "hls".into(),
        "-hls_time".into(),
        secs(j.segment_ms),
        "-hls_list_size".into(),
        "0".into(),
        "-hls_playlist_type".into(),
        "event".into(),
        "-hls_segment_type".into(),
        "fmp4".into(),
        "-hls_fmp4_init_filename".into(),
        "init.mp4".into(),
        "-hls_segment_options".into(),
        FMP4_SEGMENT_OPTIONS.into(),
        FMP4_WITHOUT_VERSION[0].into(),
        FMP4_WITHOUT_VERSION[1].into(),
        "-method".into(),
        "PUT".into(),
        "-http_persistent".into(),
        "1".into(),
        "-start_number".into(),
        j.start_segment.to_string(),
        "-hls_segment_filename".into(),
        format!("{}/seg-%d.m4s", j.output_base),
        format!("{}/ffmpeg.m3u8", j.output_base),
    ]);
    argv
}

pub fn fingerprint_audio(j: &AudioJob) -> String {
    let mut j = j.clone();
    j.start_segment = 0;
    j.input_url = "in".into();
    j.output_base = "out".into();
    j.ffmpeg = "ffmpeg".into();
    hash_argv(build_audio(&j))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> AudioJob {
        AudioJob {
            ffmpeg: "ffmpeg".into(),
            input_url: "<IN>".into(),
            start_segment: 0,
            segment_ms: 6000,
            audio_pos: 1,
            spec: AudioSpec {
                codec: "aac".into(),
                channels: 6,
                bitrate_bps: 384_000,
            },
            output_base: "<OUT>".into(),
            ..Default::default()
        }
    }

    #[test]
    fn build_audio_golden() {
        let mut j = job();
        let tail = "-f hls -hls_time 6.000 -hls_list_size 0 -hls_playlist_type event -hls_segment_type fmp4 -hls_fmp4_init_filename init.mp4 -hls_segment_options movflags=+frag_discont+negative_cts_offsets:use_editlist=0 -fflags +bitexact -method PUT -http_persistent 1";
        assert_eq!(build_audio(&j).join(" "), format!("ffmpeg -hide_banner -nostdin -loglevel error -y -reconnect 1 -reconnect_on_network_error 1 -reconnect_delay_max 5 -i <IN> -map 0:1 -vn -sn -dn -af aresample=async=1:first_pts=0 -c:a aac -ac 6 -b:a 384000 -bsf:a noise=drop=lt(pts\\,0) -output_ts_offset 0.000 {tail} -start_number 0 -hls_segment_filename <OUT>/seg-%d.m4s <OUT>/ffmpeg.m3u8"));
        j.start_segment = 3;
        j.audio_pos = 2;
        j.threads = 2;
        j.spec.codec = "eac3".into();
        j.spec.bitrate_bps = 640_000;
        assert_eq!(build_audio(&j).join(" "), format!("ffmpeg -hide_banner -nostdin -loglevel error -y -threads 2 -ss 18.000 -reconnect 1 -reconnect_on_network_error 1 -reconnect_delay_max 5 -i <IN> -map 0:2 -vn -sn -dn -af aresample=async=1:first_pts=0 -c:a eac3 -ac 6 -b:a 640000 -output_ts_offset 18.000 {tail} -start_number 3 -hls_segment_filename <OUT>/seg-%d.m4s <OUT>/ffmpeg.m3u8"));
    }

    /// The input goes to a second before the last key frame at or before the
    /// start, and the filters cut at the start.
    #[test]
    fn a_transport_stream_is_entered_before_the_key_frame() {
        let mut job = Job {
            start_segment: 2,
            source_start_ms: 80,
            segment_ms: 4000,
            audio_pos: 1,
            burn_pos: -1,
            ts_seek: Some(TsSeek {
                zero_ms: 10_000,
                keys: Some([80, 5000, 8080, 9000].into()),
            }),
            ..Default::default()
        };
        let has = |argv: Vec<String>, want: &str| {
            let argv = argv.join(" ");
            assert!(argv.contains(want), "{want} in {argv}");
        };
        let input = "-copyts -noaccurate_seek -seek_timestamp 1 -ss";
        has(build(&job), &format!("{input} 17.080 -reconnect"));
        has(
            build(&job),
            "-vf trim=start=18.080,setpts=PTS-18.080/TB,crop",
        );
        has(
            build(&job),
            "-af atrim=start=18.080,asetpts=PTS-18.080/TB -",
        );
        has(build(&job), "-output_ts_offset 18.000");
        job.source_start_ms = 70;
        has(build(&job), &format!("{input} 14.000 -"));
        job.burn_pos = 2;
        has(
            build(&job),
            "[ov]trim=start=18.070,setpts=PTS-18.070/TB,crop",
        );
        job.start_segment = 0;
        has(build(&job), &format!("{input} 9.000 -"));
        let audio = AudioJob {
            start_segment: 1,
            ts_seek: Some(TsSeek {
                zero_ms: 500,
                keys: None,
            }),
            ..self::job()
        };
        has(build_audio(&audio), &format!("{input} 5.500 -"));
        has(
            build_audio(&audio),
            "-af atrim=start=6.500,asetpts=PTS-6.500/TB,aresample=async=1:first_pts=0 -",
        );
    }

    #[test]
    fn audio_seeks_to_the_presentation_start() {
        let mut j = job();
        j.source_start_ms = 5080;
        let a = build_audio(&j).join(" ");
        assert!(a.contains("-ss 5.080 -reconnect"), "{a}");
        assert!(a.contains("-output_ts_offset 0.000"), "{a}");
        j.start_segment = 2;
        let a = build_audio(&j).join(" ");
        assert!(a.contains("-ss 17.080 -reconnect"), "{a}");
        assert!(a.contains("-output_ts_offset 12.000"), "{a}");
        j.served_start_ms = 83;
        let a = build_audio(&j).join(" ");
        assert!(a.contains("-output_ts_offset 12.083"), "{a}");
    }
}

#[cfg(test)]
mod video_tests {
    use super::*;

    fn job() -> Job {
        Job {
            ffmpeg: "ffmpeg".into(),
            input_url: "<IN>".into(),
            segment_ms: 4000,
            video_pos: 0,
            audio_pos: 1,
            burn_pos: -1,
            src_width: 1280,
            src_height: 720,
            spec: Spec {
                video_codec: "h264".into(),
                ..Default::default()
            },
            preset: "veryfast".into(),
            output_base: "<OUT>".into(),
            ..Default::default()
        }
    }
    #[test]
    fn software_golden_and_fmp4() {
        let mut j = job();
        let head = |offset| {
            format!("ffmpeg -hide_banner -nostdin -loglevel error -y -reconnect 1 -reconnect_on_network_error 1 -reconnect_delay_max 5 -i <IN> -map 0:0 -vf crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0,format=yuv420p -map 0:1 -c:v libx264 -preset veryfast -profile:v high -level:v 4.1 -crf 21 -maxrate 4000000 -bufsize 8000000 -sc_threshold 0 -bf 0 -force_key_frames expr:gte(t,n_forced*4.000) -c:a aac -ac 2 -b:a 160k -output_ts_offset {offset} -muxdelay 0 -muxpreload 0 -f hls -hls_time 4.000 -hls_list_size 0 -hls_playlist_type event")
        };
        assert_eq!(build(&j).join(" "), format!("{} -hls_segment_type mpegts -method PUT -http_persistent 1 -start_number 0 -hls_segment_filename <OUT>/seg-%d.ts <OUT>/ffmpeg.m3u8", head("10.000")));
        // An fMP4 stream is on the remux's clock: its first frame is where the
        // remux presents it.
        j.fmp4 = true;
        j.served_start_ms = 83;
        assert_eq!(build(&j).join(" "), format!("{} -fflags +bitexact -hls_segment_type fmp4 -hls_fmp4_init_filename init.mp4 -hls_segment_options movflags=+frag_discont+negative_cts_offsets:use_editlist=0 -method PUT -http_persistent 1 -start_number 0 -hls_segment_filename <OUT>/seg-%d.m4s <OUT>/ffmpeg.m3u8", head("0.083")));
    }
    #[test]
    fn backend_golden_matrix() {
        let cases = [
            (BACKEND_VIDEOTOOLBOX, "h264", false, false, "", "", "format=yuv420p", "-c:v h264_videotoolbox -profile:v high -level:v 4.1 -q:v 65 -maxrate 4000000 -bufsize 8000000 -allow_sw 0 -bf 0"),
            (BACKEND_VIDEOTOOLBOX, "hevc", false, false, "", "", "format=yuv420p", "-c:v hevc_videotoolbox -q:v 65 -maxrate 4000000 -bufsize 8000000 -allow_sw 0 -bf 0 -tag:v hvc1"),
            (BACKEND_QSV, "h264", false, false, "", "-init_hw_device vaapi=va:/dev/dri/renderD128 -init_hw_device qsv=hw@va -filter_hw_device hw ", "format=nv12,hwupload=extra_hw_frames=64", "-c:v h264_qsv -profile:v high -level:v 4.1 -global_quality 23 -maxrate 4000000 -bufsize 8000000 -forced_idr 1 -bf 0"),
            (BACKEND_VIDEOTOOLBOX, "hevc10", false, false, "", "", "format=p010le", "-c:v hevc_videotoolbox -profile:v main10 -q:v 65 -maxrate 4000000 -bufsize 8000000 -allow_sw 0 -bf 0 -tag:v hvc1"),
            (BACKEND_QSV, "hevc10", false, false, "", "-init_hw_device vaapi=va:/dev/dri/renderD128 -init_hw_device qsv=hw@va -filter_hw_device hw ", "format=p010le,hwupload=extra_hw_frames=64", "-c:v hevc_qsv -profile:v main10 -global_quality 23 -maxrate 4000000 -bufsize 8000000 -forced_idr 1 -bf 0 -tag:v hvc1"),
            (BACKEND_VAAPI, "hevc10", false, false, "", "-init_hw_device vaapi=hw:/dev/dri/renderD128 -filter_hw_device hw ", "format=p010le,hwupload", "-c:v hevc_vaapi -profile:v main10 -rc_mode CQP -global_quality 23 -bf 0 -tag:v hvc1"),
            (BACKEND_NVENC, "hevc10", false, false, "", "", "format=p010le", "-c:v hevc_nvenc -profile:v main10 -rc vbr -cq 23 -b:v 0 -maxrate 4000000 -bufsize 8000000 -forced-idr 1 -bf 0 -tag:v hvc1"),
            (BACKEND_AMF, "hevc10", false, false, "", "", "format=p010le", "-c:v hevc_amf -profile:v main10 -rc qvbr -qvbr_quality_level 23 -maxrate 4000000 -bf 0 -tag:v hvc1"),
            (BACKEND_QSV, "hevc", false, false, "", "-init_hw_device vaapi=va:/dev/dri/renderD128 -init_hw_device qsv=hw@va -filter_hw_device hw ", "format=nv12,hwupload=extra_hw_frames=64", "-c:v hevc_qsv -global_quality 23 -maxrate 4000000 -bufsize 8000000 -forced_idr 1 -bf 0 -tag:v hvc1"),
            (BACKEND_QSV, "av1", false, false, "", "-init_hw_device vaapi=va:/dev/dri/renderD128 -init_hw_device qsv=hw@va -filter_hw_device hw ", "format=nv12,hwupload=extra_hw_frames=64", "-c:v av1_qsv -global_quality 23 -maxrate 4000000 -bufsize 8000000 -forced_idr 1 -bf 0"),
            (BACKEND_QSV, "h264", true, false, "", "-init_hw_device d3d11va=d3d -init_hw_device qsv=hw@d3d -filter_hw_device hw ", "format=nv12,hwupload=extra_hw_frames=64", "-c:v h264_qsv -profile:v high -level:v 4.1 -global_quality 23 -maxrate 4000000 -bufsize 8000000 -forced_idr 1 -bf 0"),
            (BACKEND_VAAPI, "h264", false, false, "", "-init_hw_device vaapi=hw:/dev/dri/renderD128 -filter_hw_device hw ", "format=nv12,hwupload", "-c:v h264_vaapi -profile:v high -level:v 4.1 -rc_mode CQP -global_quality 23 -bf 0"),
            (BACKEND_VAAPI, "hevc", false, false, "", "-init_hw_device vaapi=hw:/dev/dri/renderD128 -filter_hw_device hw ", "format=nv12,hwupload", "-c:v hevc_vaapi -rc_mode CQP -global_quality 23 -bf 0 -tag:v hvc1"),
            (BACKEND_VAAPI, "av1", false, false, "", "-init_hw_device vaapi=hw:/dev/dri/renderD128 -filter_hw_device hw ", "format=nv12,hwupload", "-c:v av1_vaapi -rc_mode CQP -global_quality 23 -bf 0"),
            (BACKEND_VAAPI, "h264", false, true, "/dev/dri/renderD129", "-init_hw_device vaapi=hw:/dev/dri/renderD129 -filter_hw_device hw ", "format=nv12,hwupload", "-c:v h264_vaapi -profile:v high -level:v 4.1 -rc_mode VBR -b:v 4000000 -maxrate 4000000 -bf 0"),
            (BACKEND_NVENC, "h264", false, false, "", "", "format=yuv420p", "-c:v h264_nvenc -profile:v high -rc vbr -cq 23 -b:v 0 -maxrate 4000000 -bufsize 8000000 -forced-idr 1 -bf 0"),
            (BACKEND_NVENC, "hevc", false, false, "", "", "format=yuv420p", "-c:v hevc_nvenc -rc vbr -cq 23 -b:v 0 -maxrate 4000000 -bufsize 8000000 -forced-idr 1 -bf 0 -tag:v hvc1"),
            (BACKEND_NVENC, "av1", false, false, "", "", "format=yuv420p", "-c:v av1_nvenc -rc vbr -cq 23 -b:v 0 -maxrate 4000000 -bufsize 8000000 -forced-idr 1 -bf 0"),
            (BACKEND_AMF, "h264", false, false, "", "", "format=yuv420p", "-c:v h264_amf -profile:v high -level:v 4.1 -rc qvbr -qvbr_quality_level 23 -maxrate 4000000 -bf 0"),
            (BACKEND_AMF, "hevc", false, false, "", "", "format=yuv420p", "-c:v hevc_amf -rc qvbr -qvbr_quality_level 23 -maxrate 4000000 -bf 0 -tag:v hvc1"),
            (BACKEND_AMF, "av1", false, false, "", "", "format=yuv420p", "-c:v av1_amf -rc qvbr -qvbr_quality_level 23 -maxrate 4000000 -bf 0"),
            (BACKEND_RKMPP, "h264", false, false, "", "", "format=yuv420p", "-c:v h264_rkmpp -profile:v high -level:v 4.1 -b:v 4000000 -maxrate 4000000 -bufsize 8000000"),
            (BACKEND_RKMPP, "hevc", false, false, "", "", "format=yuv420p", "-c:v hevc_rkmpp -b:v 4000000 -maxrate 4000000 -bufsize 8000000"),
            (BACKEND_V4L2M2M, "h264", false, false, "", "", "format=yuv420p", "-c:v h264_v4l2m2m -profile:v high -level:v 4.1 -b:v 4000000 -maxrate 4000000 -bufsize 8000000"),
        ];
        for (backend, codec, windows, amd, device, init, vf, enc) in cases {
            let mut j = job();
            j.encoder = Profile {
                backend: backend.into(),
                codec: codec.into(),
                windows,
                amd,
                device: device.into(),
                ..Default::default()
            };
            let want = |size: &str| {
                format!("ffmpeg -hide_banner -nostdin -loglevel error -y {init}-reconnect 1 -reconnect_on_network_error 1 -reconnect_delay_max 5 -i <IN> -map 0:0 -vf {size},{vf} -map 0:1 {enc} -g 100000 -force_key_frames expr:gte(t,n_forced*4.000) -c:a aac -ac 2 -b:a 160k -output_ts_offset 10.000 -muxdelay 0 -muxpreload 0 -f hls -hls_time 4.000 -hls_list_size 0 -hls_playlist_type event -hls_segment_type mpegts -method PUT -http_persistent 1 -start_number 0 -hls_segment_filename <OUT>/seg-%d.ts <OUT>/ffmpeg.m3u8")
            };
            let cut = "crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0";
            assert_eq!(build(&j).join(" "), want(cut), "{backend} {codec}");
            j.src_width = 1920;
            j.src_height = 1080;
            j.spec.max_height = 720;
            let scale = "scale=w=-2:h=720:flags=bicubic";
            assert_eq!(build(&j).join(" "), want(scale), "{backend} {codec}");
        }
    }
}

#[cfg(test)]
mod video_more_tests {
    use super::*;
    fn job() -> Job {
        Job {
            ffmpeg: "ffmpeg".into(),
            input_url: "<IN>".into(),
            segment_ms: 4000,
            video_pos: 0,
            audio_pos: 1,
            burn_pos: -1,
            src_width: 1920,
            src_height: 1080,
            spec: Spec {
                video_codec: "h264".into(),
                ..Default::default()
            },
            preset: "veryfast".into(),
            output_base: "<OUT>".into(),
            ..Default::default()
        }
    }
    fn expected(
        prefix: &str,
        mapping: &str,
        preset: &str,
        level: &str,
        rate: &str,
        buf: &str,
        seg: &str,
        audio: &str,
        offset: &str,
        start: &str,
        fmp4: bool,
    ) -> String {
        let mux = if fmp4 {
            "-fflags +bitexact -hls_segment_type fmp4 -hls_fmp4_init_filename init.mp4 -hls_segment_options movflags=+frag_discont+negative_cts_offsets:use_editlist=0"
        } else {
            "-hls_segment_type mpegts"
        };
        let ext = if fmp4 { "m4s" } else { "ts" };
        format!("ffmpeg -hide_banner -nostdin -loglevel error -y {prefix}-reconnect 1 -reconnect_on_network_error 1 -reconnect_delay_max 5 -i <IN> {mapping} -c:v libx264 -preset {preset} -profile:v high -level:v {level} -crf 21 -maxrate {rate} -bufsize {buf} -sc_threshold 0 -bf 0 -force_key_frames expr:gte(t,n_forced*{seg}) {audio}-output_ts_offset {offset} -muxdelay 0 -muxpreload 0 -f hls -hls_time {seg} -hls_list_size 0 -hls_playlist_type event {mux} -method PUT -http_persistent 1 -start_number {start} -hls_segment_filename <OUT>/seg-%d.{ext} <OUT>/ffmpeg.m3u8")
    }
    #[test]
    fn video_seeks_to_the_presentation_start_and_has_no_b_frames() {
        let mut j = job();
        j.source_start_ms = 5080;
        let a = build(&j).join(" ");
        assert!(a.contains("-ss 5.080 -reconnect"), "{a}");
        assert!(a.contains("-bf 0"), "{a}");
        j.start_segment = 1;
        let a = build(&j).join(" ");
        assert!(a.contains("-ss 9.080 -reconnect"), "{a}");
        j.source_start_ms = 0;
        j.start_segment = 0;
        assert!(!build(&j).contains(&"-ss".to_string()));
    }
    #[test]
    fn a_cut_source_keeps_the_decoder_from_skipping_audio_after_the_seek() {
        let mut j = job();
        j.source_start_ms = 480;
        assert!(!build(&j).join(" ").contains("skip_manual"));
        j.source_cut = true;
        let a = build(&j).join(" ");
        assert!(
            a.contains("-flags2 +skip_manual -ss 0.480 -reconnect"),
            "{a}"
        );
        // No seek, no flag.
        j.source_start_ms = 0;
        assert!(!build(&j).join(" ").contains("skip_manual"));
    }
    #[test]
    fn software_restart_geometry_and_burn_goldens() {
        let a = "-c:a aac -ac 2 -b:a 160k ";
        for (fmp4, at_0, at_4) in [(false, "10.000", "14.000"), (true, "0.000", "4.000")] {
            let mut j = job();
            j.fmp4 = fmp4;
            j.start_segment = 1;
            j.threads = 4;
            j.spec.max_height = 720;
            j.spec.max_bitrate_bps = 3_000_000;
            assert_eq!(
                build(&j).join(" "),
                expected(
                    "-threads 4 -ss 4.000 ",
                    "-map 0:0 -vf scale=w=-2:h=720:flags=bicubic,format=yuv420p -map 0:1",
                    "veryfast",
                    "4.1",
                    "3000000",
                    "6000000",
                    "4.000",
                    a,
                    at_4,
                    "1",
                    fmp4
                )
            );
            j.start_segment = 0;
            j.threads = 0;
            j.spec.max_bitrate_bps = 0;
            j.audio_pos = -1;
            j.burn_pos = 3;
            assert_eq!(build(&j).join(" "), expected("", "-filter_complex [0:0][0:3]overlay=eof_action=pass[ov];[ov]scale=w=-2:h=720:flags=bicubic,format=yuv420p[v] -map [v]", "veryfast", "4.1", "4000000", "8000000", "4.000", "", at_0, "0", fmp4));
            j.src_width = 3840;
            j.src_height = 2160;
            j.spec.max_height = 0;
            j.start_segment = 2;
            j.segment_ms = 2000;
            j.burn_pos = 2;
            j.audio_pos = 1;
            j.preset = "medium".into();
            assert_eq!(build(&j).join(" "), expected("-ss 4.000 ", "-filter_complex [0:0][0:2]overlay=eof_action=pass[ov];[ov]crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0,format=yuv420p[v] -map [v] -map 0:1", "medium", "5.1", "20000000", "40000000", "2.000", a, at_4, "2", fmp4));
        }
        let mut j = job();
        j.video_pos = 2;
        j.audio_pos = -1;
        j.src_width = 720;
        j.src_height = 480;
        assert_eq!(
            build(&j).join(" "),
            expected(
                "",
                "-map 0:2 -vf crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0,format=yuv420p",
                "veryfast",
                "4.1",
                "1500000",
                "3000000",
                "4.000",
                "",
                "10.000",
                "0",
                false
            )
        );
        j = job();
        j.start_segment = 1;
        j.segment_ms = 2500;
        j.spec.max_height = 1080;
        assert_eq!(
            build(&j).join(" "),
            expected(
                "-ss 2.500 ",
                "-map 0:0 -vf crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0,format=yuv420p -map 0:1",
                "veryfast",
                "4.1",
                "8000000",
                "16000000",
                "2.500",
                a,
                "12.500",
                "1",
                false
            )
        );
    }
    #[test]
    fn tone_map_chains() {
        let scale = "scale=w=-2:h=1080:flags=bicubic";
        let cases = [
            (TONE_MAP_ZSCALE, "", false, format!("{scale},zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p,format=yuv420p")),
            (TONE_MAP_PLACEBO, BACKEND_NVENC, false, format!("{scale},libplacebo=tonemapping=bt.2390:colorspace=bt709:color_primaries=bt709:color_trc=bt709:format=yuv420p,format=yuv420p")),
            (TONE_MAP_VAAPI, BACKEND_VAAPI, false, format!("{scale},format=p010le,hwupload,tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709")),
            (TONE_MAP_QSV, BACKEND_QSV, false, format!("{scale},format=p010le,hwupload=extra_hw_frames=64,vpp_qsv=tonemap=1:format=nv12")),
            (TONE_MAP_OPENCL, BACKEND_VAAPI, false, format!("{scale},format=p010le,hwupload,tonemap_opencl=tonemap=bt2390:format=nv12:p=bt709:t=bt709:m=bt709,hwdownload,format=nv12,format=nv12,hwupload")),
            (TONE_MAP_VT, BACKEND_VIDEOTOOLBOX, true, "scale_vt=w=-2:h=1080,tonemap_videotoolbox=format=nv12:p=bt709:t=bt709:m=bt709".into()),
        ];
        for (tm, backend, full, want) in cases {
            let mut j = job();
            j.audio_pos = -1;
            j.src_width = 3840;
            j.src_height = 2160;
            j.spec.max_height = 1080;
            j.tone_map = tm.into();
            j.encoder.backend = backend.into();
            j.encoder.full = full;
            let argv = build(&j);
            let idx = argv.iter().position(|s| s == "-vf").unwrap();
            assert_eq!(argv[idx + 1], want, "{tm}");
            // Without scaling, an odd picture is cut before the tone map, which
            // can refuse it.
            j.spec.max_height = 0;
            let want = if full {
                want.split_once(',').unwrap().1.to_string()
            } else {
                want.replace(scale, "crop=trunc(iw/2)*2:trunc(ih/2)*2:0:0")
            };
            assert_eq!(build(&j)[idx + 1], want, "{tm}");
        }
        let filters = ["zscale", "tonemap", "tonemap_vaapi"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert!(tone_map_available(TONE_MAP_ZSCALE, &filters));
        assert!(tone_map_available(TONE_MAP_VAAPI, &filters));
        assert!(!tone_map_available(TONE_MAP_QSV, &filters));
        assert!(!tone_map_available(TONE_MAP_NONE, &filters));
        assert!(tone_map_fits(TONE_MAP_VAAPI, BACKEND_VAAPI));
        assert!(!tone_map_fits(TONE_MAP_VAAPI, BACKEND_QSV));
        assert!(tone_map_fits(TONE_MAP_ZSCALE, BACKEND_NVENC));
        assert!(tone_map_needs_full(TONE_MAP_VT));
        assert!(!tone_map_needs_full(TONE_MAP_ZSCALE));
    }
}

#[cfg(test)]
mod smoke_tests {
    //! Port of `TestSmokeAudioRendition`: runs the real ffmpeg with
    //! `build_audio`'s argv against a loopback upload server and checks what
    //! the session depends on — init first, the same init for a run started at
    //! K, segments on the fixed grid and AAC with the channels asked for.
    use crate::gotime::Time;
    use crate::source::File;

    use std::path::Path;
    use std::process::Command;

    fn find_bin(name: &str) -> Option<String> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    }

    struct BytesFile(Vec<u8>);
    impl File for BytesFile {
        fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<crate::error::Error>) {
            if off < 0 || off as usize >= self.0.len() {
                return (0, Some(crate::error::EOF.clone()));
            }
            let n = buf.len().min(self.0.len() - off as usize);
            buf[..n].copy_from_slice(&self.0[off as usize..off as usize + n]);
            if n < buf.len() {
                return (n, Some(crate::error::EOF.clone()));
            }
            (n, None)
        }
        fn close(&self) -> crate::error::Result<()> {
            Ok(())
        }
        fn size(&self) -> i64 {
            self.0.len() as i64
        }
        fn mod_time(&self) -> Time {
            Time::zero()
        }
        fn version(&self) -> String {
            self.0.len().to_string()
        }
    }

    fn probe_start(ffprobe: &str, path: &Path) -> (String, String, f64) {
        let out = Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=codec_name,channels,start_time",
                "-of",
                "csv=p=0",
            ])
            .arg(path)
            .output()
            .unwrap();
        assert!(out.status.success(), "ffprobe start");
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let fields: Vec<&str> = text.split(',').collect();
        assert_eq!(fields.len(), 3, "ffprobe = {text:?}");
        (
            fields[0].into(),
            fields[1].into(),
            fields[2].parse().unwrap(),
        )
    }

    fn check_segment(ffprobe: &str, dir: &Path, name: &str, data: &[u8], want_pts: f64) {
        let file = dir.join(format!("probe-{name}"));
        std::fs::write(&file, data).unwrap();
        let out = Command::new(ffprobe)
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "packet=pts_time,flags",
                "-of",
                "csv=p=0",
            ])
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{name}: ffprobe: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        let mut min_pts = f64::INFINITY;
        let mut key_pts = Vec::new();
        for line in text.trim().split('\n') {
            let fields: Vec<&str> = line.split(',').collect();
            assert!(
                fields.len() >= 2,
                "{name}: unexpected ffprobe line {line:?}"
            );
            let pts: f64 = fields[0]
                .parse()
                .unwrap_or_else(|_| panic!("{name}: pts {:?}", fields[0]));
            min_pts = min_pts.min(pts);
            if fields[1].contains('K') {
                key_pts.push(pts);
            }
        }
        assert!(
            (min_pts - want_pts).abs() <= 0.001,
            "{name}: first video PTS {min_pts:.6}, want {want_pts:.3}"
        );
        assert_eq!(
            key_pts.len(),
            1,
            "{name}: {} keyframes, want 1",
            key_pts.len()
        );
        assert!(
            (key_pts[0] - want_pts).abs() <= 0.001,
            "{name}: keyframe at {:.6}, want {want_pts:.3}",
            key_pts[0]
        );
    }
}
