use super::{add, Profile, BACKEND_QSV, BACKEND_VAAPI, BACKEND_VIDEOTOOLBOX};
use crate::transcode::spec;
use std::collections::HashSet;

pub const TONE_MAP_NONE: &str = "";
pub const TONE_MAP_ZSCALE: &str = "zscale";
pub const TONE_MAP_PLACEBO: &str = "libplacebo";
pub const TONE_MAP_OPENCL: &str = "tonemap_opencl";
pub const TONE_MAP_VAAPI: &str = "tonemap_vaapi";
pub const TONE_MAP_QSV: &str = "vpp_qsv";
pub const TONE_MAP_VT: &str = "tonemap_videotoolbox";
/// jellyfin-ffmpeg's software tone mapper.
pub const TONE_MAP_X: &str = "tonemapx";
pub const TONE_MAPS: &[&str] = &[
    TONE_MAP_VT,
    TONE_MAP_VAAPI,
    TONE_MAP_QSV,
    TONE_MAP_PLACEBO,
    TONE_MAP_OPENCL,
    TONE_MAP_ZSCALE,
    TONE_MAP_X,
];

pub fn tone_map_filters(t: &str) -> &'static [&'static str] {
    match t {
        TONE_MAP_ZSCALE => &["zscale", "tonemap"],
        TONE_MAP_PLACEBO => &["libplacebo"],
        TONE_MAP_OPENCL => &["tonemap_opencl", "hwupload"],
        TONE_MAP_VAAPI => &["tonemap_vaapi"],
        TONE_MAP_QSV => &["vpp_qsv"],
        TONE_MAP_VT => &["tonemap_videotoolbox"],
        TONE_MAP_X => &["tonemapx"],
        _ => &[],
    }
}
pub fn tone_map_available(t: &str, filters: &HashSet<String>) -> bool {
    t != TONE_MAP_NONE && tone_map_filters(t).iter().all(|f| filters.contains(*f))
}
pub fn tone_map_fits(t: &str, b: &str) -> bool {
    match t {
        TONE_MAP_VT => b == BACKEND_VIDEOTOOLBOX,
        TONE_MAP_VAAPI => b == BACKEND_VAAPI,
        TONE_MAP_QSV => b == BACKEND_QSV,
        _ => true,
    }
}
pub fn tone_map_hardware_output(t: &str) -> bool {
    [TONE_MAP_VAAPI, TONE_MAP_QSV, TONE_MAP_VT].contains(&t)
}
pub fn tone_map_needs_full(t: &str) -> bool {
    t == TONE_MAP_VT
}
/// Whether the chain rebuilds a Dolby Vision picture from its RPU (both
/// filters do by default). A picture without a compatible base layer comes out
/// of any other chain in purple and green, or not at all.
pub fn tone_map_applies_dovi(t: &str) -> bool {
    [TONE_MAP_PLACEBO, TONE_MAP_X].contains(&t)
}
pub fn tone_map_init(t: &str) -> Vec<String> {
    let mut args = Vec::new();
    if t == TONE_MAP_OPENCL {
        add(
            &mut args,
            &["-init_hw_device", "opencl=ocl", "-filter_hw_device", "ocl"],
        );
    }
    args
}
pub fn tone_map_chain(t: &str) -> &'static str {
    match t {
        TONE_MAP_ZSCALE => "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p",
        TONE_MAP_PLACEBO => "libplacebo=tonemapping=bt.2390:colorspace=bt709:color_primaries=bt709:color_trc=bt709:format=yuv420p",
        TONE_MAP_OPENCL => "format=p010le,hwupload,tonemap_opencl=tonemap=bt2390:format=nv12:p=bt709:t=bt709:m=bt709,hwdownload,format=nv12",
        TONE_MAP_VAAPI => "format=p010le,hwupload,tonemap_vaapi=format=nv12:p=bt709:t=bt709:m=bt709",
        TONE_MAP_QSV => "format=p010le,hwupload=extra_hw_frames=64,vpp_qsv=tonemap=1:format=nv12",
        TONE_MAP_X => "tonemapx=tonemap=bt2390:p=bt709:t=bt709:m=bt709:r=tv:format=yuv420p",
        TONE_MAP_VT => "tonemap_videotoolbox=format=nv12:p=bt709:t=bt709:m=bt709", _ => "",
    }
}
/// The arguments that prove a burn-in of an HDR source on a hardware encoder:
/// the overlay and the software-frame chain `tm`, then the upload and the
/// encoder, as [`build`](super::build) puts them in one graph. A chain that
/// works alone can still fail here: `tonemap_opencl` takes the filter device
/// that the encoder's upload needs.
pub fn burn_probe_args(ffmpeg: &str, tm: &str, enc: &Profile, sample: &str) -> Vec<String> {
    let mut enc = enc.clone();
    enc.full = false;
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
    argv.extend(enc.init_args());
    argv.extend(tone_map_init(tm));
    if sample.is_empty() {
        add(&mut argv, &["-f", "lavfi", "-i", SAMPLE]);
    } else {
        add(&mut argv, &["-i", sample]);
    }
    // Decoded picture subtitles are RGB with alpha.
    let subtitles = "color=c=black@0.0:size=1280x720:rate=1,format=bgra";
    let graph = format!(
        "[0:v][1:v]overlay=eof_action=pass[ov];[ov]{},{}[v]",
        tone_map_chain(tm),
        enc.pixel_filter()
    );
    add(&mut argv, &["-f", "lavfi", "-i", subtitles, "-t", "1"]);
    add(&mut argv, &["-filter_complex", &graph, "-map", "[v]"]);
    argv.extend(enc.encoder_args(
        "veryfast",
        spec::level(720),
        spec::default_bitrate(720),
        "4.000",
    ));
    add(&mut argv, &["-f", "null", "-"]);
    argv
}
const SAMPLE: &str = "testsrc2=size=1280x720:rate=25,format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv";
pub fn tone_map_probe_args(
    ffmpeg: &str,
    tm: &str,
    enc: &Profile,
    sample: &str,
    stats_file: &str,
) -> Vec<String> {
    let mut enc = enc.clone();
    enc.full = false;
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
    argv.extend(enc.init_args());
    argv.extend(tone_map_init(tm));
    if tm == TONE_MAP_VT {
        add(
            &mut argv,
            &[
                "-init_hw_device",
                "videotoolbox=vt",
                "-filter_hw_device",
                "vt",
            ],
        );
    }
    let chain = match tm {
        TONE_MAP_NONE => "format=yuv420p".to_owned(),
        TONE_MAP_VT => format!(
            "format=p010le,hwupload,{},hwdownload,format=nv12",
            tone_map_chain(tm)
        ),
        _ if tone_map_hardware_output(tm) => {
            format!("{},hwdownload,format=nv12", tone_map_chain(tm))
        }
        _ => tone_map_chain(tm).to_owned(),
    };
    if sample.is_empty() {
        add(&mut argv, &["-f", "lavfi", "-i", SAMPLE]);
    } else {
        add(&mut argv, &["-i", sample]);
    }
    add(
        &mut argv,
        &[
            "-t",
            "1",
            "-vf",
            &format!(
                "{chain},signalstats,metadata=print:key=lavfi.signalstats.YAVG:file={stats_file}"
            ),
            "-f",
            "null",
            "-",
        ],
    );
    argv
}
pub fn tone_map_sample_args(ffmpeg: &str, path: &str) -> Vec<String> {
    let mut argv = Vec::new();
    add(&mut argv, &[ffmpeg, "-hide_banner", "-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", SAMPLE, "-t", "1", "-c:v", "libx265", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc:hdr10=1:repeat-headers=1:master-display=G(13250,34500)B(7500,3000)R(34000,16000)WP(15635,16450)L(10000000,1):max-cll=1000,400", "-f", "matroska", path]);
    argv
}
