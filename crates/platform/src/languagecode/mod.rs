//! Normalizes track languages consistently for discovery and playback. Port of
//! `internal/platform/languagecode`, which wraps `golang.org/x/text/language`.
//!
//! Go's `language.Parse` resolves ISO 639-2/B and /T codes to their ISO 639-1
//! equivalent and applies x/text's table of legacy aliases. That table is
//! embedded here (generated from x/text v0.43.0), so single language codes
//! behave exactly as in Go. See `docs/rust-port-notes.md` for the cases it does
//! not cover.

mod table;

/// The languages people use most: the ISO 639-1 code, the ISO 639-2/T code
/// (as TVDB writes it) and the English name.
pub const NAMED: &[(&str, &str, &str)] = &[
    ("en", "eng", "English"),
    ("ja", "jpn", "Japanese"),
    ("de", "deu", "German"),
    ("fr", "fra", "French"),
    ("es", "spa", "Spanish"),
    ("it", "ita", "Italian"),
    ("pt", "por", "Portuguese"),
    ("ru", "rus", "Russian"),
    ("ko", "kor", "Korean"),
    ("zh", "zho", "Chinese"),
    ("nl", "nld", "Dutch"),
    ("sv", "swe", "Swedish"),
    ("da", "dan", "Danish"),
    ("no", "nor", "Norwegian"),
    ("fi", "fin", "Finnish"),
    ("pl", "pol", "Polish"),
    ("cs", "ces", "Czech"),
    ("hu", "hun", "Hungarian"),
    ("tr", "tur", "Turkish"),
    ("el", "ell", "Greek"),
    ("he", "heb", "Hebrew"),
    ("ar", "ara", "Arabic"),
    ("hi", "hin", "Hindi"),
    ("th", "tha", "Thai"),
    ("id", "ind", "Indonesian"),
    ("vi", "vie", "Vietnamese"),
    ("uk", "ukr", "Ukrainian"),
    ("ro", "ron", "Romanian"),
    ("bg", "bul", "Bulgarian"),
    ("hr", "hrv", "Croatian"),
    ("sk", "slk", "Slovak"),
    ("ca", "cat", "Catalan"),
    ("ta", "tam", "Tamil"),
    ("te", "tel", "Telugu"),
    ("ml", "mal", "Malayalam"),
    ("is", "isl", "Icelandic"),
];

/// The English name of a language, from any of its codes or from that name.
/// `None` for one that is not in [`NAMED`].
pub fn name_of(language: &str) -> Option<&'static str> {
    let text = language.trim();
    // Two that people tell apart by the country.
    match text.to_ascii_lowercase().replace('_', "-").as_str() {
        "pt-br" | "portuguese (brazil)" => return Some("Portuguese (Brazil)"),
        "es-419" | "es-mx" | "spanish (latino)" => return Some("Spanish (Latino)"),
        // What TMDB writes for Cantonese.
        "cn" => return Some("Chinese"),
        "nb" | "nn" | "nob" | "nno" => return Some("Norwegian"),
        _ => {}
    }
    let code = normalize(text);
    NAMED
        .iter()
        .find(|(two, _, name)| *two == code || name.eq_ignore_ascii_case(text))
        .map(|(_, _, name)| *name)
}

/// Every three-letter code that names the language with the ISO 639-1 code
/// `two`: its ISO 639-2/T and /B codes and the other aliases, sorted.
pub fn three_letter_codes(two: &str) -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = table::THREE_LETTER
        .iter()
        .filter(|(_, base)| *base == two)
        .map(|(three, _)| *three)
        .collect();
    codes.sort_unstable();
    codes
}

/// The codes a track in the language `original` of a title can have, the closest
/// first, as [`normalize`] writes them. Metadata and files name some languages
/// at different levels: TMDB says `cn` for Cantonese and `zh` for Mandarin, a
/// file says `yue`, `cmn` or only `chi`; Norwegian is `no`, `nb` or `nn`.
/// Empty for no language.
pub fn spoken_as(original: &str) -> Vec<String> {
    let code = match original.trim().to_lowercase().as_str() {
        "cn" => "yue".to_string(),
        _ => normalize(original),
    };
    let codes: &[&str] = match code.as_str() {
        "" => return Vec::new(),
        "yue" => &["yue", "zh"],
        "zh" | "cmn" => &["cmn", "zh"],
        "nb" => &["nb", "no"],
        "nn" => &["nn", "no"],
        "no" => &["no", "nb", "nn"],
        "tl" | "fil" => &["fil", "tl"],
        _ => return vec![code],
    };
    codes.iter().map(|code| code.to_string()).collect()
}

/// Folds ISO language aliases and ignores regional or script suffixes. Empty
/// and undetermined languages are not useful for track selection.
pub fn normalize(code: &str) -> String {
    let code = code.replace('_', "-");
    let mut code = code.trim().to_lowercase();
    if code.is_empty()
        || code == "und"
        || code == "zxx"
        || code.starts_with("und-")
        || code.starts_with("zxx-")
    {
        return String::new();
    }
    match parse_base(&code) {
        Some(base) => code = base,
        None => {
            if let Some(i) = code.find('-') {
                if i > 0 {
                    code.truncate(i);
                }
            }
        }
    }
    if code == "und" || code == "zxx" {
        return String::new();
    }
    code
}

/// The base language `language.Parse` would report, or `None` when Go's parse
/// fails (Go then strips the tag at its first hyphen).
fn parse_base(code: &str) -> Option<String> {
    let parts: Vec<&str> = code.split('-').collect();
    // Every subtag must be 1-8 alphanumerics, as BCP 47 requires.
    for part in &parts {
        if part.is_empty() || part.len() > 8 || !part.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
    }
    // Grandfathered tags x/text recognizes. Only the one media files use.
    if code == "i-klingon" {
        return Some("tlh".to_string());
    }
    let first = parts[0];
    if first == "x" {
        // Private use: the base is undetermined.
        return Some("und".to_string());
    }
    if first == "i" {
        return None;
    }
    if !(first.len() == 2 || first.len() == 3) || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    // An extended language subtag replaces the base, as x/text does for
    // "zh-yue" -> "yue" and "abc-def" -> "def".
    let mut base = first;
    if parts.len() >= 2 && parts[1].len() == 3 && parts[1].bytes().all(|b| b.is_ascii_alphabetic())
    {
        base = parts[1];
    }
    Some(map_base(base))
}

fn map_base(base: &str) -> String {
    match base.len() {
        2 => table::TWO_LETTER
            .iter()
            .find(|(code, _)| *code == base)
            .map(|(_, mapped)| (*mapped).to_string())
            .unwrap_or_else(|| base.to_string()),
        3 => table::THREE_LETTER
            .iter()
            .find(|(code, _)| *code == base)
            .map(|(_, mapped)| (*mapped).to_string())
            .unwrap_or_else(|| base.to_string()),
        _ => base.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_has_one_name_for_all_its_codes() {
        for (from, want) in [
            ("en", Some("English")),
            ("eng", Some("English")),
            (" english ", Some("English")),
            ("de", Some("German")),
            ("ger", Some("German")),
            ("deu", Some("German")),
            ("en-US", Some("English")),
            ("pt", Some("Portuguese")),
            ("pt-BR", Some("Portuguese (Brazil)")),
            ("es-419", Some("Spanish (Latino)")),
            ("nb", Some("Norwegian")),
            ("cn", Some("Chinese")),
            ("ta", Some("Tamil")),
            ("sw", None),
            ("", None),
            ("xx", None),
        ] {
            assert_eq!(name_of(from), want, "{from}");
        }
    }

    #[test]
    fn normalize_matches_go_on_common_media_codes() {
        // Captured from Go's languagecode.Normalize with x/text v0.43.0.
        for (input, want) in [
            ("ger", "de"),
            ("dut", "nl"),
            ("zho", "zh"),
            ("chi", "zh"),
            ("por", "pt"),
            ("rus", "ru"),
            ("kor", "ko"),
            ("heb", "he"),
            ("iw", "he"),
            ("in", "id"),
            ("ji", "yi"),
            ("tl", "fil"),
            ("tgl", "fil"),
            ("sh", "sr"),
            ("mo", "ro"),
            ("jw", "jv"),
            ("sr-Latn", "sr"),
            ("zh-Hans", "zh"),
            ("pt-BR", "pt"),
            ("en-US-x-foo", "en"),
            ("deu-1996", "de"),
            ("fre-CA", "fr"),
            (" en ", "en"),
            ("EN_us", "en"),
            ("und-Latn", ""),
            ("zxx-x", ""),
            ("x-unknown", ""),
            ("i-klingon", "tlh"),
            ("english", "english"),
            ("xyz", "xyz"),
            ("abc-def", "def"),
            ("zh-yue", "yue"),
            ("-en", "-en"),
            ("en-", "en"),
            ("en--US", "en"),
        ] {
            assert_eq!(normalize(input), want, "{input:?}");
        }
    }

    #[test]
    fn a_title_and_its_track_can_name_one_language_differently() {
        for (original, track) in [
            ("ja", "jpn"),
            ("jpn", "ja"),
            ("pt", "pt-BR"),
            ("por", "pt_PT"),
            ("es", "es-419"),
            ("de", "ger"),
            ("fr", "fre"),
            ("cn", "yue"),
            ("cn", "chi"),
            ("zh", "cmn"),
            ("zh", "zh-Hans"),
            ("no", "nob"),
            ("nb", "nor"),
            ("he", "iw"),
            ("tl", "fil"),
        ] {
            let codes = spoken_as(original);
            assert!(
                codes.contains(&normalize(track)),
                "{original} {track}: {codes:?}"
            );
        }
        assert!(!spoken_as("zh").contains(&normalize("yue")));
        for none in ["", "und", "zxx"] {
            assert!(spoken_as(none).is_empty(), "{none}");
        }
    }
}
