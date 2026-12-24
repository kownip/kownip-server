use super::{add, secs};
use crate::transcode::spec;

pub const BACKEND_SOFTWARE: &str = "";
pub const BACKEND_VIDEOTOOLBOX: &str = "videotoolbox";
pub const BACKEND_QSV: &str = "qsv";
pub const BACKEND_VAAPI: &str = "vaapi";
pub const BACKEND_NVENC: &str = "nvenc";
pub const BACKEND_AMF: &str = "amf";
pub const BACKEND_RKMPP: &str = "rkmpp";
pub const BACKEND_V4L2M2M: &str = "v4l2m2m";
pub const BACKENDS: &[&str] = &[
    BACKEND_VIDEOTOOLBOX,
    BACKEND_QSV,
    BACKEND_VAAPI,
    BACKEND_NVENC,
    BACKEND_AMF,
    BACKEND_RKMPP,
    BACKEND_V4L2M2M,
];
pub const CODEC_H264: &str = "h264";
pub const CODEC_HEVC: &str = "hevc";
pub const CODEC_HEVC10: &str = spec::HEVC10;
pub const CODEC_AV1: &str = "av1";
/// The output codecs beyond H.264, in the order the engine lists them.
pub const HARDWARE_CODECS: [&str; 3] = [CODEC_HEVC, CODEC_HEVC10, CODEC_AV1];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    pub backend: String,
    pub codec: String,
    pub q: i64,
    pub device: String,
    pub windows: bool,
    pub amd: bool,
    pub full: bool,
}

pub fn known(b: &str) -> bool {
    b == BACKEND_SOFTWARE || BACKENDS.contains(&b)
}
pub fn supported(b: &str, c: &str) -> bool {
    match b {
        BACKEND_VIDEOTOOLBOX => [CODEC_H264, CODEC_HEVC, CODEC_HEVC10].contains(&c),
        BACKEND_RKMPP => c == CODEC_H264 || c == CODEC_HEVC,
        BACKEND_V4L2M2M => c == CODEC_H264,
        BACKEND_QSV | BACKEND_VAAPI | BACKEND_NVENC | BACKEND_AMF => {
            [CODEC_H264, CODEC_HEVC, CODEC_HEVC10, CODEC_AV1].contains(&c)
        }
        _ => false,
    }
}
impl Profile {
    pub fn hardware(&self) -> bool {
        self.backend != BACKEND_SOFTWARE
    }
    fn codec(&self) -> &str {
        if self.codec.is_empty() {
            CODEC_H264
        } else {
            &self.codec
        }
    }
    pub fn encoder(&self) -> String {
        if self.hardware() {
            format!("{}_{}", spec::codec_name(self.codec()), self.backend)
        } else {
            String::new()
        }
    }
    pub(super) fn init_args(&self) -> Vec<String> {
        let dev = if self.device.is_empty() {
            "/dev/dri/renderD128"
        } else {
            &self.device
        };
        let mut argv = Vec::new();
        match self.backend.as_str() {
            BACKEND_VIDEOTOOLBOX if self.full => add(
                &mut argv,
                &[
                    "-hwaccel",
                    "videotoolbox",
                    "-hwaccel_output_format",
                    "videotoolbox_vld",
                ],
            ),
            BACKEND_VAAPI => add(
                &mut argv,
                &[
                    "-init_hw_device",
                    &format!("vaapi=hw:{dev}"),
                    "-filter_hw_device",
                    "hw",
                ],
            ),
            BACKEND_QSV if self.windows => add(
                &mut argv,
                &[
                    "-init_hw_device",
                    "d3d11va=d3d",
                    "-init_hw_device",
                    "qsv=hw@d3d",
                    "-filter_hw_device",
                    "hw",
                ],
            ),
            BACKEND_QSV => add(
                &mut argv,
                &[
                    "-init_hw_device",
                    &format!("vaapi=va:{dev}"),
                    "-init_hw_device",
                    "qsv=hw@va",
                    "-filter_hw_device",
                    "hw",
                ],
            ),
            _ => (),
        }
        argv
    }
    pub(super) fn pixel_filter(&self) -> &'static str {
        if self.full && self.backend == BACKEND_VIDEOTOOLBOX {
            return "";
        }
        let deep = self.codec() == CODEC_HEVC10;
        match self.backend.as_str() {
            BACKEND_VAAPI if deep => "format=p010le,hwupload",
            BACKEND_QSV if deep => "format=p010le,hwupload=extra_hw_frames=64",
            _ if deep => "format=p010le",
            BACKEND_VAAPI => "format=nv12,hwupload",
            // A pool of 66 frames, for drivers that need a fixed size. An
            // encode holds under 16 of them: ffmpeg's queue before the encoder
            // (2, or 8 in ffmpeg 7.0), the encoder's async depth (4) and the
            // ones in hand. The spare ones cost no memory on Intel's iHD driver,
            // which fills a frame at its first use: 0, 16, 64 and 128 extra
            // frames all peaked at 150-154 MB for 1080p on a UHD 730.
            BACKEND_QSV => "format=nv12,hwupload=extra_hw_frames=64",
            _ => "format=yuv420p",
        }
    }
    pub(super) fn encoder_args(
        &self,
        preset: &str,
        level: &str,
        bitrate: u64,
        seg: &str,
    ) -> Vec<String> {
        let force = format!("expr:gte(t,n_forced*{seg})");
        let rate = bitrate.to_string();
        let buf = bitrate.wrapping_mul(2).to_string();
        let mut args = Vec::new();
        if !self.hardware() {
            add(
                &mut args,
                &[
                    "-c:v",
                    "libx264",
                    "-preset",
                    preset,
                    "-profile:v",
                    "high",
                    "-level:v",
                    level,
                    "-crf",
                    "21",
                    "-maxrate",
                    &rate,
                    "-bufsize",
                    &buf,
                    "-sc_threshold",
                    "0",
                    "-bf",
                    "0",
                    "-force_key_frames",
                    &force,
                ],
            );
            return args;
        }
        let q = if self.q != 0 {
            self.q
        } else {
            match self.backend.as_str() {
                BACKEND_VIDEOTOOLBOX => 65,
                BACKEND_NVENC | BACKEND_QSV | BACKEND_VAAPI | BACKEND_AMF => 23,
                _ => 0,
            }
        }
        .to_string();
        add(&mut args, &["-c:v", &self.encoder()]);
        if self.codec() == CODEC_H264 {
            add(&mut args, &["-profile:v", "high"]);
            if self.backend != BACKEND_NVENC {
                add(&mut args, &["-level:v", level]);
            }
        }
        if self.codec() == CODEC_HEVC10 {
            add(&mut args, &["-profile:v", "main10"]);
        }
        match self.backend.as_str() {
            BACKEND_VIDEOTOOLBOX => add(
                &mut args,
                &[
                    "-q:v",
                    &q,
                    "-maxrate",
                    &rate,
                    "-bufsize",
                    &buf,
                    "-allow_sw",
                    "0",
                ],
            ),
            BACKEND_NVENC => add(
                &mut args,
                &[
                    "-rc",
                    "vbr",
                    "-cq",
                    &q,
                    "-b:v",
                    "0",
                    "-maxrate",
                    &rate,
                    "-bufsize",
                    &buf,
                    "-forced-idr",
                    "1",
                ],
            ),
            BACKEND_QSV => add(
                &mut args,
                &[
                    "-global_quality",
                    &q,
                    "-maxrate",
                    &rate,
                    "-bufsize",
                    &buf,
                    "-forced_idr",
                    "1",
                ],
            ),
            BACKEND_VAAPI if self.amd => add(
                &mut args,
                &["-rc_mode", "VBR", "-b:v", &rate, "-maxrate", &rate],
            ),
            BACKEND_VAAPI => add(&mut args, &["-rc_mode", "CQP", "-global_quality", &q]),
            BACKEND_AMF => add(
                &mut args,
                &["-rc", "qvbr", "-qvbr_quality_level", &q, "-maxrate", &rate],
            ),
            BACKEND_RKMPP | BACKEND_V4L2M2M => add(
                &mut args,
                &["-b:v", &rate, "-maxrate", &rate, "-bufsize", &buf],
            ),
            _ => (),
        }
        if [
            BACKEND_VIDEOTOOLBOX,
            BACKEND_NVENC,
            BACKEND_QSV,
            BACKEND_VAAPI,
            BACKEND_AMF,
        ]
        .contains(&self.backend.as_str())
        {
            add(&mut args, &["-bf", "0"]);
            if [CODEC_HEVC, CODEC_HEVC10].contains(&self.codec()) {
                add(&mut args, &["-tag:v", "hvc1"]);
            }
        }
        add(&mut args, &["-g", "100000", "-force_key_frames", &force]);
        args
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProbeJob {
    pub ffmpeg: String,
    pub segment_ms: u64,
    pub segments: i64,
    pub encoder: Profile,
    pub out_dir: String,
}
pub fn probe_args(p: &ProbeJob) -> Vec<String> {
    let mut encoder = p.encoder.clone();
    encoder.full = false;
    let seg = secs(p.segment_ms);
    let total = secs(p.segment_ms.wrapping_mul(p.segments as u64));
    let (_, h) = spec::output_size(1920, 1080, 1080);
    let mut argv = Vec::new();
    add(
        &mut argv,
        &[
            &p.ffmpeg,
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-y",
        ],
    );
    argv.extend(encoder.init_args());
    add(
        &mut argv,
        &[
            "-f",
            "lavfi",
            "-i",
            // The HDR probe also tells whether the encoder writes the format.
            if spec::keeps_hdr(encoder.codec()) {
                "testsrc2=size=1920x1080:rate=25,format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv"
            } else {
                "testsrc2=size=1920x1080:rate=25"
            },
            "-t",
            &total,
            "-vf",
            encoder.pixel_filter(),
            "-an",
        ],
    );
    argv.extend(encoder.encoder_args("veryfast", spec::level(h), spec::default_bitrate(h), &seg));
    add(
        &mut argv,
        &[
            "-output_ts_offset",
            &secs(spec::base_offset_ms(false)),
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
            "-hls_segment_type",
            "mpegts",
            "-hls_segment_filename",
            &format!("{}/seg-%d.ts", p.out_dir),
            &format!("{}/probe.m3u8", p.out_dir),
        ],
    );
    argv
}
