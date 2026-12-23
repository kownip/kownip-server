//! MediaInfo token values (`MediaInfoFormatter.cs` in both apps) and the
//! language helpers (`GetLanguagesToken`, Radarr `IsoLanguages`).

use std::collections::HashMap;
use std::sync::LazyLock;

use super::clean::blank;
use super::pattern::Flavour;
use super::MediaFacts;

/// `HdrFormat` as the apps store it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hdr {
    None,
    Unknown,
    Pq10,
    Hdr10,
    Hdr10Plus,
    Hlg10,
    DolbyVision,
    DolbyVisionHdr10,
    DolbyVisionHdr10Plus,
    DolbyVisionHlg,
    DolbyVisionSdr,
}

/// Reads the probe's free-text HDR description ("Dolby Vision / HDR10",
/// "HDR10+", "HLG", "PQ", "SDR"...). Anything else that is not blank is an
/// unknown HDR format.
pub(crate) fn parse_hdr(text: Option<&str>) -> Hdr {
    let Some(t) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Hdr::None;
    };
    // The probe's own names have underscores (`dolby_vision_hdr10`).
    let t = t.to_lowercase().replace('_', " ");
    let words: Vec<&str> = t
        .split(|c: char| !(c.is_alphanumeric() || c == '+'))
        .filter(|w| !w.is_empty())
        .collect();
    let has = |w: &str| words.contains(&w);
    let plus = t.contains("hdr10+") || t.contains("hdr10plus") || t.contains("hdr10 plus");
    let hdr10 = has("hdr10") || plus;
    let hlg = has("hlg") || has("hlg10");
    let sdr = has("sdr");
    let pq = has("pq") || has("pq10") || has("smpte2084");
    let dv = t.contains("dolby vision") || t.contains("dolbyvision") || has("dv") || has("dovi");
    if dv {
        return if plus {
            Hdr::DolbyVisionHdr10Plus
        } else if hdr10 {
            Hdr::DolbyVisionHdr10
        } else if hlg {
            Hdr::DolbyVisionHlg
        } else if sdr {
            Hdr::DolbyVisionSdr
        } else {
            Hdr::DolbyVision
        };
    }
    if plus {
        Hdr::Hdr10Plus
    } else if hdr10 {
        Hdr::Hdr10
    } else if hlg {
        Hdr::Hlg10
    } else if pq {
        Hdr::Pq10
    } else if sdr || t == "none" {
        Hdr::None
    } else {
        Hdr::Unknown
    }
}

/// `FormatVideoDynamicRange`.
pub(crate) fn dynamic_range(m: &MediaFacts) -> &'static str {
    if parse_hdr(m.hdr_format.as_deref()) == Hdr::None {
        ""
    } else {
        "HDR"
    }
}

/// `FormatVideoDynamicRangeType` (MediaInfoFormatter.cs:301-321). Radarr has
/// no `Unknown` arm.
pub(crate) fn dynamic_range_type(m: &MediaFacts, flavour: Flavour) -> &'static str {
    match parse_hdr(m.hdr_format.as_deref()) {
        Hdr::DolbyVision => "DV",
        Hdr::DolbyVisionHdr10 => "DV HDR10",
        Hdr::DolbyVisionHdr10Plus => "DV HDR10Plus",
        Hdr::DolbyVisionHlg => "DV HLG",
        Hdr::DolbyVisionSdr => "DV SDR",
        Hdr::Hdr10 => "HDR10",
        Hdr::Hdr10Plus => "HDR10Plus",
        Hdr::Hlg10 => "HLG",
        Hdr::Pq10 => "PQ",
        Hdr::Unknown if flavour == Flavour::Sonarr => "HDR",
        Hdr::Unknown | Hdr::None => "",
    }
}

/// Media-file extensions `RemoveFileExtension` strips from a scene name.
const MEDIA_EXTENSIONS: &[&str] = &[
    ".mkv", ".mp4", ".avi", ".m4v", ".ts", ".m2ts", ".wmv", ".webm", ".mov", ".mpg", ".mpeg",
    ".flv", ".divx", ".xvid", ".ogm", ".vob", ".iso", ".img", ".strm", ".par2", ".nzb",
];

/// `GetSceneNameMatch`: the first token found in the scene name, else the last.
fn scene_match(scene: &str, tokens: &[&'static str]) -> String {
    let mut s = scene.to_string();
    if let Some(dot) = s.rfind('.') {
        if MEDIA_EXTENSIONS.contains(&s[dot..].to_lowercase().as_str()) {
            s.truncate(dot);
        }
    }
    let lower = s.to_lowercase();
    tokens
        .iter()
        .find(|t| lower.contains(&t.to_lowercase()))
        .or(tokens.last())
        .map(|t| t.to_string())
        .unwrap_or_default()
}

/// `FormatVideoCodec` (MediaInfoFormatter.cs:156-267). `scene` is the scene
/// name, else the file name.
pub(crate) fn video_codec(m: &MediaFacts, scene: &str, flavour: Flavour) -> String {
    let Some(format) = m.video_codec.as_deref().map(str::trim) else {
        return String::new();
    };
    if format.is_empty() {
        return String::new();
    }
    let id = m.video_codec_id.as_deref().unwrap_or("");
    let sonarr = flavour == Flavour::Sonarr;
    if id == "x264" {
        return "x264".into();
    }
    if format == "h264" {
        return scene_match(scene, &["AVC", "x264", "h264"]);
    }
    if id == "x265" {
        return "x265".into();
    }
    if format == "hevc" {
        return scene_match(scene, &["HEVC", "x265", "h265"]);
    }
    if sonarr && id == "x266" {
        return "x266".into();
    }
    if sonarr && format == "vvc" {
        return scene_match(scene, &["VVC", "x266", "h266"]);
    }
    match format {
        "mpeg2video" => return "MPEG2".into(),
        "mpeg1video" => return "MPEG".into(),
        _ => {}
    }
    if format == "mpeg4" || format.contains("msmpeg4") {
        let upper = id.to_uppercase();
        if upper == "XVID" {
            return "XviD".into();
        }
        if id == "DIV3" || id == "DX50" || upper == "DIVX" {
            return "DivX".into();
        }
        return String::new();
    }
    match format {
        "vc1" => return "VC1".into(),
        "av1" => return "AV1".into(),
        _ => {}
    }
    if format.contains("vp6") {
        return "VP6".into();
    }
    match format {
        "vp7" | "vp8" | "vp9" => format.to_uppercase(),
        "wmv1" | "wmv2" | "wmv3" => "WMV".into(),
        "qtrle" | "rpza" | "rv10" | "rv20" | "rv30" | "rv40" | "cinepak" | "rawvideo"
        | "msvideo1" => String::new(),
        other => other.to_string(),
    }
}

/// `FormatAudioCodec` (MediaInfoFormatter.cs:32-154) for the primary stream.
pub(crate) fn audio_codec(m: &MediaFacts) -> String {
    let Some(format) = m.audio_codec.as_deref().map(str::trim) else {
        return String::new();
    };
    if format.is_empty() {
        return String::new();
    }
    let id = m.audio_codec_id.as_deref().unwrap_or("");
    let profile = m.audio_profile.as_deref().unwrap_or("");
    if id == "thd+" {
        return "TrueHD Atmos".into();
    }
    match format {
        "truehd" if profile == "Dolby TrueHD + Dolby Atmos" => return "TrueHD Atmos".into(),
        "truehd" => return "TrueHD".into(),
        "flac" => return "FLAC".into(),
        "dts" => {
            return match profile {
                "DTS:X" | "DTS-HD MA + DTS:X" | "DTS-HD MA + DTS:X IMAX" => "DTS-X",
                "DTS-HD MA" | "DTS-ES" | "DTS-HD HRA" | "DTS Express" | "DTS 96/24" => profile,
                _ => "DTS",
            }
            .into();
        }
        _ => {}
    }
    if id == "ec+3" {
        return "EAC3 Atmos".into();
    }
    match format {
        "eac3" if profile == "Dolby Digital Plus + Dolby Atmos" => "EAC3 Atmos".into(),
        "eac3" => "EAC3".into(),
        "ac3" => "AC3".into(),
        "aac" if id == "A_AAC/MPEG4/LC/SBR" => "HE-AAC".into(),
        "aac" => match profile {
            "HE-AAC" | "xHE-AAC" => profile.into(),
            _ => "AAC".into(),
        },
        "mp3" => "MP3".into(),
        "mp2" => "MP2".into(),
        "opus" => "Opus".into(),
        f if f.starts_with("pcm_") || f.starts_with("adpcm_") => "PCM".into(),
        "vorbis" => "Vorbis".into(),
        "wmav1" | "wmav2" | "wmapro" => "WMA".into(),
        other => other.to_string(),
    }
}

/// `FormatAudioChannels` formatted `F1`. The apps prefer the stream's channel
/// layout (`^\d\.\d`) and fall back to the count; moss stores only the count,
/// so the count is read as FFmpeg's default layout for it (1 mono, 2 stereo,
/// 3 "2.1", 4 "4.0", 5 "5.0", 6 "5.1", 7 "6.1", 8 "7.1"). `mono` and
/// `stereo` do not match the layout regex, so they fall back to the count.
pub(crate) fn audio_channels(m: &MediaFacts) -> String {
    match m.audio_channels.unwrap_or(0) {
        0 => String::new(),
        3 => "2.1".into(),
        4 => "4.0".into(),
        5 => "5.0".into(),
        6 => "5.1".into(),
        7 => "6.1".into(),
        8 => "7.1".into(),
        n => format!("{n}.0"),
    }
}

/// `VideoBitDepth`, `8` when unknown.
pub(crate) fn bit_depth(m: &MediaFacts) -> String {
    match m.bit_depth {
        Some(n) if n > 0 => n.to_string(),
        _ => "8".into(),
    }
}

/// `Iso639BTMap` (S-FNB:90-113); Radarr adds `khk` and `mvf` (R-FNB:83-84).
fn bt_map(code: &str, flavour: Flavour) -> Option<&'static str> {
    Some(match code {
        "alb" => "sqi",
        "arm" => "hye",
        "baq" => "eus",
        "bur" => "mya",
        "chi" => "zho",
        "cze" => "ces",
        "dut" => "nld",
        "fre" => "fra",
        "geo" => "kat",
        "ger" => "deu",
        "gre" => "ell",
        "gsw" => "deu",
        "ice" => "isl",
        "mac" => "mkd",
        "mao" => "mri",
        "may" => "msa",
        "per" => "fas",
        "rum" => "ron",
        "slo" => "slk",
        "tib" => "bod",
        "wel" => "cym",
        "khk" | "mvf" if flavour == Flavour::Radarr => "mon",
        _ => return None,
    })
}

/// ISO 639-1 codes with their ISO 639-2/T code: what .NET `CultureInfo`
/// resolves to `TwoLetterISOLanguageName`.
#[rustfmt::skip]
const ISO639: &[(&str, &str)] = &[
    ("aa", "aar"), ("ab", "abk"), ("ae", "ave"), ("af", "afr"), ("ak", "aka"), ("am", "amh"),
    ("an", "arg"), ("ar", "ara"), ("as", "asm"), ("av", "ava"), ("ay", "aym"), ("az", "aze"),
    ("ba", "bak"), ("be", "bel"), ("bg", "bul"), ("bi", "bis"), ("bm", "bam"), ("bn", "ben"),
    ("bo", "bod"), ("br", "bre"), ("bs", "bos"), ("ca", "cat"), ("ce", "che"), ("ch", "cha"),
    ("co", "cos"), ("cr", "cre"), ("cs", "ces"), ("cu", "chu"), ("cv", "chv"), ("cy", "cym"),
    ("da", "dan"), ("de", "deu"), ("dv", "div"), ("dz", "dzo"), ("ee", "ewe"), ("el", "ell"),
    ("en", "eng"), ("eo", "epo"), ("es", "spa"), ("et", "est"), ("eu", "eus"), ("fa", "fas"),
    ("ff", "ful"), ("fi", "fin"), ("fj", "fij"), ("fo", "fao"), ("fr", "fra"), ("fy", "fry"),
    ("ga", "gle"), ("gd", "gla"), ("gl", "glg"), ("gn", "grn"), ("gu", "guj"), ("gv", "glv"),
    ("ha", "hau"), ("he", "heb"), ("hi", "hin"), ("ho", "hmo"), ("hr", "hrv"), ("ht", "hat"),
    ("hu", "hun"), ("hy", "hye"), ("hz", "her"), ("ia", "ina"), ("id", "ind"), ("ie", "ile"),
    ("ig", "ibo"), ("ii", "iii"), ("ik", "ipk"), ("io", "ido"), ("is", "isl"), ("it", "ita"),
    ("iu", "iku"), ("ja", "jpn"), ("jv", "jav"), ("ka", "kat"), ("kg", "kon"), ("ki", "kik"),
    ("kj", "kua"), ("kk", "kaz"), ("kl", "kal"), ("km", "khm"), ("kn", "kan"), ("ko", "kor"),
    ("kr", "kau"), ("ks", "kas"), ("ku", "kur"), ("kv", "kom"), ("kw", "cor"), ("ky", "kir"),
    ("la", "lat"), ("lb", "ltz"), ("lg", "lug"), ("li", "lim"), ("ln", "lin"), ("lo", "lao"),
    ("lt", "lit"), ("lu", "lub"), ("lv", "lav"), ("mg", "mlg"), ("mh", "mah"), ("mi", "mri"),
    ("mk", "mkd"), ("ml", "mal"), ("mn", "mon"), ("mr", "mar"), ("ms", "msa"), ("mt", "mlt"),
    ("my", "mya"), ("na", "nau"), ("nb", "nob"), ("nd", "nde"), ("ne", "nep"), ("ng", "ndo"),
    ("nl", "nld"), ("nn", "nno"), ("no", "nor"), ("nr", "nbl"), ("nv", "nav"), ("ny", "nya"),
    ("oc", "oci"), ("oj", "oji"), ("om", "orm"), ("or", "ori"), ("os", "oss"), ("pa", "pan"),
    ("pi", "pli"), ("pl", "pol"), ("ps", "pus"), ("pt", "por"), ("qu", "que"), ("rm", "roh"),
    ("rn", "run"), ("ro", "ron"), ("ru", "rus"), ("rw", "kin"), ("sa", "san"), ("sc", "srd"),
    ("sd", "snd"), ("se", "sme"), ("sg", "sag"), ("si", "sin"), ("sk", "slk"), ("sl", "slv"),
    ("sm", "smo"), ("sn", "sna"), ("so", "som"), ("sq", "sqi"), ("sr", "srp"), ("ss", "ssw"),
    ("st", "sot"), ("su", "sun"), ("sv", "swe"), ("sw", "swa"), ("ta", "tam"), ("te", "tel"),
    ("tg", "tgk"), ("th", "tha"), ("ti", "tir"), ("tk", "tuk"), ("tl", "tgl"), ("tn", "tsn"),
    ("to", "ton"), ("tr", "tur"), ("ts", "tso"), ("tt", "tat"), ("tw", "twi"), ("ty", "tah"),
    ("ug", "uig"), ("uk", "ukr"), ("ur", "urd"), ("uz", "uzb"), ("ve", "ven"), ("vi", "vie"),
    ("vo", "vol"), ("wa", "wln"), ("wo", "wol"), ("xh", "xho"), ("yi", "yid"), ("yo", "yor"),
    ("za", "zha"), ("zh", "zho"), ("zu", "zul"),
];

static THREE_TO_TWO: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| ISO639.iter().map(|(two, three)| (*three, *two)).collect());

/// `new CultureInfo(token).TwoLetterISOLanguageName.ToUpper()`, or `None`
/// when the code is not a language .NET knows (the C# keeps the original).
fn two_letter(token: &str, flavour: Flavour) -> Option<String> {
    let lower = token.to_lowercase();
    let code = bt_map(&lower, flavour).unwrap_or(&lower);
    let base = code.split(['-', '_']).next().unwrap_or("");
    let two = match base.len() {
        2 => ISO639.iter().find(|(t, _)| *t == base).map(|(t, _)| *t),
        3 => THREE_TO_TWO.get(base).copied(),
        _ => None,
    }?;
    Some(two.to_uppercase())
}

/// `GetLanguagesToken` (S-FNB:761-828, R-FNB:463-530).
pub(crate) fn languages_token(
    langs: &[String],
    filter: Option<&str>,
    skip_english_only: bool,
    flavour: Flavour,
) -> String {
    let mut tokens: Vec<String> = Vec::new();
    for item in langs {
        if !blank(item) && item != "und" {
            let t = item.trim();
            let t = two_letter(t, flavour).unwrap_or_else(|| t.to_string());
            if !tokens.contains(&t) {
                tokens.push(t);
            }
        }
    }
    let filter = filter.filter(|f| !blank(f));
    let mut filtered: Vec<String> = match filter {
        Some(f) if f.starts_with('-') => {
            let ex: Vec<&str> = f.split('-').collect();
            tokens
                .iter()
                .filter(|t| !ex.contains(&t.as_str()))
                .cloned()
                .collect()
        }
        Some(f) => {
            let mut out: Vec<String> = Vec::new();
            for part in f.split('+') {
                if tokens.iter().any(|t| t == part) && !out.iter().any(|o| o == part) {
                    out.push(part.to_string());
                }
            }
            out
        }
        None => tokens.clone(),
    };
    if filter.is_some_and(|f| f.ends_with('+')) && filtered.len() != tokens.len() {
        filtered.push("--".into());
    }
    if skip_english_only && filtered.len() == 1 && filtered[0] == "EN" {
        return String::new();
    }
    let joined = filtered.join("+");
    if blank(&joined) {
        joined
    } else {
        format!("[{joined}]")
    }
}

/// Radarr `IsoLanguages.All`: (two-letter, country, three-letter, language).
#[rustfmt::skip]
const RADARR_ISO: &[(&str, &str, &str, &str)] = &[
    ("en", "", "eng", "English"), ("fr", "fr", "fra", "French"), ("es", "", "spa", "Spanish"),
    ("de", "de", "deu", "German"), ("it", "", "ita", "Italian"), ("da", "", "dan", "Danish"),
    ("nl", "", "nld", "Dutch"), ("ja", "", "jpn", "Japanese"), ("is", "", "isl", "Icelandic"),
    ("zh", "cn", "zho", "Chinese"), ("ru", "", "rus", "Russian"), ("pl", "", "pol", "Polish"),
    ("vi", "", "vie", "Vietnamese"), ("sv", "", "swe", "Swedish"), ("no", "", "nor", "Norwegian"),
    ("nb", "", "nob", "Norwegian"), ("fi", "", "fin", "Finnish"), ("tr", "", "tur", "Turkish"),
    ("pt", "pt", "por", "Portuguese"), ("el", "", "ell", "Greek"), ("ko", "", "kor", "Korean"),
    ("hu", "", "hun", "Hungarian"), ("he", "", "heb", "Hebrew"), ("cs", "", "ces", "Czech"),
    ("hi", "", "hin", "Hindi"), ("th", "", "tha", "Thai"), ("bg", "", "bul", "Bulgarian"),
    ("ro", "", "ron", "Romanian"), ("pt", "br", "", "PortugueseBR"), ("ar", "", "ara", "Arabic"),
    ("uk", "", "ukr", "Ukrainian"), ("fa", "", "fas", "Persian"), ("bn", "", "ben", "Bengali"),
    ("lt", "", "lit", "Lithuanian"), ("sk", "", "slk", "Slovak"), ("lv", "", "lav", "Latvian"),
    ("es", "mx", "spa", "SpanishLatino"), ("ca", "", "cat", "Catalan"), ("hr", "", "hrv", "Croatian"),
    ("sr", "", "srp", "Serbian"), ("bs", "", "bos", "Bosnian"), ("et", "", "est", "Estonian"),
    ("ta", "", "tam", "Tamil"), ("id", "", "ind", "Indonesian"), ("te", "", "tel", "Telugu"),
    ("mk", "", "mkd", "Macedonian"), ("sl", "", "slv", "Slovenian"), ("ml", "", "mal", "Malayalam"),
    ("kn", "", "kan", "Kannada"), ("sq", "", "sqi", "Albanian"), ("af", "", "afr", "Afrikaans"),
    ("mr", "", "mar", "Marathi"), ("tl", "", "tgl", "Tagalog"), ("ur", "", "urd", "Urdu"),
    ("rm", "", "roh", "Romansh"), ("mn", "", "mon", "Mongolian"), ("ka", "", "kat", "Georgian"),
    ("ga", "", "gle", "Irish"),
];

/// Radarr `IsoLanguages.Find` (lower-cased code): the language it names.
pub(crate) fn radarr_language(code: &str) -> Option<&'static str> {
    let code = code.to_lowercase();
    if code == "cn" {
        return Some("Chinese");
    }
    let parts: Vec<&str> = code.split('-').collect();
    let lang = parts[0];
    match lang.len() {
        2 => {
            let all: Vec<_> = RADARR_ISO.iter().filter(|l| l.0 == lang).collect();
            let pick = match parts.get(1) {
                Some(country) if all.iter().any(|l| l.1 == *country) => {
                    all.iter().find(|l| l.1 == *country).copied()
                }
                Some(_) => all.iter().find(|l| l.1.is_empty()).copied(),
                None => all.first().copied(),
            };
            pick.map(|l| l.3)
        }
        3 => {
            let three = bt_map(lang, Flavour::Radarr).unwrap_or(lang);
            RADARR_ISO.iter().find(|l| l.2 == three).map(|l| l.3)
        }
        _ => None,
    }
}
