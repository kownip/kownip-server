//! The conversions that show how fast this server is: a generated 4K HDR clip,
//! converted over and over as a stream would be.
use super::{add, tone_map_chain, tone_map_init, Profile};
use crate::transcode::spec;

pub const PACE_WIDTH: i64 = 3840;
pub const PACE_HEIGHT: i64 = 2160;
/// The clip, 2 seconds at 24 frames a second.
pub const PACE_CLIP_FRAMES: i64 = 48;
/// The most a conversion reads: the clip ten times.
pub const PACE_FRAMES: i64 = 480;
/// ffmpeg prints how many frames it has converted, ten times a second.
const REPORT: [&str; 4] = ["-progress", "pipe:1", "-stats_period", "0.1"];

/// Noise at a streaming bitrate, so that decoding costs about what a film does.
const SOURCE: &str = "testsrc2=size=3840x2160:rate=24,noise=alls=8:allf=t,format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv";

/// Writes the clip, and reports the frames it wrote.
pub fn pace_sample_args(ffmpeg: &str, path: &str) -> Vec<String> {
    let mut argv = Vec::new();
    add(
        &mut argv,
        &[
            ffmpeg,
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
        ],
    );
    add(&mut argv, &REPORT);
    add(&mut argv, &["-f", "lavfi", "-i", SOURCE]);
    add(&mut argv, &["-frames:v", &PACE_CLIP_FRAMES.to_string()]);
    add(
        &mut argv,
        &["-c:v", "libx265", "-preset", "ultrafast", "-b:v", "20M"],
    );
    add(
        &mut argv,
        &["-x265-params", "log-level=error:repeat-headers=1"],
    );
    add(&mut argv, &["-f", "matroska", path]);
    argv
}

/// Converts the clip in software to `height`, up to [`PACE_FRAMES`] frames, and
/// reports the frames as they are done. The limit is on the input: the decoder
/// reads no further ahead.
pub fn pace_args(
    ffmpeg: &str,
    sample: &str,
    tone_map: &str,
    height: i64,
    preset: &str,
    threads: i64,
) -> Vec<String> {
    let mut argv = Vec::new();
    add(
        &mut argv,
        &[
            ffmpeg,
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
        ],
    );
    add(&mut argv, &REPORT);
    if threads > 0 {
        add(&mut argv, &["-threads", &threads.to_string()]);
    }
    argv.extend(tone_map_init(tone_map));
    let software = Profile::default();
    let scale = format!("scale=w=-2:h={height}:flags=bicubic");
    let mut filters = Vec::new();
    if height < PACE_HEIGHT {
        filters.push(scale.as_str());
    }
    if !tone_map.is_empty() {
        filters.push(tone_map_chain(tone_map));
    }
    filters.push(software.pixel_filter());
    let length = format!("{:.3}", PACE_FRAMES as f64 / 24.0);
    add(
        &mut argv,
        &["-stream_loop", "-1", "-t", &length, "-i", sample],
    );
    add(&mut argv, &["-vf", &filters.join(",")]);
    argv.extend(software.encoder_args(
        preset,
        spec::level(height),
        spec::default_bitrate(height),
        "4.000",
    ));
    add(&mut argv, &["-f", "null", "-"]);
    argv
}
