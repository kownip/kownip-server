//! Turns a probed file, a client's decoding profile and user preferences into
//! the vod `Target` the stream engine should serve. It is pure: no HTTP, no
//! storage and no engine state, so the rules can be tested against hand-built
//! [`MediaInfo`] and the canned probe corpus. Port of
//! `internal/playback/selection`.

pub mod defaults;
pub mod limits;

use serde::{Deserialize, Serialize};

use moss_platform::languagecode;
use moss_vodengine::{
    transcode_codecs, transcode_size, untested_part, AudioTranscodeSpec, Capabilities, FfmpegTest,
    MediaInfo, Mode, Packager, Protocol, Speed, Target, Track, TranscodeSpec, Verdict, VideoInfo,
    MODE_REMUX, MODE_TRANSCODE, PACKAGER_FMP4, PACKAGER_MPEGTS, PACKAGER_WEBM, PROTOCOL_DASH,
    PROTOCOL_HLS, REASON_CODEC_UNSUPPORTED_FOR_TARGET, REASON_SUBTITLE_IMAGE_BASED,
    REASON_TRANSCODE_UNAVAILABLE, TRACK_AUDIO, TRACK_SUBTITLE, TRACK_VIDEO, TRANSCODE_HEVC10,
};

pub use defaults::{Defaults, DefaultsHolder};
pub use limits::{
    AudioLimit, VideoLimit, TRANSCODE_REASON_AUDIO_CHANNELS, TRANSCODE_REASON_BITRATE,
    TRANSCODE_REASON_BIT_DEPTH, TRANSCODE_REASON_CODEC_LEVEL, TRANSCODE_REASON_CODEC_PROFILE,
    TRANSCODE_REASON_HDR,
};

/// No protocol/packager combination the client and the engine both support can
/// serve the item; the [`Error::CannotPlay`] payload carries the per-track
/// reasons.
pub const ERR_CANNOT_PLAY: &str = "selection: cannot play";
/// A requested subtitle does not name a subtitle track of the file. It is a
/// request error, not a refusal: the start endpoint turns it into a 400.
pub const ERR_INVALID_SUBTITLE: &str = "selection: invalid subtitle";
/// The prefix of an [`Error::InvalidAudio`] message.
pub const ERR_INVALID_AUDIO: &str = "selection: invalid audio";

/// These bounds keep a hostile request body from turning validation into a
/// quadratic scan over huge lists.
const MAX_LIST_LEN: usize = 64;
/// BCP 47 tags are shorter than this; ISO 639-2 is 3.
const MAX_LANGUAGE: usize = 35;

/// The output quality the client asked for. `auto`, the default, and `original`
/// play the file as it is when the client can; a preset forces a transcode.
/// When the file must be converted, `original` keeps its height and `auto`
/// takes one the server makes in time.
pub type Quality = String;

/// The file as it is, or converted at a height the server makes in time.
pub const QUALITY_AUTO: &str = "auto";
/// The file as it is, or converted at its own height.
pub const QUALITY_ORIGINAL: &str = "original";
/// 1080p.
pub const QUALITY_1080P: &str = "1080p";
/// 720p.
pub const QUALITY_720P: &str = "720p";
/// 480p.
pub const QUALITY_480P: &str = "480p";

/// The presets `auto` goes down to, highest first.
const LOWER_QUALITIES: [&str; 3] = [QUALITY_1080P, QUALITY_720P, QUALITY_480P];

/// The speed a conversion must be expected to run at for `auto` to take it, as
/// a multiple of real time. The part over 1 fills the player's buffer and
/// covers scenes that take longer than the average.
const MIN_SPEED: f64 = 1.2;

/// The largest picture `auto` takes for a software conversion that nothing
/// measured. Few servers convert 4K in software in time, and most convert
/// 1080p; a player that stalls all the same asks for a lower one.
const NOT_MEASURED_HEIGHT: i64 = 1080;

/// The one table that maps a preset to its transcode caps. The bitrates are
/// vod's defaults for the height, written out so the contract does not drift
/// when vod changes them.
fn quality_presets(quality: &str) -> Option<Preset> {
    match quality {
        QUALITY_1080P => Some(Preset {
            height: 1080,
            bitrate: 8_000_000,
        }),
        QUALITY_720P => Some(Preset {
            height: 720,
            bitrate: 4_000_000,
        }),
        QUALITY_480P => Some(Preset {
            height: 480,
            bitrate: 1_500_000,
        }),
        _ => None,
    }
}

/// A preset's caps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Preset {
    height: i64,
    bitrate: u64,
}

/// Turns the request's quality name into a quality. The empty string is the
/// default, `auto`. A name the table does not hold is rejected.
pub fn parse_quality(raw: &str) -> Result<Quality, Error> {
    if raw.is_empty() {
        return Ok(QUALITY_AUTO.to_string());
    }
    if raw == QUALITY_AUTO || raw == QUALITY_ORIGINAL || quality_presets(raw).is_some() {
        return Ok(raw.to_string());
    }
    Err(Error::Invalid(format!(
        "selection: unknown quality {raw:?}: want auto, original, 1080p, 720p or 480p"
    )))
}

/// Returns the table entry for `quality`, if any. The empty string, `auto` and
/// `original` mean "no preset".
fn quality_preset(quality: &str) -> Result<Option<Preset>, Error> {
    match quality {
        "" | QUALITY_AUTO | QUALITY_ORIGINAL => Ok(None),
        other => match quality_presets(other) {
            Some(preset) => Ok(Some(preset)),
            None => Err(Error::Invalid(format!(
                "selection: unknown quality {other:?}"
            ))),
        },
    }
}

/// Explains why [`select`] asked for a transcode. It becomes the response's
/// `transcode_reason`.
pub type TranscodeReason = String;

/// The codec cannot be carried by any remux target.
pub const TRANSCODE_REASON_CODEC_UNSUPPORTED: &str = "codec_unsupported";
/// A quality preset asked for a re-encode.
pub const TRANSCODE_REASON_QUALITY: &str = "quality";
/// The source is larger than the client's limit.
pub const TRANSCODE_REASON_RESOLUTION: &str = "resolution";
/// A subtitle track must be drawn into the picture.
pub const TRANSCODE_REASON_BURN_SUBTITLE: &str = "burn_subtitle";

/// The mode of a direct play: the client reads the file's own bytes, and vod
/// takes no part. It is not one of vod's modes, because vod never serves it.
pub const MODE_DIRECT: &str = "direct";
/// The protocol of a direct play: the file over HTTP with byte ranges. It is
/// also the protocol segment of the signed link
/// (`/video/<token>/file/<fileID>/<name>`).
pub const PROTOCOL_FILE: &str = "file";

/// The containers a profile may list in `direct_containers`, in the names the
/// probe reports ([`MediaInfo::container`]). `mkv` is accepted as a spelling of
/// `matroska`.
const DIRECT_CONTAINERS: [&str; 3] = ["mp4", "matroska", "webm"];

/// The probe's name for a container spelling, or `None` for one it does not
/// know.
fn direct_container(spelling: &str) -> Option<&'static str> {
    match spelling.trim().to_lowercase().as_str() {
        "mkv" => Some("matroska"),
        other => DIRECT_CONTAINERS
            .iter()
            .copied()
            .find(|known| *known == other),
    }
}

/// What the client says it can decode. It is deliberately small: the server
/// intersects it with vod's capabilities, so it never has to mirror the
/// capability matrix.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ClientProfile {
    /// The protocols the client plays.
    pub protocols: Vec<Protocol>,
    /// The packagers the client plays.
    pub packagers: Vec<Packager>,
    /// The video codecs the client decodes.
    pub video_codecs: Vec<String>,
    /// The audio codecs the client decodes.
    pub audio_codecs: Vec<String>,
    /// The widest picture the client shows; 0 means no limit. Both limits are for
    /// a picture that lies down: for an upright one they change places.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub max_width: i64,
    /// The tallest picture the client shows; 0 means no limit.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub max_height: i64,
    /// The subtitle formats the client renders, for the automatic choice of a
    /// track in a stream. Empty: every format. See [`ClientProfile::shows`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subtitle_formats: Vec<String>,
    /// The containers the client plays as files ("mp4", "matroska" or "mkv",
    /// "webm"). A file in one of them whose selected video and audio fit the
    /// profile is played directly, without vod. Empty: never direct.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub direct_containers: Vec<String>,
    /// Per video codec, the profiles, level, bit depth and HDR formats the
    /// decoder takes. A codec with no entry has no limits beyond its name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub video_limits: Vec<VideoLimit>,
    /// Per audio codec, the most channels the client outputs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_limits: Vec<AudioLimit>,
    /// The highest bitrate the client takes, in bits per second; 0 means no
    /// limit. A file over it is transcoded with its video capped under it.
    #[serde(default, skip_serializing_if = "is_zero_i64")]
    pub max_bitrate_bps: i64,
}

fn is_zero_i64(value: &i64) -> bool {
    *value == 0
}

impl ClientProfile {
    /// Whether the client shows `track` in a stream: PGS as pictures, any text
    /// as the WebVTT that vod makes of it, and ASS also as it is.
    fn shows(&self, track: &Track) -> bool {
        let lists = |names: &[&str]| {
            self.subtitle_formats
                .iter()
                .any(|f| names.contains(&f.trim().to_lowercase().as_str()))
        };
        if self.subtitle_formats.is_empty() {
            return true;
        }
        if is_image_subtitle(track) {
            return lists(&["pgs", "hdmv_pgs_subtitle", "pgssub"]);
        }
        lists(&["vtt", "webvtt"])
            || (matches!(track.subtitle_format.as_str(), "ass" | "ssa") && lists(&["ass", "ssa"]))
    }

    /// Rejects profiles that cannot describe a real client. Unknown protocol or
    /// packager names are errors rather than silently unusable entries.
    pub fn validate(&self) -> Result<(), Error> {
        if self.protocols.is_empty() && self.direct_containers.is_empty() {
            return Err(Error::Invalid(
                "selection: profile: at least one protocol or direct container is required"
                    .to_string(),
            ));
        }
        if self.protocols.len() > MAX_LIST_LEN
            || self.direct_containers.len() > MAX_LIST_LEN
            || self.packagers.len() > MAX_LIST_LEN
            || self.video_codecs.len() > MAX_LIST_LEN
            || self.audio_codecs.len() > MAX_LIST_LEN
            || self.subtitle_formats.len() > MAX_LIST_LEN
        {
            return Err(Error::Invalid(format!(
                "selection: profile: list longer than {MAX_LIST_LEN} entries"
            )));
        }
        for protocol in &self.protocols {
            match protocol.as_str() {
                PROTOCOL_HLS | PROTOCOL_DASH => {}
                _ => {
                    return Err(Error::Invalid(format!(
                        "selection: profile: unknown protocol {protocol:?}"
                    )))
                }
            }
        }
        for packager in &self.packagers {
            match packager.as_str() {
                PACKAGER_MPEGTS | PACKAGER_FMP4 | PACKAGER_WEBM => {}
                _ => {
                    return Err(Error::Invalid(format!(
                        "selection: profile: unknown packager {packager:?}"
                    )))
                }
            }
        }
        limits::validate(&self.video_limits, &self.audio_limits, self.max_bitrate_bps)?;
        for container in &self.direct_containers {
            if direct_container(container).is_none() {
                return Err(Error::Invalid(format!(
                    "selection: profile: unknown direct container {container:?}"
                )));
            }
        }
        if self.max_width < 0 || self.max_height < 0 {
            return Err(Error::Invalid(
                "selection: profile: max dimensions must not be negative".to_string(),
            ));
        }
        if self.max_width > 16384 || self.max_height > 16384 {
            return Err(Error::Invalid(
                "selection: profile: max dimensions are implausibly large".to_string(),
            ));
        }
        for list in [
            &self.video_codecs,
            &self.audio_codecs,
            &self.subtitle_formats,
        ] {
            for value in list {
                if value.trim().is_empty() {
                    return Err(Error::Invalid(
                        "selection: profile: empty codec or format name".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The user's saved choice for one playback. An empty subtitle mode means
/// "off", matching the zero value a decoder leaves when the field is omitted.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// The audio languages to prefer, in order.
    pub audio_languages: Vec<String>,
    /// The subtitle languages to prefer, in order.
    pub subtitle_languages: Vec<String>,
    /// "", "off", "forced" or "on".
    pub subtitle_mode: String,
    /// An explicit per-file selection, supplied by the playback request.
    #[serde(skip)]
    pub subtitle_track: i64,
    /// An explicit per-file audio track (`Track.number`), supplied by the
    /// playback request. It wins over `audio_languages`; zero means none.
    #[serde(skip)]
    pub audio_track: i64,
    /// With the quality `auto`: the height of a conversion that did not keep
    /// up, supplied by the playback request. A new one is lower; zero means none.
    #[serde(skip)]
    pub below_height: i64,
}

impl Preferences {
    /// Checks the mode and keeps language lists from being unbounded.
    pub fn validate(&self) -> Result<(), Error> {
        match self.subtitle_mode.as_str() {
            "" | "off" | "forced" | "on" => {}
            other => {
                return Err(Error::Invalid(format!(
                    "selection: preferences: unknown subtitle mode {other:?}"
                )))
            }
        }
        if self.audio_languages.len() > MAX_LIST_LEN || self.subtitle_languages.len() > MAX_LIST_LEN
        {
            return Err(Error::Invalid(format!(
                "selection: preferences: language list longer than {MAX_LIST_LEN} entries"
            )));
        }
        for list in [&self.audio_languages, &self.subtitle_languages] {
            for lang in list {
                let trimmed = lang.trim();
                if trimmed.is_empty() {
                    return Err(Error::Invalid(
                        "selection: preferences: empty language".to_string(),
                    ));
                }
                if trimmed.chars().count() > MAX_LANGUAGE {
                    return Err(Error::Invalid(format!(
                        "selection: preferences: language {lang:?} is too long"
                    )));
                }
            }
        }
        Ok(())
    }
}

/// A track the client must not choose. `number` is the per-type `Track.number`
/// target URLs use.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnavailableTrack {
    /// "video", "audio" or "subtitle".
    #[serde(rename = "type")]
    pub track_type: String,
    /// The per-type track number.
    pub number: i64,
    /// Why it is unavailable.
    pub reason: String,
}

/// One reason a stream is converted, and the kind of track it is about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TrackReason {
    /// "video" or "audio".
    #[serde(rename = "type")]
    pub track_type: String,
    /// One of the transcode reasons.
    pub reason: TranscodeReason,
}

/// The result of a selection: the target to hand to can-serve/location, the
/// chosen per-type track numbers, the engine's verdict, how the stream is
/// produced and tracks that were refused before or during evaluation.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Selection {
    /// The engine target.
    pub target: Target,
    /// The chosen video track number.
    pub video: i64,
    /// The chosen audio track number.
    pub audio: i64,
    /// The chosen subtitle track number.
    pub subtitle: i64,
    /// The engine's verdict. A direct play asks the engine nothing: its
    /// verdict is a plain `ok` with mode `direct`.
    pub verdict: Verdict,
    /// "direct", "remux" or "transcode".
    pub mode: Mode,
    /// Empty for a remux, set for a transcode.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcode_reason: TranscodeReason,
    /// Every reason for a transcode, by track: `transcode_reason` names one.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub transcode_reasons: Vec<TrackReason>,
    /// `auto` took a lower height than the file's, so that the server converts
    /// it in time.
    pub lowered_for_speed: bool,
    /// Refused tracks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unavailable: Vec<UnavailableTrack>,
}

/// Reports that every viable target was refused. `reasons` is one entry per
/// track the engine could explain; `cause` keeps the last transport-level
/// failure (for example a can-serve error) for logs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CannotPlayError {
    /// The per-track reasons.
    pub reasons: Vec<UnavailableTrack>,
    /// The last engine failure's text.
    pub cause: Option<String>,
    /// In words why nothing plays, for a track outside the client's profile. It
    /// is empty when the refusal has no such cause.
    pub message: String,
}

/// Why a selection did not produce a target.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Every viable target was refused.
    CannotPlay(Box<CannotPlayError>),
    /// The answer depends on a part of the engine's ffmpeg test that still
    /// runs: ask again once it has finished.
    NotTested(FfmpegTest),
    /// The requested subtitle is not a subtitle track of the file.
    InvalidSubtitle(String),
    /// The requested audio track is not an audio track of the file.
    InvalidAudio(String),
    /// A profile, preference, quality or argument is not valid.
    Invalid(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::CannotPlay(inner) => match &inner.cause {
                Some(cause) => write!(f, "{ERR_CANNOT_PLAY}: {cause}"),
                None => f.write_str(ERR_CANNOT_PLAY),
            },
            Error::NotTested(part) => write!(f, "the ffmpeg test still runs: {part:?}"),
            Error::InvalidSubtitle(detail) => write!(f, "{ERR_INVALID_SUBTITLE}: {detail}"),
            Error::InvalidAudio(detail) => write!(f, "{ERR_INVALID_AUDIO}: {detail}"),
            Error::Invalid(detail) => f.write_str(detail),
        }
    }
}

impl std::error::Error for Error {}

/// The engine question selection asks per target, usually a method value of a
/// [`moss_vodengine::Engine`](moss_vodengine::Engine). It is synchronous, as Go's
/// `canServeFunc` is: the caller runs selection on the engine's blocking
/// thread, so each answer is available where it is asked for.
pub type CanServe<'a> =
    dyn Fn(&MediaInfo, &Target) -> moss_vodengine::Result<Verdict> + Send + Sync + 'a;

/// The only order in which remux combinations are tried. It is fixed so that
/// selection is deterministic across requests and restarts; the engine's
/// preferred target (hls+fmp4) comes first.
const TARGET_ORDER: [(&str, &str); 4] = [
    (PROTOCOL_HLS, PACKAGER_FMP4),
    (PROTOCOL_HLS, PACKAGER_MPEGTS),
    (PROTOCOL_DASH, PACKAGER_FMP4),
    (PROTOCOL_DASH, PACKAGER_WEBM),
];

/// The only order in which transcodes are tried. fMP4 is vod's preferred HLS
/// container; MPEG-TS serves clients whose profile lists nothing else.
const TRANSCODE_ORDER: [(&str, &str); 2] = [
    (PROTOCOL_HLS, PACKAGER_FMP4),
    (PROTOCOL_HLS, PACKAGER_MPEGTS),
];

/// The codec audio is converted to for any client: AAC, which every client that
/// decodes anything decodes, and the one vod's build requires.
const AUDIO_ONLY_CODEC: &str = "aac";

/// The codec surround audio is converted to for a client that names it: a
/// receiver takes it as it is, where AAC reaches it as PCM or in stereo.
const SURROUND_CODEC: &str = "eac3";

/// vod's name for the source audio as it is, beside a converted video.
const AUDIO_COPY: &str = "copy";

/// The only output codec vod's build accepts.
const TRANSCODE_VIDEO_CODEC: &str = "h264";

/// Picks tracks and a packaging for `info`, with no server-wide defaults.
pub fn select(
    info: &MediaInfo,
    caps: &Capabilities,
    profile: &ClientProfile,
    prefs: Preferences,
    quality: &str,
    burn: i64,
    can_serve: &CanServe<'_>,
) -> Result<Selection, Error> {
    select_with_defaults(
        info,
        caps,
        profile,
        prefs,
        quality,
        burn,
        can_serve,
        &Defaults::default(),
    )
}

/// Picks tracks and a packaging for `info`. `defaults` fills in what `prefs`
/// leaves open.
///
/// A file the client plays as it is (see [`ClientProfile::direct_containers`])
/// is a direct play, before any remux is tried.
///
/// `quality` is the client's request: `auto` and `original` try a remux first
/// and only transcode when no remux target is playable, `auto` at the largest
/// height the engine expects to make in time ([`Verdict::speed`]); a preset
/// transcodes at that preset and keeps the remux as a fallback. When the engine
/// advertises no transcode section, quality is ignored and selection behaves as it did before
/// transcoding existed.
///
/// `burn` is the `burn_subtitle` request: the subtitle track number to draw into
/// a transcoded picture. Zero burns nothing. A burn always forces a transcode
/// and, unlike a quality preset, has no remux fallback: dropping the subtitle
/// silently is worse than a refusal. Unknown track numbers are
/// [`Error::InvalidSubtitle`].
///
/// `prefs.audio_track`, when set, is the audio track every target carries,
/// whatever `audio_languages` and the defaults say. A number that is not an
/// audio track of the file is [`Error::InvalidAudio`].
#[allow(clippy::too_many_arguments)]
pub fn select_with_defaults(
    info: &MediaInfo,
    caps: &Capabilities,
    profile: &ClientProfile,
    prefs: Preferences,
    quality: &str,
    burn: i64,
    can_serve: &CanServe<'_>,
    defaults: &Defaults,
) -> Result<Selection, Error> {
    profile.validate()?;
    prefs.validate()?;
    let prefs = defaults.apply(prefs);
    let preset = quality_preset(quality)?;
    validate_burn_subtitle(&info.tracks, burn)?;
    validate_burn_subtitle(&info.tracks, prefs.subtitle_track)?;
    validate_audio_track(&info.tracks, prefs.audio_track)?;

    let video = choose_video(&info.tracks, profile);
    let audio = if prefs.audio_track > 0 {
        prefs.audio_track
    } else {
        let audio = choose_audio(
            &info.tracks,
            &prefs.audio_languages,
            &defaults.original_language,
            !defaults.audio_no_default_track,
        );
        let new_picture = burn > 0 || preset.is_some();
        playable_twin(info, caps, profile, (video, new_picture), audio)
    };
    let mut subtitle = choose_subtitle(info, audio, &prefs, Some(profile));
    if prefs.subtitle_track > 0 {
        subtitle = prefs.subtitle_track;
    }
    if burn > 0 {
        // The burned track is the selected subtitle, but vod refuses a target
        // that both selects and burns the same track, so target.subtitle stays 0
        // and the track is carried by the transcode spec alone.
        subtitle = burn;
    }
    let mut unavailable = image_subtitles(&info.tracks);
    if burn > 0 {
        // The burned track is served, so it is not unavailable as image-based.
        unavailable = without_track(unavailable, TRACK_SUBTITLE, burn);
    }

    let mut target = Target {
        video,
        audio,
        subtitle,
        only_selected: true,
        // The stream lists every text subtitle track, the selected one as the
        // default, so a native player (iOS fullscreen, AirPlay) can show any
        // track the viewer picks later without a new stream.
        all_subtitles: true,
        ..Target::default()
    };
    if burn > 0 || subtitle_is_served_pgs(info, subtitle) {
        // A burned track rides in the transcode spec, and a PGS track is
        // fetched in segments beside the manifest; can-serve refuses either as a selected
        // track, so neither goes into the target.
        target.subtitle = 0;
    }

    // Direct play comes first: the file as it is needs nothing from vod. A
    // quality preset or a burn-in asks for a new picture, which only a
    // transcode makes, so either one rules it out.
    if burn == 0 && preset.is_none() && direct_fits(info, profile, video, audio) {
        // The client reads the subtitle from the file, so a picture track is
        // as good a choice as a text one.
        let subtitle = if prefs.subtitle_track > 0 {
            prefs.subtitle_track
        } else {
            choose_subtitle(info, audio, &prefs, None)
        };
        target.subtitle = subtitle;
        target.protocol = PROTOCOL_FILE.to_string();
        return Ok(Selection {
            target,
            video,
            audio,
            subtitle,
            verdict: Verdict {
                ok: true,
                mode: MODE_DIRECT.to_string(),
                ..Verdict::default()
            },
            mode: MODE_DIRECT.to_string(),
            transcode_reason: String::new(),
            transcode_reasons: Vec::new(),
            lowered_for_speed: false,
            // The client reads every track from the file itself, picture
            // subtitles included, so nothing is unavailable.
            unavailable: Vec::new(),
        });
    }

    let mut picker = Picker {
        info,
        caps,
        profile,
        auto: matches!(quality, "" | QUALITY_AUTO),
        below_height: prefs.below_height,
        can_serve,
        target,
        last_err: None,
        transcode_reasons: Vec::new(),
        unavailable: unavailable.clone(),
    };

    // Burn-in is all or nothing: no remux target can draw a subtitle into the
    // picture, so a refused transcode is the final answer rather than a silent
    // fallback to a stream without subtitles.
    if burn > 0 {
        if let Some(selection) = picker.try_transcode(
            preset,
            TRANSCODE_REASON_BURN_SUBTITLE,
            video,
            audio,
            subtitle,
            burn,
        )? {
            return Ok(selection);
        }
        let mut reasons = std::mem::take(&mut picker.transcode_reasons);
        if reasons.is_empty() && caps.transcode.is_none() {
            reasons = vec![UnavailableTrack {
                track_type: TRACK_SUBTITLE.to_string(),
                number: burn,
                reason: REASON_TRANSCODE_UNAVAILABLE.to_string(),
            }];
        }
        return Err(Error::CannotPlay(Box::new(CannotPlayError {
            reasons,
            cause: picker.last_err,
            message: String::new(),
        })));
    }

    let mut transcode_tried = false;
    if preset.is_some() {
        transcode_tried = true;
        if let Some(selection) = picker.try_transcode(
            preset,
            TRANSCODE_REASON_QUALITY,
            video,
            audio,
            subtitle,
            burn,
        )? {
            return Ok(selection);
        }
    }

    // The engine can remux more than a client can decode (HEVC into fMP4, say),
    // so a remux it accepts is not proof the client plays it. When a selected
    // track is outside the profile's codecs, transcode first; if that is
    // refused, the remux below is still tried, as it was before.
    //
    // A track outside the profile is different: the client cannot play that
    // stream at all, so a remux of it is never returned. When only the audio is
    // outside, it is converted alone and the video stays a remux; the full
    // transcode follows, and a refusal of both is cannot_play.
    let audio_excluded = !audio_fits_profile(&info.tracks, audio, profile);
    // A file over the bitrate cap needs its video re-encoded, whatever its
    // codec.
    let video_excluded =
        !video_fits_profile(&info.tracks, video, profile) || bitrate_over(info, profile);
    let excluded = audio_excluded || video_excluded;
    // An unsupported codec on any track makes a codec transcode; otherwise the
    // reason names the first limit the tracks exceed.
    let mismatch = misfit_reason(info, video, audio, profile);
    if !transcode_tried && excluded {
        transcode_tried = true;
        if audio_excluded && !video_excluded {
            if let Some(selection) = picker.try_audio_transcode(video, audio, subtitle, mismatch) {
                return Ok(selection);
            }
        }
        if let Some(selection) =
            picker.try_transcode(preset, mismatch, video, audio, subtitle, burn)?
        {
            return Ok(selection);
        }
    }

    let mut remux_reasons = Vec::new();
    for (protocol, packager) in TARGET_ORDER {
        if excluded {
            break;
        }
        if !profile_allows(profile, protocol, packager) {
            continue;
        }
        if !caps_supports(caps, protocol, packager)
            || !audio_takes(&info.tracks, audio, packager, profile)
        {
            continue;
        }
        picker.target.protocol = protocol.to_string();
        picker.target.packager = packager.to_string();

        let verdict = match (can_serve)(info, &picker.target) {
            Ok(verdict) => verdict,
            Err(e) => {
                picker.last_err = Some(e.message().to_string());
                continue;
            }
        };
        if verdict.ok {
            let mut mode = verdict.mode.clone();
            if mode.is_empty() {
                mode = MODE_REMUX.to_string();
            }
            return Ok(Selection {
                target: picker.target.clone(),
                video,
                audio,
                subtitle,
                verdict,
                mode,
                transcode_reason: String::new(),
                transcode_reasons: Vec::new(),
                lowered_for_speed: false,
                unavailable: unavailable.clone(),
            });
        }
        if !verdict.tracks.is_empty() {
            remux_reasons = verdict_reasons(&info.tracks, &verdict);
        }
    }

    if !transcode_tried {
        // No packaging takes both tracks as they are. The audio alone is tried
        // first: it is the cheaper one, and the video keeps its quality.
        if let Some(selection) = picker.try_audio_transcode(video, audio, subtitle, mismatch) {
            return Ok(selection);
        }
        if let Some(selection) =
            picker.try_transcode(preset, mismatch, video, audio, subtitle, burn)?
        {
            return Ok(selection);
        }
    }

    let mut reasons = remux_reasons;
    if excluded {
        // The remux was never tried, so its reasons would be stale or empty.
        reasons = picker.transcode_reasons.clone();
    }
    if reasons.is_empty() {
        reasons = picker.transcode_reasons.clone();
    }
    if reasons.is_empty() && excluded {
        let mut reason = REASON_CODEC_UNSUPPORTED_FOR_TARGET;
        if caps.transcode.is_none() {
            reason = REASON_TRANSCODE_UNAVAILABLE;
        }
        if video_excluded {
            let mut video_reason = reason.to_string();
            if video_codec_fits(&info.tracks, video, profile) && caps.transcode.is_some() {
                video_reason = match mismatch {
                    TRANSCODE_REASON_RESOLUTION | TRANSCODE_REASON_CODEC_UNSUPPORTED => {
                        REASON_RESOLUTION_EXCEEDED.to_string()
                    }
                    limit => limit.to_string(),
                };
            }
            reasons.push(UnavailableTrack {
                track_type: TRACK_VIDEO.to_string(),
                number: video,
                reason: video_reason,
            });
        }
        if audio_excluded {
            let mut audio_reason = reason.to_string();
            if mismatch == TRANSCODE_REASON_AUDIO_CHANNELS && caps.transcode.is_some() {
                audio_reason = mismatch.to_string();
            }
            reasons.push(UnavailableTrack {
                track_type: TRACK_AUDIO.to_string(),
                number: audio,
                reason: audio_reason,
            });
        }
    }
    if reasons.is_empty() {
        reasons = unavailable;
    }
    let mut cannot = CannotPlayError {
        reasons,
        cause: picker.last_err,
        message: String::new(),
    };
    if hdr_refused(&cannot.reasons, video) {
        // The engine refused the video itself, so naming the audio codec the
        // client also lacks would point at the wrong problem.
        cannot.message = if needs_dolby_vision(info, video) {
            DOLBY_VISION_REFUSED_MESSAGE.to_string()
        } else {
            HDR_REFUSED_MESSAGE.to_string()
        };
    } else if excluded {
        cannot.message = excluded_message(
            info,
            video,
            audio,
            video_excluded,
            audio_excluded,
            caps.transcode.is_some(),
            profile,
        );
    }
    Err(Error::CannotPlay(Box::new(cannot)))
}

/// The state one selection carries across its attempts.
struct Picker<'a> {
    info: &'a MediaInfo,
    caps: &'a Capabilities,
    profile: &'a ClientProfile,
    /// The quality is `auto`: a conversion may be lower than the file.
    auto: bool,
    /// See [`Preferences::below_height`].
    below_height: i64,
    can_serve: &'a CanServe<'a>,
    target: Target,
    last_err: Option<String>,
    transcode_reasons: Vec<UnavailableTrack>,
    unavailable: Vec<UnavailableTrack>,
}

impl Picker<'_> {
    /// The presets a conversion may use, best first, and whether the first one
    /// is already lower than the file. `None` is the height of the file, or
    /// the client's limit; the number is the height that comes to.
    fn rungs(&self, preset: Option<Preset>, video: i64) -> (Vec<(i64, Option<Preset>)>, bool) {
        let limit = transcode_profile(self.profile, &self.info.tracks, video).max_height;
        let source = (self.info.tracks.iter())
            .find(|t| t.track_type == TRACK_VIDEO && t.number == video)
            .and_then(|t| t.video.as_ref())
            .map_or(0, |v| v.height);
        let full = if limit > 0 && limit < source {
            limit
        } else {
            source
        };
        if !self.auto || preset.is_some() {
            return (vec![(preset.map_or(full, |p| p.height), preset)], false);
        }
        let mut rungs = vec![(full, None)];
        rungs.extend(
            LOWER_QUALITIES
                .iter()
                .filter_map(|q| quality_presets(q))
                .filter(|p| p.height < full)
                .map(|p| (p.height, Some(p))),
        );
        let slow = if self.below_height > 0 {
            // The lowest one stays: there is nothing under it.
            let slow = rungs.iter().filter(|(h, _)| *h >= self.below_height);
            slow.count().min(rungs.len() - 1)
        } else {
            0
        };
        (rungs.split_off(slow), slow > 0)
    }

    /// Tries the transcode targets in their fixed order. A refusal stores its
    /// per-track reasons for the final answer. An answer that is not known yet
    /// is an error, not a refusal.
    fn try_transcode(
        &mut self,
        preset: Option<Preset>,
        reason: &str,
        video: i64,
        audio: i64,
        subtitle: i64,
        burn: i64,
    ) -> Result<Option<Selection>, Error> {
        // Transcoding re-encodes the selected video; without one, or with the
        // capability section absent, there is nothing to ask the engine for.
        if self.caps.transcode.is_none() || video == 0 {
            return Ok(None);
        }
        let (rungs, lowered) = self.rungs(preset, video);
        let limits = transcode_profile(self.profile, &self.info.tracks, video);
        let specs: Vec<TranscodeSpec> = rungs
            .iter()
            .map(|(_, rung)| transcode_spec(*rung, limits.clone(), burn))
            .collect();
        // HDR that the client shows stays HDR when it can. H.264 follows for a
        // refusal, which can be just an encoder without a free session.
        let hdr_order = (PROTOCOL_HLS, PACKAGER_FMP4, TRANSCODE_HEVC10);
        let order = self
            .keeps_hdr(&specs[0], video)
            .then_some(hdr_order)
            .into_iter()
            .chain(TRANSCODE_ORDER.map(|(p, k)| (p, k, TRANSCODE_VIDEO_CODEC)));
        // What the viewer or the client asked for. The bitrate of a lower rung
        // is no reason to give up the sound: it is lower for the server's sake.
        let cap = match self.profile.max_bitrate_bps {
            cap if cap > 0 => cap as u64,
            _ => preset.map_or(0, |p| p.bitrate),
        };
        for (protocol, packager, codec) in order {
            if !profile_allows(self.profile, protocol, packager)
                || !transcode_supports(self.caps, protocol, packager)
            {
                continue;
            }
            self.target.protocol = protocol.to_string();
            self.target.packager = packager.to_string();
            for (step, spec) in specs.iter().enumerate() {
                let mut spec = TranscodeSpec {
                    video_codec: codec.to_string(),
                    ..spec.clone()
                };
                self.target.audio_transcode = self
                    .copied_audio(audio, &mut spec, cap)
                    .or_else(|| self.surround_rendition(audio, &mut spec, cap));
                self.target.transcode = Some(spec);

                let verdict = match (self.can_serve)(self.info, &self.target) {
                    Ok(verdict) => verdict,
                    Err(e) => {
                        if let Some(part) = untested_part(&e) {
                            return Err(Error::NotTested(part));
                        }
                        self.last_err = Some(e.message().to_string());
                        break;
                    }
                };
                if !verdict.ok {
                    // A refusal is about the tracks: no height changes it.
                    if !verdict.tracks.is_empty() {
                        self.transcode_reasons = verdict_reasons(&self.info.tracks, &verdict);
                    }
                    break;
                }
                if step + 1 < specs.len() {
                    match verdict.speed {
                        Speed::Times(speed) | Speed::AtMost(speed) if speed < MIN_SPEED => {
                            continue;
                        }
                        Speed::Measuring => return Err(Error::NotTested(FfmpegTest::Pace)),
                        Speed::NotMeasured if rungs[step].0 > NOT_MEASURED_HEIGHT => continue,
                        // An unknown speed holds nothing else back.
                        Speed::Times(_)
                        | Speed::AtMost(_)
                        | Speed::NotMeasured
                        | Speed::Unknown => {}
                    }
                }
                let mut mode = verdict.mode.clone();
                if mode.is_empty() {
                    mode = MODE_TRANSCODE.to_string();
                }
                let unavailable = merge_unavailable(
                    self.unavailable.clone(),
                    verdict_reasons(&self.info.tracks, &verdict),
                );
                let target = self.target.clone();
                (self.target.transcode, self.target.audio_transcode) = (None, None);
                return Ok(Some(Selection {
                    target,
                    video,
                    audio,
                    subtitle,
                    verdict,
                    mode,
                    transcode_reason: reason.to_string(),
                    transcode_reasons: self.every_reason(reason, video, audio, false),
                    lowered_for_speed: lowered || step > 0,
                    // A transcode serves only the selected video and audio, so the
                    // engine's per-track reasons for the rest are informative.
                    unavailable,
                }));
            }
        }
        (self.target.transcode, self.target.audio_transcode) = (None, None);
        Ok(None)
    }

    /// Every reason for a conversion, by track. `reason` is the one selection
    /// acted on. It can be the viewer's choice or the engine's packaging, which
    /// the profile does not show; it then counts for the track that `audio_only`
    /// says is converted.
    fn every_reason(
        &self,
        reason: &str,
        video: i64,
        audio: i64,
        audio_only: bool,
    ) -> Vec<TrackReason> {
        let mut found = misfits(self.info, video, audio, self.profile);
        if !found.iter().any(|(_, known)| *known == reason) {
            let converted = if audio_only { TRACK_AUDIO } else { TRACK_VIDEO };
            found.insert(0, (converted, reason));
        }
        found
            .into_iter()
            .map(|(track_type, reason)| TrackReason {
                track_type: track_type.to_string(),
                reason: reason.to_string(),
            })
            .collect()
    }

    /// Whether a conversion of the video can keep its HDR format: the engine has
    /// the encoder, nothing is drawn into the picture, and the client plays the
    /// result. A Dolby Vision picture without an HDR10 layer has none to keep.
    fn keeps_hdr(&self, spec: &TranscodeSpec, video: i64) -> bool {
        let section = self.caps.transcode.as_ref();
        if spec.burn_subtitle != 0
            || !section.is_some_and(|t| contains_string(&t.video_codecs, TRANSCODE_HEVC10))
        {
            return false;
        }
        let source = self
            .info
            .tracks
            .iter()
            .find(|t| t.track_type == TRACK_VIDEO && t.number == video);
        let Some((track, picture)) = source.and_then(|t| Some((t, t.video.as_ref()?))) else {
            return false;
        };
        if picture.hdr.is_empty() || picture.height <= 0 || limits::needs_dolby_vision(track) {
            return false;
        }
        let (width, height) = transcode_size(picture.width, picture.height, spec.max_height);
        let output = Track {
            codec_name: "hevc".to_string(),
            codec: transcode_codecs(TRANSCODE_HEVC10, height, false),
            video: Some(VideoInfo {
                width,
                height,
                ..picture.clone()
            }),
            ..track.clone()
        };
        video_fits_profile(&[output], video, self.profile)
    }

    /// The audio beside a converted video: a copy of the source track when the
    /// client plays it as it is, or `None` for the stereo AAC vod mixes into
    /// the video's segments. A copy needs a target with separate renditions
    /// (HLS with fMP4), and under a bitrate cap at most a quarter of it, which
    /// then comes off the video's share.
    fn copied_audio(
        &self,
        audio: i64,
        spec: &mut TranscodeSpec,
        cap: u64,
    ) -> Option<AudioTranscodeSpec> {
        let track = self
            .info
            .tracks
            .iter()
            .find(|t| t.track_type == TRACK_AUDIO && t.number == audio)?;
        let served = self.caps.entries.iter().any(|entry| {
            entry.codec == track.codec_name
                && (entry.mode.is_empty() || entry.mode == MODE_REMUX)
                && entry.target.protocol == PROTOCOL_HLS
                && entry.target.packager == PACKAGER_FMP4
        });
        if self.target.packager != PACKAGER_FMP4
            || !served
            || !audio_fits_profile(&self.info.tracks, audio, self.profile)
            || !takes_packaged(track, PACKAGER_FMP4, self.profile)
            || !leave_room(self.profile, spec, cap, track.bitrate_bps)
        {
            return None;
        }
        Some(AudioTranscodeSpec {
            codec: AUDIO_COPY.to_string(),
            channels: 0,
            bitrate_bps: 0,
        })
    }

    /// The surround audio beside a converted video, when it cannot be copied:
    /// E-AC-3 with its own playlist, under the rules of a copy.
    fn surround_rendition(
        &self,
        audio: i64,
        spec: &mut TranscodeSpec,
        cap: u64,
    ) -> Option<AudioTranscodeSpec> {
        let converted = self.surround_spec(audio)?;
        (self.target.packager == PACKAGER_FMP4
            && leave_room(self.profile, spec, cap, converted.bitrate_bps))
        .then_some(converted)
    }

    /// The E-AC-3 conversion of the audio track `audio`, up to 5.1. `None` when
    /// the track or the client's limit is stereo, when the client does not name
    /// E-AC-3, or when the server has no encoder for it.
    fn surround_spec(&self, audio: i64) -> Option<AudioTranscodeSpec> {
        let listed = &self.profile.audio_codecs;
        let encodes = &self.caps.transcode.as_ref()?.audio_only;
        if listed.is_empty()
            || !codec_list_allows(listed, &[SURROUND_CODEC, "ec-3"])
            || !contains_string(encodes, SURROUND_CODEC)
        {
            return None;
        }
        let limit = limits::max_channels(&self.profile.audio_limits, SURROUND_CODEC);
        let channels = converted_channels(&self.info.tracks, audio, limit);
        (channels > 2).then(|| AudioTranscodeSpec {
            codec: SURROUND_CODEC.to_string(),
            channels,
            bitrate_bps: if channels > 5 { 640_000 } else { 448_000 },
        })
    }

    /// Converts only the selected audio to E-AC-3 or AAC and leaves the video on the remux
    /// path. It is for a client whose profile excludes the audio codec but takes
    /// the video as it is.
    fn try_audio_transcode(
        &mut self,
        video: i64,
        audio: i64,
        subtitle: i64,
        reason: &str,
    ) -> Option<Selection> {
        let transcode = self.caps.transcode.as_ref()?;
        let takes_aac = contains_string(&transcode.audio_only, AUDIO_ONLY_CODEC)
            && codec_list_allows(&self.profile.audio_codecs, &[AUDIO_ONLY_CODEC, "mp4a.40.2"]);
        let converted = self.surround_spec(audio).or_else(|| {
            let limit = limits::max_channels(&self.profile.audio_limits, AUDIO_ONLY_CODEC);
            takes_aac.then(|| audio_transcode_spec(&self.info.tracks, audio, limit))
        })?;
        if audio == 0
            || !profile_allows(self.profile, PROTOCOL_HLS, PACKAGER_FMP4)
            || !transcode_supports(self.caps, PROTOCOL_HLS, PACKAGER_FMP4)
        {
            return None;
        }
        // Go copies the target here (`t := target`) so the audio-only attempt
        // never leaves its spec on the target a later full transcode uses.
        let mut target = self.target.clone();
        target.protocol = PROTOCOL_HLS.to_string();
        target.packager = PACKAGER_FMP4.to_string();
        target.audio_transcode = Some(converted);
        let verdict = match (self.can_serve)(self.info, &target) {
            Ok(verdict) => verdict,
            Err(e) => {
                self.last_err = Some(e.message().to_string());
                return None;
            }
        };
        if !verdict.ok {
            if !verdict.tracks.is_empty() {
                self.transcode_reasons = verdict_reasons(&self.info.tracks, &verdict);
            }
            return None;
        }
        let mut mode = verdict.mode.clone();
        if mode.is_empty() {
            mode = MODE_TRANSCODE.to_string();
        }
        let unavailable = merge_unavailable(
            self.unavailable.clone(),
            verdict_reasons(&self.info.tracks, &verdict),
        );
        Some(Selection {
            target,
            video,
            audio,
            subtitle,
            verdict,
            mode,
            transcode_reason: reason.to_string(),
            transcode_reasons: self.every_reason(reason, video, audio, true),
            lowered_for_speed: false,
            unavailable,
        })
    }
}

/// Whether an audio rendition of `audio_bps` fits beside a video transcode
/// under the bitrate cap `whole` (0: there is none). With the client's own cap,
/// which counts the whole stream, the video gives up what the audio takes.
fn leave_room(
    profile: &ClientProfile,
    spec: &mut TranscodeSpec,
    whole: u64,
    audio_bps: u64,
) -> bool {
    if whole == 0 {
        return true;
    }
    if audio_bps == 0 || audio_bps > whole / 4 {
        return false;
    }
    if profile.max_bitrate_bps > 0 {
        let video = (whole - audio_bps) / 10 * 9 / 1000 * 1000;
        spec.max_bitrate_bps = spec.max_bitrate_bps.min(video);
    }
    true
}

/// The channels of a conversion of the audio track with the given number: the
/// source's up to 5.1 (stereo when the probe has none) and up to `max_channels`
/// when that is set.
fn converted_channels(tracks: &[Track], audio: i64, max_channels: i64) -> i64 {
    let channels = tracks
        .iter()
        .find(|t| t.track_type == TRACK_AUDIO && t.number == audio)
        .and_then(|t| t.audio.as_ref())
        .map(|info| info.channels)
        .filter(|channels| *channels > 0)
        .unwrap_or(2)
        .min(6);
    if max_channels > 0 {
        channels.min(max_channels)
    } else {
        channels
    }
}

/// The AAC conversion of the audio track with the given number, at a bitrate
/// that keeps AAC transparent for its layout.
fn audio_transcode_spec(tracks: &[Track], audio: i64, max_channels: i64) -> AudioTranscodeSpec {
    let channels = converted_channels(tracks, audio, max_channels);
    let bitrate: u64 = match channels {
        c if c >= 6 => 384_000,
        c if c > 2 => 256_000,
        1 => 96_000,
        _ => 128_000,
    };
    AudioTranscodeSpec {
        codec: AUDIO_ONLY_CODEC.to_string(),
        channels,
        bitrate_bps: bitrate,
    }
}

fn contains_string(list: &[String], want: &str) -> bool {
    list.iter().any(|value| value == want)
}

/// Whether a profile codec list admits a codec by any of its names. An empty
/// list filters nothing.
fn codec_list_allows(list: &[String], names: &[&str]) -> bool {
    if list.is_empty() {
        return true;
    }
    for allowed in list {
        let allowed = allowed.trim().to_lowercase();
        for name in names {
            if allowed == *name
                || (!codec_family(&allowed).is_empty()
                    && codec_family(&allowed) == codec_family(name)
                    && !codec_detailed(&allowed))
            {
                return true;
            }
        }
    }
    false
}

/// Whether the selected audio track is in the profile's codecs. No audio track
/// selected fits.
fn audio_fits_profile(tracks: &[Track], audio: i64, profile: &ClientProfile) -> bool {
    tracks_fit_profile(tracks, 0, audio, profile)
}

/// [`audio_fits_profile`] for the selected video track.
fn video_fits_profile(tracks: &[Track], video: i64, profile: &ClientProfile) -> bool {
    tracks_fit_profile(tracks, video, 0, profile)
}

/// Builds the engine request from the preset (if any), the client's own height
/// limit (taking the smaller cap) and the burn-in track. vod has no width in its
/// spec, so `max_width` cannot tighten it; an original-quality fallback has no
/// preset height and lets vod keep the source height within the profile's cap.
fn transcode_spec(preset: Option<Preset>, profile: ClientProfile, burn: i64) -> TranscodeSpec {
    let mut height = preset.map(|p| p.height).unwrap_or(0);
    if height == 0 || (profile.max_height > 0 && profile.max_height < height) {
        height = profile.max_height;
    }
    height = transcode_height(height);
    let mut bitrate = preset.map(|p| p.bitrate).unwrap_or(0);
    let cap = video_bitrate_cap(&profile);
    if cap > 0 && (bitrate == 0 || cap < bitrate) {
        bitrate = cap;
    }
    TranscodeSpec {
        video_codec: TRANSCODE_VIDEO_CODEC.to_string(),
        max_height: height,
        max_bitrate_bps: bitrate,
        burn_subtitle: burn,
    }
}

/// The video bitrate a transcode may use under the profile's
/// `max_bitrate_bps`: nine tenths of it, the rest left for audio and the
/// container. Zero is no cap.
fn video_bitrate_cap(profile: &ClientProfile) -> u64 {
    if profile.max_bitrate_bps <= 0 {
        return 0;
    }
    (profile.max_bitrate_bps as u64) / 10 * 9
}

/// Checks that `burn` names a subtitle track. Zero means "burn nothing"; any
/// other value must match a `Track.number` of a subtitle track, because vod
/// refuses a burn spec that names anything else.
fn validate_burn_subtitle(tracks: &[Track], burn: i64) -> Result<(), Error> {
    if burn == 0 {
        return Ok(());
    }
    if tracks
        .iter()
        .any(|track| track.track_type == TRACK_SUBTITLE && track.number == burn)
    {
        return Ok(());
    }
    Err(Error::InvalidSubtitle(format!(
        "{burn} is not a subtitle track"
    )))
}

/// Checks that `number` names an audio track of the file. Zero means "no
/// explicit track".
fn validate_audio_track(tracks: &[Track], number: i64) -> Result<(), Error> {
    if number == 0
        || tracks
            .iter()
            .any(|track| track.track_type == TRACK_AUDIO && track.number == number)
    {
        return Ok(());
    }
    Err(Error::InvalidAudio(format!(
        "{number} is not an audio track"
    )))
}

/// Folds a height cap into vod's valid range: even and in `[144, 4320]`. Zero
/// means "keep the source height".
fn transcode_height(height: i64) -> i64 {
    if height <= 0 {
        return 0;
    }
    let mut height = height.clamp(144, 4320);
    if height % 2 != 0 {
        height -= 1;
    }
    height
}

fn subtitle_is_served_pgs(info: &MediaInfo, number: i64) -> bool {
    info.tracks
        .iter()
        .find(|track| track.track_type == TRACK_SUBTITLE && track.number == number)
        .is_some_and(|track| is_served_pgs(&info.container, track))
}

/// Returns `list` without the entry for one track. It is used for a burned-in
/// subtitle, which `image_subtitles` would otherwise report unavailable.
fn without_track(
    mut list: Vec<UnavailableTrack>,
    track_type: &str,
    number: i64,
) -> Vec<UnavailableTrack> {
    list.retain(|entry| !(entry.track_type == track_type && entry.number == number));
    list
}

/// Appends `extra` to `base`, skipping tracks `base` already names.
fn merge_unavailable(
    mut base: Vec<UnavailableTrack>,
    extra: Vec<UnavailableTrack>,
) -> Vec<UnavailableTrack> {
    for entry in extra {
        if !base
            .iter()
            .any(|known| known.track_type == entry.track_type && known.number == entry.number)
        {
            base.push(entry);
        }
    }
    base
}

/// Whether the engine advertises this protocol/packager pair as a transcode
/// target. A missing section disables transcoding entirely.
fn transcode_supports(caps: &Capabilities, protocol: &str, packager: &str) -> bool {
    let Some(transcode) = &caps.transcode else {
        return false;
    };
    transcode
        .targets
        .iter()
        .any(|target| target.protocol == protocol && target.packager == packager)
}

/// Whether the client can play the file as it is: its container is one of the
/// profile's `direct_containers`, and the selected video and audio are in the
/// profile's codecs and limits. Subtitles do not count: a client that reads the
/// file renders or skips its subtitle tracks itself.
fn direct_fits(info: &MediaInfo, profile: &ClientProfile, video: i64, audio: i64) -> bool {
    let Some(container) = direct_container(&info.container) else {
        return false;
    };
    profile
        .direct_containers
        .iter()
        .any(|listed| direct_container(listed) == Some(container))
        && tracks_fit_profile(&info.tracks, video, audio, profile)
        && !bitrate_over(info, profile)
        && info
            .tracks
            .iter()
            .filter(|t| t.track_type == TRACK_VIDEO && t.number == video)
            .all(|t| takes_hevc_entry(t, &profile.video_codecs))
        && info
            .tracks
            .iter()
            .filter(|t| t.track_type == TRACK_AUDIO && t.number == audio)
            .all(|t| !only_in_mpegts(t, profile))
}

/// Whether the client reads the HEVC sample entry of a file it plays itself.
/// Apple's players show no picture for `hev1`, which a remux renames, so a
/// profile with only the `hvc1` spelling is one that needs that entry.
fn takes_hevc_entry(track: &Track, allowed: &[String]) -> bool {
    let head = |spelling: &str| {
        let s = spelling.trim().to_lowercase();
        s.split('.').next().unwrap_or_default().to_string()
    };
    if !matches!(head(&track.codec).as_str(), "hev1" | "dvhe") || allowed.is_empty() {
        return true;
    }
    allowed.iter().any(|entry| {
        codec_family(entry) == "hevc" && !matches!(head(entry).as_str(), "hvc1" | "dvh1")
    })
}

/// Whether the file's bitrate is over the profile's `max_bitrate_bps`. An
/// unknown bitrate fits.
fn bitrate_over(info: &MediaInfo, profile: &ClientProfile) -> bool {
    profile.max_bitrate_bps > 0
        && info.bitrate_bps > 0
        && info.bitrate_bps > profile.max_bitrate_bps as u64
}

/// Returns the first video track the profile's codecs and limits allow, falling
/// back to the first video track so a client with an incomplete profile still
/// gets a stream the engine can refuse explicitly.
fn choose_video(tracks: &[Track], profile: &ClientProfile) -> i64 {
    let mut first = 0;
    for track in tracks {
        if track.track_type != TRACK_VIDEO {
            continue;
        }
        if first == 0 {
            first = track.number;
        }
        if !codec_allowed(track, &profile.video_codecs) {
            continue;
        }
        if let Some(video) = &track.video {
            if !size_within_limits(video, profile) {
                continue;
            }
        }
        return track.number;
    }
    first
}

/// The audio track a title starts with: the first of the preferred `languages`
/// that the file has, else the language the title was made in, else the
/// container's default when `use_default` is set, else the first track. Of two
/// tracks in one language the container's default wins. A commentary, an audio
/// description or another track that is not the film's own sound is only taken
/// when the file has nothing else. The codec is not looked at here: see
/// [`playable_twin`].
fn choose_audio(tracks: &[Track], languages: &[String], original: &str, use_default: bool) -> i64 {
    let all = || tracks.iter().filter(|t| t.track_type == TRACK_AUDIO);
    let mut spoken: Vec<&Track> = all().filter(|t| !is_spoken_extra(t)).collect();
    if spoken.is_empty() {
        spoken = all().collect();
    }
    let in_language = |code: &str| {
        let mut matching = spoken
            .iter()
            .filter(|t| normalize_language(&t.language) == code);
        let first = matching.clone().next();
        matching.find(|t| t.default).or(first)
    };
    let wanted = languages.iter().map(|want| normalize_language(want));
    wanted
        .chain(languagecode::spoken_as(original))
        .find_map(|code| in_language(&code))
        .or_else(|| spoken.iter().find(|t| use_default && t.default))
        .or(spoken.first())
        .map_or(0, |track| track.number)
}

/// The audio track to play in place of `audio` when the client cannot play that
/// one as it is: the track of the same language that it can, with the most
/// channels. A disc has a TrueHD or DTS track and an AC-3 one of the same
/// sound, so the AC-3 one plays without a conversion.
///
/// `audio` stays when it plays, when nothing else does, and when its language
/// is not known: two tracks without one can be two languages. A commentary or
/// an audio description never stands in for the film's sound. Its title does not
/// always say what it is, but it is stereo: only surround sound with as many
/// channels as a conversion can keep (5.1) stands in.
fn playable_twin(
    info: &MediaInfo,
    caps: &Capabilities,
    profile: &ClientProfile,
    (video, new_picture): (i64, bool),
    audio: i64,
) -> i64 {
    // The remuxes the client opens that carry a codec.
    let remuxes = |codec: &str| {
        let codec = codec.to_string();
        caps.entries.iter().filter(move |entry| {
            entry.codec == codec
                && (entry.mode.is_empty() || entry.mode == MODE_REMUX)
                && profile_allows(profile, &entry.target.protocol, &entry.target.packager)
        })
    };
    let picture = info
        .tracks
        .iter()
        .find(|t| t.track_type == TRACK_VIDEO && t.number == video);
    let converted = new_picture
        || bitrate_over(info, profile)
        || !video_fits_profile(&info.tracks, video, profile)
        || picture.is_some_and(|t| remuxes(&t.codec_name).next().is_none());
    // The audio goes where the video goes: a converted video is HLS with fMP4,
    // and a copied one only into the packagings that carry its codec.
    let beside_video = |target: &Target| match picture {
        _ if converted => target.protocol == PROTOCOL_HLS && target.packager == PACKAGER_FMP4,
        Some(video) => remuxes(&video.codec_name).any(|entry| entry.target == *target),
        None => true,
    };
    let plays = |track: &Track| {
        (!new_picture && direct_fits(info, profile, video, track.number))
            || (audio_fits_profile(&info.tracks, track.number, profile)
                && remuxes(&track.codec_name).any(|entry| {
                    takes_packaged(track, &entry.target.packager, profile)
                        && beside_video(&entry.target)
                }))
    };
    let tracks = || info.tracks.iter().filter(|t| t.track_type == TRACK_AUDIO);
    let Some(chosen) = tracks().find(|track| track.number == audio) else {
        return audio;
    };
    let language = normalize_language(&chosen.language);
    if plays(chosen) || language.is_empty() || is_spoken_extra(chosen) {
        return audio;
    }
    let channels = |track: &Track| track.audio.as_ref().map_or(0, |a| a.channels);
    let enough = channels(chosen).clamp(3, 6);
    tracks()
        .filter(|track| normalize_language(&track.language) == language)
        .filter(|track| channels(track) >= enough && !is_spoken_extra(track) && plays(track))
        // The first of the ones with the most channels.
        .min_by_key(|track| (std::cmp::Reverse(channels(track)), track.number))
        .map_or(audio, |track| track.number)
}

/// Whether a track's title says that it is not the film's own sound. The probe
/// has no flag for it.
fn is_spoken_extra(track: &Track) -> bool {
    let title = track.title.to_lowercase();
    // Parts of words, for more than one language: commentary, Kommentar,
    // comentario; description, descriptive, Audiodeskription.
    [
        "comment",
        "kommentar",
        "coment",
        "descri",
        "deskript",
        "director",
        "narrat",
        "isolated",
        "impaired",
        "karaoke",
        "sing-along",
        "sing along",
        "music and effects",
    ]
    .iter()
    .any(|part| title.contains(part))
        || title
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| matches!(word, "ad" | "score"))
}

/// Applies the three modes. Within one match a text track wins over a PGS track
/// that vod serves raw; other image-based tracks are never returned and
/// [`select`] reports them as unavailable. A track that `stream_to` does not
/// show is not returned either. With no `stream_to` (a direct play, where the
/// client reads the file itself) the first match wins, whatever its format.
fn choose_subtitle(
    info: &MediaInfo,
    audio: i64,
    prefs: &Preferences,
    stream_to: Option<&ClientProfile>,
) -> i64 {
    let mut mode = prefs.subtitle_mode.as_str();
    if mode.is_empty() {
        mode = "off";
    }
    if mode == "off" {
        return 0;
    }
    let audio_language = language_of(&info.tracks, TRACK_AUDIO, audio);

    if mode == "foreign_only" {
        // Subtitles only when the audio is not in a subtitle language. With no
        // subtitle language there is nothing to match, so foreign_only stays off.
        if prefs.subtitle_languages.is_empty() {
            return 0;
        }
        for want in &prefs.subtitle_languages {
            if normalize_language(want) == audio_language {
                return 0;
            }
        }
        mode = "on";
    }

    if mode == "forced" {
        return first_subtitle(info, stream_to, &|track: &Track| {
            track.forced && normalize_language(&track.language) == audio_language
        });
    }

    // On: first preferred language in preference order, then track order.
    for want in &prefs.subtitle_languages {
        let want = normalize_language(want);
        let found = first_subtitle(info, stream_to, &|track: &Track| {
            normalize_language(&track.language) == want
        });
        if found != 0 {
            return found;
        }
    }
    // An explicit "on" with no language list means "any subtitle".
    if prefs.subtitle_languages.is_empty() {
        return first_subtitle(info, stream_to, &|_| true);
    }
    0
}

/// Returns the first servable subtitle track matching `matcher` that
/// `stream_to` shows, trying text tracks before PGS ones; with no `stream_to`,
/// the first match. Zero means none.
fn first_subtitle<F>(info: &MediaInfo, stream_to: Option<&ClientProfile>, matcher: &F) -> i64
where
    F: Fn(&Track) -> bool,
{
    let mut pgs = 0;
    for track in &info.tracks {
        if track.track_type != TRACK_SUBTITLE || !matcher(track) {
            continue;
        }
        let Some(client) = stream_to else {
            return track.number;
        };
        if !client.shows(track) {
            continue;
        }
        if !is_image_subtitle(track) {
            return track.number;
        }
        if pgs == 0 && is_served_pgs(&info.container, track) {
            pgs = track.number;
        }
    }
    pgs
}

/// Reports whether vod serves `track`, of a file in `container`, as picture
/// segments: a PGS track in Matroska, WebM or a transport stream. PGS in another
/// container stays unavailable.
pub fn is_served_pgs(container: &str, track: &Track) -> bool {
    matches!(container, "matroska" | "webm" | "mpegts")
        && [&track.subtitle_format, &track.codec_name]
            .iter()
            .any(|name| {
                matches!(
                    name.trim().to_lowercase().as_str(),
                    "pgs" | "hdmv_pgs_subtitle" | "pgssub"
                )
            })
}

fn language_of(tracks: &[Track], track_type: &str, number: i64) -> String {
    if number == 0 {
        return String::new();
    }
    for track in tracks {
        if track.track_type == track_type && track.number == number {
            return normalize_language(&track.language);
        }
    }
    String::new()
}

/// Reports every image-based subtitle track. They are refused by can-serve and
/// must never be part of a target.
fn image_subtitles(tracks: &[Track]) -> Vec<UnavailableTrack> {
    let mut out = Vec::new();
    for track in tracks {
        if track.track_type != TRACK_SUBTITLE || !is_image_subtitle(track) {
            continue;
        }
        out.push(UnavailableTrack {
            track_type: track.track_type.clone(),
            number: track.number,
            reason: REASON_SUBTITLE_IMAGE_BASED.to_string(),
        });
    }
    out
}

/// Covers the formats vod names in the capability matrix: PGS, VobSub and DVB.
/// `codec_name` and `subtitle_format` are both checked because probe output uses
/// different fields for Matroska and MP4.
fn is_image_subtitle(track: &Track) -> bool {
    for name in [&track.subtitle_format, &track.codec_name] {
        match name.trim().to_lowercase().as_str() {
            "pgs" | "hdmv_pgs_subtitle" | "pgssub" => return true,
            "vobsub" | "dvd_subtitle" | "dvdsub" => return true,
            "dvb_subtitle" | "dvbsub" => return true,
            _ => {}
        }
    }
    false
}

/// Whether the engine advertises any codec for this protocol/packager pair.
/// Can-serve still has the final say per track.
fn caps_supports(caps: &Capabilities, protocol: &str, packager: &str) -> bool {
    caps.entries.iter().any(|entry| {
        entry.target.protocol == protocol
            && entry.target.packager == packager
            && (entry.mode.is_empty() || entry.mode == MODE_REMUX)
    })
}

fn profile_allows(profile: &ClientProfile, protocol: &str, packager: &str) -> bool {
    profile.protocols.iter().any(|value| value == protocol)
        && profile.packagers.iter().any(|value| value == packager)
}

fn verdict_reasons(tracks: &[Track], verdict: &Verdict) -> Vec<UnavailableTrack> {
    let mut out = Vec::new();
    for track_verdict in &verdict.tracks {
        if track_verdict.served || track_verdict.reason.is_empty() {
            continue;
        }
        let Some(track) = tracks
            .iter()
            .find(|track| track.index == track_verdict.index)
        else {
            continue;
        };
        out.push(UnavailableTrack {
            track_type: track.track_type.clone(),
            number: track.number,
            reason: track_verdict.reason.clone(),
        });
    }
    out
}

/// Whether the selected video and audio tracks are in the codecs the profile
/// lists. An empty list filters nothing, and track 0 means none was selected.
fn tracks_fit_profile(tracks: &[Track], video: i64, audio: i64, profile: &ClientProfile) -> bool {
    for track in tracks {
        if track.track_type == TRACK_VIDEO && track.number == video {
            if !codec_allowed(track, &profile.video_codecs)
                || !video_within_limits(track, profile)
                || limits::video_misfit(track, &profile.video_limits).is_some()
            {
                return false;
            }
        } else if track.track_type == TRACK_AUDIO
            && track.number == audio
            && (!codec_allowed(track, &profile.audio_codecs)
                || limits::audio_misfit(track, &profile.audio_limits).is_some())
        {
            return false;
        }
    }
    true
}

/// Matches either the RFC 6381 `codec` or the short `codec_name`, so a profile
/// can say "h264" or "avc1.640028". An empty list means "no filter".
fn codec_allowed(track: &Track, allowed: &[String]) -> bool {
    if allowed.is_empty() {
        return true;
    }
    let name = track.codec_name.trim().to_lowercase();
    let full = track.codec.trim().to_lowercase();
    for entry in allowed {
        let entry = entry.trim().to_lowercase();
        if entry.is_empty() {
            continue;
        }
        if entry == name || entry == full {
            return true;
        }
        if !full.is_empty()
            && (full.starts_with(&format!("{entry}.")) || entry.starts_with(&format!("{full}.")))
        {
            return true;
        }
        if same_codec_family(&entry, &name, &full) {
            return true;
        }
    }
    false
}

/// MP3's object type and audio object type in the name HLS has for it in
/// MPEG-TS, `mp4a.40.34`.
const MP3_IN_TS: &str = "40.34";

/// Whether the client plays the track in the packager's segments.
fn takes_packaged(track: &Track, packager: &str, profile: &ClientProfile) -> bool {
    packager == PACKAGER_MPEGTS || !only_in_mpegts(track, profile)
}

/// Whether the client plays the track in MPEG-TS and nowhere else. Apple's
/// players are silent with MP3 in fMP4 and in a file. Their profile says it by
/// listing MP3 under its MPEG-TS name alone.
fn only_in_mpegts(track: &Track, profile: &ClientProfile) -> bool {
    codec_family(&track.codec_name) == "mp3"
        && !profile.audio_codecs.is_empty()
        && !profile
            .audio_codecs
            .iter()
            .any(|entry| codec_family(entry) == "mp3" && !entry.trim().ends_with(MP3_IN_TS))
}

/// [`takes_packaged`] for the audio track with the given number, if there is one.
fn audio_takes(tracks: &[Track], audio: i64, packager: &str, profile: &ClientProfile) -> bool {
    tracks
        .iter()
        .filter(|t| t.track_type == TRACK_AUDIO && t.number == audio)
        .all(|t| takes_packaged(t, packager, profile))
}

/// Maps the spellings clients use to the short name vod's probe reports. The
/// head of an RFC 6381 string (the part before the first dot) is looked up here;
/// "mp4a" is resolved by its object type in [`codec_family`].
fn codec_families(head: &str) -> &'static str {
    match head {
        "h264" | "avc" | "avc1" | "avc3" => "h264",
        "hevc" | "h265" | "hvc1" | "hev1" | "dvh1" | "dvhe" => "hevc",
        "av1" | "av01" => "av1",
        "vp8" => "vp8",
        "vp9" | "vp09" => "vp9",
        "mpeg2video" | "mpeg2" => "mpeg2",
        "mpeg4" => "mpeg4",
        "vc1" | "vc-1" => "vc1",
        "aac" => "aac",
        "mp3" => "mp3",
        "ac3" | "ac-3" => "ac3",
        "eac3" | "ec-3" | "ec3" | "e-ac-3" => "eac3",
        "dts" | "dca" | "dtsc" | "dtse" | "dtsh" | "dtsl" => "dts",
        "truehd" | "mlpa" => "truehd",
        "flac" => "flac",
        "opus" => "opus",
        "vorbis" => "vorbis",
        _ => "",
    }
}

/// Whether moss knows the codec a client names (`hevc`, `avc1.640028`,
/// `ec-3`): a [`VideoLimit`] or [`AudioLimit`] must name one.
pub fn known_codec(spelling: &str) -> bool {
    !codec_family(spelling).is_empty()
}

/// The short codec name behind a client or probe spelling, or `""` when the
/// spelling is not one it knows.
pub fn codec_family(spelling: &str) -> &'static str {
    let s = spelling.trim().to_lowercase().replace("h.26", "h26");
    let (head, rest) = match s.split_once('.') {
        Some((head, rest)) => (head, rest),
        None => (s.as_str(), ""),
    };
    if head == "mp4a" {
        let object_type = rest.split('.').next().unwrap_or("");
        return match object_type {
            "40" if rest == MP3_IN_TS => "mp3",
            "" | "40" => "aac",
            "69" | "6b" => "mp3",
            "a5" => "ac3",
            "a6" => "eac3",
            _ => "",
        };
    }
    codec_families(head)
}

/// Whether a spelling carries profile or level detail ("hvc1.1.6.L93.B0"), which
/// is a limit and not just a codec name. An mp4a string names its codec by its
/// object type, so "mp4a.69" is not detailed.
fn codec_detailed(spelling: &str) -> bool {
    let s = spelling.trim().to_lowercase().replace("h.26", "h26");
    let Some((head, rest)) = s.split_once('.') else {
        return false;
    };
    !(head == "mp4a" && !rest.contains('.'))
}

/// Whether a profile entry names the track's codec under another spelling. An
/// entry with profile or level detail still has to match the probe's own string
/// exactly (the callers check that), unless the probe has no detail to compare
/// it with (vp9 and opus carry none).
fn same_codec_family(entry: &str, name: &str, full: &str) -> bool {
    let family = codec_family(entry);
    if family.is_empty() || (family != codec_family(name) && family != codec_family(full)) {
        return false;
    }
    !codec_detailed(entry) || !codec_detailed(full)
}

/// Uses the same canonical track codes as the series inventory.
fn normalize_language(lang: &str) -> String {
    languagecode::normalize(lang)
}

/// The [`UnavailableTrack`] reason for a video larger than the profile's
/// `max_width` or `max_height` when no downscale was available.
pub const REASON_RESOLUTION_EXCEEDED: &str = "resolution_exceeded";

/// Why the selected tracks do not fit the profile, as a transcode reason: a
/// codec outside the lists on either track first, then the video's size, then
/// the first codec limit the video exceeds, the audio's channels, and last the
/// file's bitrate. A fit answers `codec_unsupported`, the reason a transcode
/// had before there were limits.
fn misfit_reason(
    info: &MediaInfo,
    video: i64,
    audio: i64,
    profile: &ClientProfile,
) -> &'static str {
    let misfits = misfits(info, video, audio, profile);
    let codec = |(_, reason): &&(_, &str)| *reason == TRANSCODE_REASON_CODEC_UNSUPPORTED;
    misfits
        .iter()
        .find(codec)
        .or(misfits.first())
        .map_or(TRANSCODE_REASON_CODEC_UNSUPPORTED, |(_, reason)| reason)
}

/// What of the selected tracks is outside the profile, by the kind of track:
/// the video first, then the audio, then the bitrate of the file, which only a
/// new video can lower.
fn misfits(
    info: &MediaInfo,
    video: i64,
    audio: i64,
    profile: &ClientProfile,
) -> Vec<(&'static str, &'static str)> {
    let selected = |track_type: &str, number: i64| {
        info.tracks
            .iter()
            .find(|track| track.track_type == track_type && track.number == number)
    };
    let mut out = Vec::new();
    if let Some(track) = selected(TRACK_VIDEO, video) {
        if !codec_allowed(track, &profile.video_codecs) {
            out.push((TRACK_VIDEO, TRANSCODE_REASON_CODEC_UNSUPPORTED));
        }
        if !video_within_limits(track, profile) {
            out.push((TRACK_VIDEO, TRANSCODE_REASON_RESOLUTION));
        }
        let limit = limits::video_misfit(track, &profile.video_limits);
        out.extend(limit.map(|reason| (TRACK_VIDEO, reason)));
    }
    if let Some(track) = selected(TRACK_AUDIO, audio) {
        if !codec_allowed(track, &profile.audio_codecs) {
            out.push((TRACK_AUDIO, TRANSCODE_REASON_CODEC_UNSUPPORTED));
        }
        let limit = limits::audio_misfit(track, &profile.audio_limits);
        out.extend(limit.map(|reason| (TRACK_AUDIO, reason)));
    }
    if bitrate_over(info, profile) {
        out.push((TRACK_VIDEO, TRANSCODE_REASON_BITRATE));
    }
    out
}

/// Whether the selected video's codec is in the profile, whatever its size.
fn video_codec_fits(tracks: &[Track], video: i64, profile: &ClientProfile) -> bool {
    for track in tracks {
        if track.track_type == TRACK_VIDEO && track.number == video {
            return codec_allowed(track, &profile.video_codecs);
        }
    }
    true
}

/// The 422 message when the engine refused the selected HDR video because it
/// has no working tone-map chain to convert it to SDR.
const HDR_REFUSED_MESSAGE: &str =
    "This file's video is HDR, and the server can't tone-map it to SDR for this client.";

/// The same for Dolby Vision without a compatible base layer, which needs a
/// chain that applies its metadata.
const DOLBY_VISION_REFUSED_MESSAGE: &str =
    "This file's video is Dolby Vision, which this device can't show in the right colours, \
     and the server can't convert it.";

/// Whether only a Dolby Vision decoder shows video track `video`
/// right.
pub fn needs_dolby_vision(info: &MediaInfo, video: i64) -> bool {
    info.tracks.iter().any(|track| {
        track.track_type == TRACK_VIDEO
            && track.number == video
            && limits::needs_dolby_vision(track)
    })
}

/// Whether the engine refused the selected video for want of a tone-map chain.
fn hdr_refused(reasons: &[UnavailableTrack], video: i64) -> bool {
    reasons.iter().any(|r| {
        r.track_type == TRACK_VIDEO
            && r.number == video
            && r.reason == moss_vodengine::REASON_HDR_UNSUPPORTED
    })
}

/// Says why a stream that the client cannot decode or show was refused rather
/// than remuxed: which codec, size or limit, and whether the server could have
/// converted it. Each excluded track is named, so a refusal of both says both.
fn excluded_message(
    info: &MediaInfo,
    video: i64,
    audio: i64,
    video_excluded: bool,
    audio_excluded: bool,
    transcode_on: bool,
    profile: &ClientProfile,
) -> String {
    let mut parts = Vec::new();
    for track in &info.tracks {
        if video_excluded && track.track_type == TRACK_VIDEO && track.number == video {
            let size = track
                .video
                .as_ref()
                .filter(|_| !video_within_limits(track, profile));
            let limit = limits::video_misfit(track, &profile.video_limits);
            parts.push(if !codec_allowed(track, &profile.video_codecs) {
                format!(
                    "video {} isn't supported by this client",
                    codec_label(track)
                )
            } else if let Some(size) = size {
                format!(
                    "video is {}x{}, larger than the {} this client can show",
                    size.width,
                    size.height,
                    limit_label(profile)
                )
            } else if let Some(limit) = limit {
                limit_phrase(track, limit)
            } else if bitrate_over(info, profile) {
                format!(
                    "bitrate is {}, over this client's limit of {}",
                    mbps(info.bitrate_bps),
                    mbps(profile.max_bitrate_bps as u64)
                )
            } else {
                format!(
                    "video {} isn't supported by this client",
                    codec_label(track)
                )
            });
        } else if audio_excluded && track.track_type == TRACK_AUDIO && track.number == audio {
            if limits::audio_misfit(track, &profile.audio_limits).is_some()
                && codec_allowed(track, &profile.audio_codecs)
            {
                let channels = track.audio.as_ref().map(|a| a.channels).unwrap_or(0);
                parts.push(format!(
                    "audio has {channels} channels, more than this client plays"
                ));
            } else {
                parts.push(format!(
                    "audio {} isn't supported by this client",
                    codec_label(track)
                ));
            }
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    let what = parts.join(" and its ");
    if transcode_on {
        format!("This file's {what}, and the server couldn't convert it.")
    } else {
        format!("This file's {what}, and transcoding is turned off on the server.")
    }
}

/// Words a codec limit the video exceeds, after "This file's ".
fn limit_phrase(track: &Track, limit: &str) -> String {
    let detail = limits::video_detail(&track.codec);
    let codec = codec_label(track);
    match limit {
        TRANSCODE_REASON_CODEC_PROFILE => format!(
            "video is {codec} in the {} profile, which this client can't decode",
            detail.profile.unwrap_or_default()
        ),
        TRANSCODE_REASON_CODEC_LEVEL => {
            let level = detail.level.unwrap_or_default();
            format!(
                "video is {codec} at level {}.{}, above what this client decodes",
                level / 10,
                level % 10
            )
        }
        TRANSCODE_REASON_BIT_DEPTH => format!(
            "video is {}-bit, deeper than this client decodes",
            detail.bit_depth.unwrap_or_default()
        ),
        _ => {
            let hdr = track.video.as_ref().map(|v| v.hdr.as_str()).unwrap_or("");
            let name = match hdr {
                "hdr10" => "HDR10",
                "hlg" => "HLG",
                "dolby_vision" => "Dolby Vision",
                other => other,
            };
            format!("video is in {name}, which this client can't show")
        }
    }
}

/// A bitrate in megabits per second, one decimal.
fn mbps(bps: u64) -> String {
    format!("{:.1} Mbps", bps as f64 / 1_000_000.0)
}

/// Words the profile's size limit: "1920x1080", or one side when only one is
/// set.
fn limit_label(profile: &ClientProfile) -> String {
    if profile.max_width > 0 && profile.max_height > 0 {
        format!("{}x{}", profile.max_width, profile.max_height)
    } else if profile.max_width > 0 {
        format!("{} pixels wide", profile.max_width)
    } else {
        format!("{} pixels tall", profile.max_height)
    }
}

fn codec_label(track: &Track) -> String {
    let mut name = track.codec_name.as_str();
    if name.is_empty() {
        name = track.codec.as_str();
    }
    if name.is_empty() {
        return "codec".to_string();
    }
    format!("{name} codec")
}

/// Whether the track fits the profile's `max_width` and `max_height`. A track the
/// probe gave no size for is taken to fit.
fn video_within_limits(track: &Track, profile: &ClientProfile) -> bool {
    let Some(video) = &track.video else {
        return true;
    };
    size_within_limits(video, profile)
}

/// Whether a picture fits the largest one a client takes. That is stated lying
/// down, and a decoder takes an upright picture (a film of a phone) of the same
/// size too: its long side counts as the width.
fn size_within_limits(video: &VideoInfo, profile: &ClientProfile) -> bool {
    let width = video.width.max(video.height);
    let height = video.width.min(video.height);
    (profile.max_width <= 0 || width <= profile.max_width)
        && (profile.max_height <= 0 || height <= profile.max_height)
}

/// The profile with `max_height` set so that a transcode of the selected video
/// fits both limits: vod's spec has a height cap and no width, so the limit
/// across the picture is turned into the height that keeps the aspect. The two
/// limits change places for an upright picture ([`size_within_limits`]).
fn transcode_profile(profile: &ClientProfile, tracks: &[Track], video: i64) -> ClientProfile {
    let mut tightened = profile.clone();
    let picture = tracks
        .iter()
        .filter(|track| track.track_type == TRACK_VIDEO && track.number == video)
        .find_map(|track| track.video.as_ref())
        .filter(|picture| picture.width > 0 && picture.height > 0);
    let Some(picture) = picture else {
        return tightened;
    };
    let (across, tall) = if picture.height > picture.width {
        (profile.max_height, profile.max_width)
    } else {
        (profile.max_width, profile.max_height)
    };
    tightened.max_height = tall;
    if across > 0 && picture.width > across {
        let height = across * picture.height / picture.width;
        if tall <= 0 || height < tall {
            tightened.max_height = height;
        }
    }
    tightened
}

#[cfg(test)]
mod tests;
