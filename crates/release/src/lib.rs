//! Release name parsing: turns a name from an indexer or a download
//! (`The.Show.S01E05.2160p.AMZN.WEB-DL.DDP5.1.HDR.H.265-GRP`) into fields.
//!
//! Pure code: no I/O, no clock, no allocation beyond the result and one
//! token list. The name is cleaned (path, extension and junk suffixes cut as
//! slices), split into tokens once ([`token`]), each token is classified once
//! against fixed word tables ([`words`], [`episode`]), and the result is
//! assembled from those classes. There is no regex and no backtracking, so the
//! time is linear in the length of the name.
//!
//! The rules follow what Sonarr and Radarr accept (the names they see are the
//! same), but the code and tables are our own: see `docs/release-choice.md`.
//!
//! [`naming`] builds file and folder names the way Sonarr and Radarr do; it
//! sits in this crate because it checks its results with the parser.
#![deny(unsafe_code)]

pub mod naming;

mod around;
mod decision;
pub mod delay;
mod episode;
mod expression;
mod format;
mod language;
mod numbering;
mod profile;
mod quality;
mod rank;
mod reason;
mod size;
mod terms;
mod token;
mod upgrade;
mod words;

use std::borrow::Cow;

#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod format_tests;
#[cfg(test)]
mod numbering_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod tests;

pub use decision::{
    decide, score_of, Blocked, Context, Decision, Protocol, Protocols, Rejection, RejectionCode,
    Release, ReleaseLimits,
};
pub use delay::DelayProfile;
pub use expression::MAX_PATTERN;
pub use format::{
    total_score, Candidate, Compiled, CompiledFormats, Condition, CustomFormat, FormatError,
    FormatScore, FormatSet, Kind, ReleaseType, MAX_CONDITIONS, MAX_CONDITION_NAME, MAX_SCORE,
};
pub use language::{languages_of, ORIGINAL};
pub use numbering::{resolve, Guide, GuideEpisode, Missing, Resolution, Resolved, SceneRule};
pub use profile::{FormatScores, Item, Profile, ProfileError, QualitySize};
pub use quality::{Modifier, Quality, Source};
pub use rank::{rank, Decided};
pub use reason::Reason;
pub use size::{
    check_size, distance_from_preferred, total_minutes, LimitsError, SizeCheck, SizeLimits,
    DEFAULT_RUNTIME_MINUTES,
};
pub use terms::{CompiledProfile, ReleaseProfile, TermError, TermSet, TermVerdict, MAX_TERMS};
pub use upgrade::{is_upgrade, Held, Propers};
pub use words::LANGUAGES;

use episode::SeasonEpisodes;
use quality::Evidence;
use token::{digits, sep, Lower, Token};
use words::{Strength, Tag, Word};

/// Why a name was not parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Junk {
    /// No letter or digit.
    Empty,
    /// A hashed or obfuscated name (`a1b2c3...`).
    Obfuscated,
    /// A Usenet post that asks for a password.
    Password,
}

/// Revision of a release: a proper, a repack, a second version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Revision {
    /// 1 for a first release; 2 for a proper, a repack or `v2`.
    pub version: u8,
    /// How many times the upper-case word `REAL` appears.
    pub real: u8,
    /// A repack or rerip (fixes the group's own release).
    pub repack: bool,
}

impl Default for Revision {
    fn default() -> Self {
        Revision {
            version: 1,
            real: 0,
            repack: false,
        }
    }
}

/// The season and episode part of a name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Episodes {
    /// Seasons named (`S01`, `Season 1-3`). More than one is a multi-season pack.
    pub seasons: Vec<u32>,
    /// Episode numbers within the season.
    pub episodes: Vec<u32>,
    /// Absolute episode numbers (anime: `Title - 1071`).
    pub absolute: Vec<u32>,
    /// The air date of a daily show (year, month, day).
    pub air_date: Option<(u16, u8, u8)>,
    /// A part number of a mini-series (`Part 2`, `2of6`) when nothing else
    /// numbers the episode.
    pub part: Option<u32>,
    /// A season is named but no episode: a season pack.
    pub full_season: bool,
    /// `Complete` was written next to the season or series words.
    pub complete: bool,
}

impl Episodes {
    /// True when the name says nothing about seasons or episodes.
    pub fn is_empty(&self) -> bool {
        self.seasons.is_empty()
            && self.episodes.is_empty()
            && self.absolute.is_empty()
            && self.air_date.is_none()
            && self.part.is_none()
            && !self.complete
    }

    /// How many episodes the name says the release holds; a film is one.
    /// `None` for a whole season or series: the name does not say.
    pub fn count(&self) -> Option<u32> {
        let named = self.episodes.len().max(self.absolute.len());
        if named == 0 && (self.full_season || self.complete) {
            return None;
        }
        Some(u32::try_from(named.max(1)).unwrap_or(u32::MAX))
    }
}

/// Everything read from one release name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    /// The title, words separated by single spaces.
    pub title: String,
    /// Other titles given with `AKA`.
    pub alt_titles: Vec<String>,
    /// The year of the title.
    pub year: Option<u16>,
    /// Season and episode numbers.
    pub episodes: Episodes,
    /// Vertical resolution (2160, 1080, 720, 576, 480, 360).
    pub resolution: Option<u16>,
    /// Where the video came from.
    pub source: Source,
    /// Remux, full disc and similar.
    pub modifier: Modifier,
    /// The named quality from source, resolution and modifier.
    pub quality: Quality,
    /// Video codec (`h264`, `h265`, `av1`, `xvid`...).
    pub codec: Option<&'static str>,
    /// Bit depth when named (`10bit`, `Hi10P`).
    pub bit_depth: Option<u8>,
    /// HDR formats (`hdr10`, `hdr10+`, `dv`, `hlg`).
    pub hdr: Vec<&'static str>,
    /// Audio formats (`eac3`, `truehd`, `atmos`...).
    pub audio: Vec<&'static str>,
    /// Audio channels (`5.1`).
    pub channels: Option<&'static str>,
    /// Streaming service (`AMZN`, `NF`...).
    pub service: Option<&'static str>,
    /// Audio languages named in the name. Empty when none is named.
    pub languages: Vec<&'static str>,
    /// The name says that the original language of the title is there too
    /// (`original`, and `DL` or `ML` in a German release).
    pub original_language: bool,
    /// `MULTi`: several audio languages.
    pub multi: bool,
    /// `Dual-Audio`: two audio languages.
    pub dual: bool,
    /// Edition words as written (`Director's Cut`, `IMAX`).
    pub edition: Option<String>,
    /// Proper, repack and version.
    pub revision: Revision,
    /// The release group.
    pub group: Option<String>,
    /// IMDb id (`tt0133093`).
    pub imdb: Option<String>,
    /// TMDB id.
    pub tmdb: Option<u32>,
    /// Hardcoded subtitles word as written (`HC`, `KORSUB`).
    pub hardcoded_subs: Option<String>,
    /// File extension that was cut from the name, lower case.
    pub extension: Option<String>,
    /// Set when the name could not be parsed.
    pub junk: Option<Junk>,
}

/// How each token was classified.
#[derive(Debug, Clone, PartialEq)]
enum Slot {
    Plain,
    /// Part of a word that started at an earlier token.
    Cont,
    Word(Word),
    Ep(SeasonEpisodes),
    Seasons(Vec<u32>),
    Year(u16),
    Date(u16, u8, u8),
    Part(u32),
    /// `Complete`; strong when a pack word follows (`Complete Series`).
    Complete(bool),
    Imdb,
    Tmdb(u32),
}

impl Slot {
    /// Ends the title wherever it is.
    fn strong(&self) -> bool {
        match self {
            Slot::Word(w) => w.strength == Strength::Strong,
            Slot::Ep(_) | Slot::Seasons(_) | Slot::Date(..) | Slot::Part(_) | Slot::Imdb => true,
            Slot::Complete(strong) => *strong,
            _ => false,
        }
    }
}

const EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "avi", "m4v", "wmv", "mov", "webm", "mpg", "mpeg", "m2ts", "iso", "nzb",
    "torrent", "ogm", "divx", "xvid", "flv", "rmvb", "vob", "img", "strm", "par2", "rar",
];

const JUNK_SUFFIXES: &[&str] = &[
    "-obfuscated",
    "-postbot",
    "-xpost",
    "-rakuv",
    "-rakuvfinhel",
    "-rakuvusers",
    "-asrequested",
    "-scrambled",
    "-buymore",
    "-sample",
    "-whiterev",
    "-captcha",
    "-rakuvde",
    "-rakuvfr",
    "-rakuvit",
    "-rakuvus",
    " yenc",
    "[rarbg]",
    "[rartv]",
    "[eztv]",
    "[eztv.re]",
    "[eztv.io]",
    "[eztvx.to]",
    "[ettv]",
    "[tgx]",
    "[tgx].",
    "[rarbg.com]",
    "[ion10]",
    "[ion265]",
    "[psa]",
    "[mrsk]",
];

fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let n = suffix.len();
    if s.len() >= n
        && s.is_char_boundary(s.len() - n)
        && s[s.len() - n..].eq_ignore_ascii_case(suffix)
    {
        Some(&s[..s.len() - n])
    } else {
        None
    }
}

/// The byte offset of a `[01/19]` or `(1/9)` post counter.
fn post_counter(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c != b'[' && c != b'(' {
            continue;
        }
        let rest = &b[i + 1..];
        let a = rest.iter().take_while(|x| x.is_ascii_digit()).count();
        if a == 0 || rest.get(a) != Some(&b'/') {
            continue;
        }
        let r2 = &rest[a + 1..];
        let d = r2.iter().take_while(|x| x.is_ascii_digit()).count();
        if d > 0 && matches!(r2.get(d), Some(b']' | b')')) {
            return Some(i);
        }
    }
    None
}

/// The last `/` or `\` outside brackets: a path, not `[AAC/EAC3]`.
fn last_path_separator(s: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut last = None;
    for (i, c) in s.char_indices() {
        match c {
            '[' | '(' | '{' => depth += 1,
            ']' | ')' | '}' => depth -= 1,
            '/' | '\\' if depth <= 0 => last = Some(i),
            _ => {}
        }
    }
    last
}

/// A name written backwards (`...p0801.30E10S.wohS`), as some Usenet posts
/// are.
fn reversed(s: &str) -> bool {
    s.split(['.', '-', '_', ' ']).any(|t| {
        ["p0801", "p027", "p0612", "p084", "p675"]
            .iter()
            .any(|r| r.eq_ignore_ascii_case(t))
    })
}

/// Cuts the path, a known extension, junk suffixes and site prefixes, and
/// turns a reversed name around. Cuts are slices of `name`; only a reversed
/// name is copied.
fn clean(name: &str) -> (Cow<'_, str>, Option<String>) {
    let mut s = name.trim();
    // A post counter `[01/19]` ends the name in a Usenet subject.
    if let Some(c) = post_counter(s) {
        if c > 10 {
            s = &s[..c];
        }
    }
    if let Some(p) = last_path_separator(s) {
        s = &s[p + 1..];
    }
    let mut ext = None;
    while let Some(dot) = s.rfind('.') {
        let e = &s[dot + 1..];
        let lower = e.to_ascii_lowercase();
        let part = lower
            .strip_prefix("part")
            .or_else(|| lower.strip_prefix('r'))
            .or_else(|| lower.strip_prefix("vol"));
        if EXTENSIONS.contains(&lower.as_str()) {
            if ext.is_none() || lower != "rar" && lower != "par2" {
                ext = Some(lower.clone());
            }
            s = &s[..dot];
        } else if (e.len() == 3 && e.bytes().all(|b| b.is_ascii_digit()))
            || part.is_some_and(|d| {
                !d.is_empty() && d.len() <= 3 && d.bytes().all(|b| b.is_ascii_digit() || b == b'+')
            })
        {
            s = &s[..dot];
        } else {
            break;
        }
    }
    if reversed(s) {
        let turned: String = s.chars().rev().collect();
        let (c, _) = clean_slice(&turned);
        return (Cow::Owned(c.to_string()), ext);
    }
    let (c, _) = clean_slice(s);
    (Cow::Borrowed(c), ext)
}

fn clean_slice(mut s: &str) -> (&str, ()) {
    // Poster tags before the name: `<TOWN><www.town.ag >`, `>ghost.org>`,
    // `#alt.binaries.x264: `.
    loop {
        let t = s.trim_start();
        if let Some(rest) = t.strip_prefix('<').or_else(|| t.strip_prefix('>')) {
            match rest.find('>') {
                Some(close) => s = &rest[close + 1..],
                None => break,
            }
        } else if t.starts_with('#') {
            match t.find(": ") {
                Some(c) => s = &t[c + 2..],
                None => break,
            }
        } else {
            break;
        }
    }
    loop {
        let before = s.len();
        s = s.trim_end_matches([' ', '.', '_']);
        for suf in JUNK_SUFFIXES {
            if let Some(r) = strip_suffix_ci(s, suf) {
                s = r;
            }
        }
        // `-RakuvFIN`, `-RakuvUS`: re-posters' tags.
        if let Some(d) = s.rfind('-') {
            if s[d + 1..]
                .get(..5)
                .is_some_and(|x| x.eq_ignore_ascii_case("rakuv"))
            {
                s = &s[..d];
            }
        }
        // A trailing bracket that holds a web site: `[site.org]`.
        if s.ends_with(']') {
            if let Some(open) = s.rfind('[') {
                let inner = &s[open + 1..s.len() - 1];
                if is_site(inner) {
                    s = &s[..open];
                }
            }
        }
        if s.len() == before {
            break;
        }
    }
    // A leading web site: `www.site.org - Title`, `[site.org] Title`.
    let lower_start = s.get(..4).map(|p| p.eq_ignore_ascii_case("www."));
    if lower_start == Some(true) {
        if let Some(p) = s.find(" - ").or_else(|| s.find(' ')) {
            s = &s[p..];
        }
    } else if let Some(rest) = s.strip_prefix('[') {
        if let Some(close) = rest.find(']') {
            if is_site(&rest[..close]) {
                s = &rest[close + 1..];
            }
        }
    }
    (s.trim_matches([' ', '-', '.', '_']), ())
}

fn is_site(s: &str) -> bool {
    let l = s.trim().to_ascii_lowercase();
    l.starts_with("www.")
        || [
            ".com", ".org", ".net", ".to", ".io", ".me", ".tv", ".cc", ".re", ".mx", ".ag", ".nu",
        ]
        .iter()
        .any(|tld| l.ends_with(tld) && !l.contains(' '))
}

fn junk(s: &str) -> Option<Junk> {
    if !s.chars().any(char::is_alphanumeric) {
        return Some(Junk::Empty);
    }
    let has = |word: &str| {
        s.as_bytes()
            .windows(word.len())
            .any(|w| w.eq_ignore_ascii_case(word.as_bytes()))
    };
    if has("password") && has("yenc") {
        return Some(Junk::Password);
    }
    let b = s.as_bytes();
    let one_word = b.iter().all(|c| c.is_ascii_alphanumeric());
    if one_word && b.len() >= 16 {
        let hex = b.iter().all(u8::is_ascii_hexdigit);
        let digits = b.iter().filter(|c| c.is_ascii_digit()).count();
        let upper = b.iter().filter(|c| c.is_ascii_uppercase()).count();
        let lower_n = b.iter().filter(|c| c.is_ascii_lowercase()).count();
        if hex || (digits > 0 && (upper > 0 || lower_n > 0)) || (upper > 2 && lower_n > 2) {
            return Some(Junk::Obfuscated);
        }
    }
    None
}

/// Eight hex digits: a CRC in an anime name (`[C6020D8C]`).
fn is_hash(t: &str) -> bool {
    t.len() == 8
        && t.bytes().all(|b| b.is_ascii_hexdigit())
        && t.bytes().any(|b| b.is_ascii_digit())
}

fn is_year(v: u32) -> bool {
    (1900..=2100).contains(&v)
}

/// Classifies every token. A word that spans several tokens marks the rest
/// as [`Slot::Cont`].
fn classify(toks: &[Token<'_>]) -> Vec<Slot> {
    let n = toks.len();
    let mut slots = vec![Slot::Plain; n];
    let mut i = 0;
    while i < n {
        let t = toks[i].text;
        let (slot, used) = classify_at(toks, i, t);
        slots[i] = slot;
        for s in slots.iter_mut().take(i + used).skip(i + 1) {
            *s = Slot::Cont;
        }
        i += used.max(1);
    }
    slots
}

fn lower_is(t: &str, words: &[&str]) -> bool {
    words.iter().any(|w| w.eq_ignore_ascii_case(t))
}

fn classify_at(toks: &[Token<'_>], i: usize, t: &str) -> (Slot, usize) {
    let next = |k: usize| toks.get(i + k);
    // Season and episode forms.
    if let Some(mut se) = episode::sxxexx(t) {
        let mut used = 1;
        if se.episodes.is_empty() {
            // `S01-S03`, `S01-03`, `S01.S02`.
            let first = se.season.unwrap_or(0);
            let mut seasons = vec![first];
            while let Some(nt) = next(used) {
                if !nt.dash() && nt.sep & sep::DOT == 0 {
                    break;
                }
                if let Some(s2) = episode::sxxexx(nt.text).filter(|s| s.episodes.is_empty()) {
                    let to = s2.season.unwrap_or(0);
                    if nt.dash() && to > first && to - first <= 60 {
                        seasons.extend(first + 1..=to);
                    } else {
                        seasons.push(to);
                    }
                    used += 1;
                } else if let (true, Some(to)) = (
                    nt.dash() && !nt.spaced_dash() && nt.text.len() + 1 == t.len(),
                    digits(nt.text).filter(|_| nt.text.len() <= 2),
                ) {
                    if to > first && to - first <= 60 {
                        seasons.extend(first + 1..=to);
                        used += 1;
                    }
                    break;
                } else {
                    break;
                }
            }
            if seasons.len() > 1 {
                seasons.dedup();
                return (Slot::Seasons(seasons), used);
            }
            // `S01 E05` or `S01.E05`.
            if let Some(e) = next(1).and_then(|nt| episode::exx(nt.text)) {
                se.episodes = e.episodes;
                se.version = e.version;
                used = 2;
            } else if let Some((e, v)) = next(1)
                .filter(|nt| {
                    nt.spaced_dash()
                        || (nt.dash() && nt.text.len() > t.len() - 1)
                        || (nt.sep == sep::DOT && (2..=3).contains(&nt.text.len()))
                })
                .filter(|_| next(2).is_none_or(|t2| digits(t2.text).is_none()))
                .and_then(|nt| episode::bare(nt.text))
            {
                // `S3 - 04`, `S4-15`, `S08.13`.
                se.episodes = vec![e];
                se.version = v;
                used = 2;
            }
        }
        used += episode_range(toks, i + used, &mut se.episodes);
        return (Slot::Ep(se), used);
    }
    if let Some(mut se) = episode::nxn(t) {
        let used = 1 + episode_range(toks, i + 1, &mut se.episodes);
        return (Slot::Ep(se), used);
    }
    if let Some(mut se) = episode::exx(t) {
        let used = 1 + episode_range(toks, i + 1, &mut se.episodes);
        return (Slot::Ep(se), used);
    }
    let lower = Lower::join(&[t]);
    let l = lower.as_ref().map(Lower::as_str).unwrap_or("");
    // `Ep 05`, `Episode 5`.
    if matches!(l, "ep" | "episode" | "eps") {
        if let Some((e, v)) = next(1).and_then(|nt| episode::bare(nt.text)) {
            let mut eps = vec![e];
            let used = 2 + episode_range(toks, i + 2, &mut eps);
            return (
                Slot::Ep(SeasonEpisodes {
                    season: None,
                    episodes: eps,
                    version: v,
                }),
                used,
            );
        }
    }
    // `Season 1`, `Seasons 1-3`, `Season 1 to 3`, `Series 2`.
    if matches!(
        l,
        "season" | "seasons" | "saison" | "staffel" | "temporada" | "seizoen" | "series"
    ) && (l != "series" || i > 0)
    {
        // `4th.Season-12` is an absolute number after the words "4th Season".
        if let Some(first) = next(1)
            .filter(|nt| !nt.dash())
            .and_then(|nt| digits(nt.text))
            .filter(|v| *v < 1000)
        {
            let mut seasons = vec![first];
            let mut used = 2;
            let in_range = |to: &u32| *to > first && *to - first <= 60;
            if let Some(nt) = next(used) {
                if nt.dash() {
                    if let Some(to) = digits(nt.text).filter(in_range) {
                        seasons.extend(first + 1..=to);
                        used += 1;
                    }
                } else if lower_is(nt.text, &["to", "&", "and"]) {
                    if let Some(to) = next(used + 1)
                        .and_then(|t2| digits(t2.text))
                        .filter(in_range)
                    {
                        seasons.extend(first + 1..=to);
                        used += 2;
                    }
                }
            }
            return (Slot::Seasons(seasons), used);
        }
        if l == "series" {
            return (Slot::Plain, 1);
        }
    }
    if l == "complete" || l == "integrale" || l == "complet" {
        if let Some(w) = words::classify(toks, i).filter(|w| w.tag == Tag::BlurayDisk) {
            return (Slot::Word(w), w.len);
        }
        let pack = next(1).is_some_and(|nt| {
            lower_is(
                nt.text,
                &[
                    "series",
                    "collection",
                    "pack",
                    "box",
                    "boxset",
                    "serie",
                    "saga",
                ],
            )
        });
        let season_word = next(1)
            .is_some_and(|nt| lower_is(nt.text, &["season", "seasons", "saison", "staffel"]));
        return (
            Slot::Complete(pack || season_word),
            if pack { 2 } else { 1 },
        );
    }
    // `2of6`, `2 of 6`. (`Part 2` stays in the title; see `parse`.)
    if let Some(p) = of_form(l) {
        return (Slot::Part(p), 1);
    }
    if let (Some(p), Some(of), Some(_)) =
        (digits(t), next(1), next(2).and_then(|t2| digits(t2.text)))
    {
        if of.text.eq_ignore_ascii_case("of") && p < 100 {
            return (Slot::Part(p), 3);
        }
    }
    // A date: `2024.05.12` or `12.05.2024`.
    if let Some(d) = date(toks, i) {
        return (d, 3);
    }
    // Ids.
    if t.len() >= 9
        && t.len() <= 10
        && t.get(..2).is_some_and(|x| x.eq_ignore_ascii_case("tt"))
        && t.bytes().skip(2).all(|b| b.is_ascii_digit())
    {
        return (Slot::Imdb, 1);
    }
    if matches!(l, "tmdb" | "tmdbid") {
        if let Some(id) = next(1).and_then(|nt| digits(nt.text)) {
            return (Slot::Tmdb(id), 2);
        }
    }
    if let Some(w) = words::classify(toks, i) {
        return (Slot::Word(w), w.len);
    }
    if let Some(v) = digits(t).filter(|v| t.len() == 4 && is_year(*v)) {
        return (Slot::Year(v as u16), 1);
    }
    (Slot::Plain, 1)
}

/// `2of6`.
fn of_form(l: &str) -> Option<u32> {
    let (a, b) = l.split_once("of")?;
    let p = digits(a)?;
    digits(b)?;
    (p < 100).then_some(p)
}

/// Extends `eps` with a dash range or repeat after an episode token:
/// `E05-E07`, `E05-07`, `E05-E06-E07`. Returns how many tokens it used.
fn episode_range(toks: &[Token<'_>], mut i: usize, eps: &mut Vec<u32>) -> usize {
    let start = i;
    while let (Some(t), Some(&last)) = (toks.get(i), eps.last()) {
        if !t.dash() || t.spaced_dash() && !t.text.starts_with(['e', 'E']) {
            break;
        }
        let to = if let Some(e) = episode::exx(t.text) {
            e.episodes.first().copied()
        } else if t.text.len() <= 3 {
            digits(t.text)
        } else {
            None
        };
        let Some(to) = to.filter(|to| *to > last && *to - last <= 100) else {
            break;
        };
        // The next token after a bare number must not look like a title or
        // a group: `S01E05-06` is a range, `S01E05-GRP` is not.
        eps.extend(last + 1..=to);
        i += 1;
    }
    i - start
}

fn date(toks: &[Token<'_>], i: usize) -> Option<Slot> {
    let (a, b, c) = (toks.get(i)?, toks.get(i + 1)?, toks.get(i + 2)?);
    if b.sep & (sep::OPEN | sep::CLOSE) != 0 || c.sep & (sep::OPEN | sep::CLOSE) != 0 {
        return None;
    }
    let (x, y, z) = (digits(a.text)?, digits(b.text)?, digits(c.text)?);
    let ok = |m: u32, d: u32| (1..=12).contains(&m) && (1..=31).contains(&d);
    if a.text.len() == 4 && is_year(x) && b.text.len() == 2 && c.text.len() == 2 && ok(y, z) {
        return Some(Slot::Date(x as u16, y as u8, z as u8));
    }
    if c.text.len() == 4 && is_year(z) && a.text.len() == 2 && b.text.len() == 2 && ok(y, x) {
        return Some(Slot::Date(z as u16, y as u8, x as u8));
    }
    None
}

/// Joins title tokens: a dash with no space stays (`Spider-Man`), single
/// letters joined by dots stay an acronym (`S.H.I.E.L.D`), anything else is
/// one space.
fn join_title(toks: &[Token<'_>]) -> String {
    let mut out = String::new();
    for (k, t) in toks.iter().enumerate() {
        if k > 0 {
            let prev = toks[k - 1].text;
            let letter = |s: &str| s.chars().count() == 1 && s.chars().all(char::is_alphanumeric);
            if t.dash() && t.sep & sep::SPACE == 0 && t.sep & (sep::OPEN | sep::CLOSE) == 0 {
                out.push('-');
            } else if t.sep == sep::DOT && letter(prev) && letter(t.text) {
                out.push('.');
            } else {
                out.push(' ');
            }
        }
        out.push_str(t.text);
    }
    out
}

/// Parses a release name. Never panics; a name that cannot be parsed comes
/// back with [`Parsed::junk`] set.
///
/// A Usenet subject (`Name [01/20] - "file.mkv.001" yEnc`) holds two names:
/// the subject is used when it says something, else the quoted file name;
/// a season pack subject takes the episode numbers of its file.
pub fn parse(name: &str) -> Parsed {
    if let Some((outer, inner)) = usenet_parts(name) {
        let o = parse_one(outer);
        let useful = o.junk.is_none()
            && !o.title.is_empty()
            && (o.quality != Quality::Unknown || !o.episodes.is_empty());
        if inner.chars().filter(|c| c.is_alphanumeric()).count() < 8 {
            return o;
        }
        if !useful {
            let i = parse_one(inner);
            if i.junk.is_none() || o.junk.is_some() {
                return i;
            }
            return o;
        }
        // The subject names the pack; the file names the episode.
        let i = parse_one(inner);
        let mut o = o;
        if o.episodes.episodes.is_empty()
            && !i.episodes.episodes.is_empty()
            && i.episodes
                .seasons
                .iter()
                .all(|s| o.episodes.seasons.contains(s))
        {
            o.episodes = i.episodes;
        }
        return o;
    }
    parse_one(name)
}

/// The subject before a quoted file name, and the file name (to the closing
/// quote, or to the end when the subject was cut off).
fn usenet_parts(name: &str) -> Option<(&str, &str)> {
    let a = name.find('"')?;
    let rest = &name[a + 1..];
    let inner = rest.find('"').map_or(rest, |b| &rest[..b]);
    let outer = &name[..a];
    let outer = post_counter(outer).map_or(outer, |c| &outer[..c]);
    Some((outer, inner))
}

fn parse_one(name: &str) -> Parsed {
    let (cleaned, extension) = clean(name);
    let s: &str = &cleaned;
    let mut p = Parsed {
        extension,
        ..Parsed::default()
    };
    if let Some(j) = junk(s) {
        p.junk = Some(j);
        return p;
    }
    let toks = token::tokenize(s);
    let slots = classify(&toks);
    let n = toks.len();

    // A leading bracket (`[Group] Title - 05`): the group of an anime-style name.
    let mut title_start = 0;
    let mut lead_group = None;
    if n > 0 && toks[0].depth > 0 {
        let end = toks.iter().position(|t| t.depth == 0).unwrap_or(n);
        if end < n {
            title_start = end;
            let all_plain = slots[..end].iter().all(|s| {
                matches!(s, Slot::Plain)
                    || matches!(s, Slot::Word(w) if w.strength == Strength::Weak)
            });
            if all_plain {
                lead_group = Some(s[toks[0].start..toks[end - 1].end()].to_string());
            }
        }
    }

    // `Show.COMPLETE.S01-S03`: a weak `Complete` right before a strong word
    // ends the title too.
    let boundary = (title_start..n)
        .find(|&k| {
            slots[k].strong()
                || (slots[k] == Slot::Complete(false) && slots.get(k + 1).is_some_and(Slot::strong))
        })
        .unwrap_or(n);
    let has_episode = slots
        .iter()
        .any(|s| matches!(s, Slot::Ep(_) | Slot::Seasons(_) | Slot::Date(..)));
    let anime = lead_group.is_some();

    // Absolute episode: `Title - 05`, `[Grp] Title 05 [1080p]`.
    let mut used = vec![false; n];
    let mut abs_at = None;
    if !has_episode {
        for k in title_start + 1..boundary.min(n) {
            if !matches!(slots[k], Slot::Plain | Slot::Year(_)) {
                continue;
            }
            let Some((v, ver)) = episode::bare(toks[k].text) else {
                continue;
            };
            let next_bracket = toks.get(k + 1).is_none_or(|t| t.sep & sep::OPEN != 0);
            let yearish = toks[k].text.len() == 4 && is_year(v);
            let dashed = toks[k].spaced_dash() || (anime && toks[k].dash());
            if (dashed && (!yearish || anime)) || (anime && next_bracket && !yearish) {
                abs_at = Some(k);
                p.episodes.absolute.push(v);
                used[k] = true;
                if let Some(ver) = ver {
                    p.revision.version = ver;
                }
                let mut j = k + 1;
                while let Some(t) = toks.get(j) {
                    if !t.dash() {
                        break;
                    }
                    let Some((to, _)) = episode::bare(t.text) else {
                        break;
                    };
                    let last = *p.episodes.absolute.last().unwrap_or(&v);
                    if to <= last || to - last > 2000 {
                        break;
                    }
                    p.episodes.absolute.extend(last + 1..=to);
                    used[j] = true;
                    j += 1;
                }
                break;
            }
        }
    }
    let boundary = abs_at.map_or(boundary, |a| a.min(boundary));

    // The year: the last year before the boundary with a title word before it.
    let mut year_at = None;
    for k in (title_start + 1..boundary).rev() {
        if let Slot::Year(y) = slots[k] {
            year_at = Some(k);
            p.year = Some(y);
            break;
        }
    }
    // `Doctor.Who.2005-2022`: a year range; the first year is the title's.
    if let Some(k) = year_at {
        if k > title_start + 1 && matches!(slots[k - 1], Slot::Year(_)) && toks[k].dash() {
            used[k] = true;
            year_at = Some(k - 1);
            if let Slot::Year(y) = slots[k - 1] {
                p.year = Some(y);
            }
        }
    }
    let mut title_end = year_at.unwrap_or(boundary);
    // `Apocalypse.Now.Redux.1979`: edition words just before the year.
    let mut edition_from = title_end;
    if year_at.is_some() {
        while edition_from > title_start + 1
            && matches!(&slots[edition_from - 1], Slot::Word(w) if w.tag == Tag::Edition)
        {
            edition_from -= 1;
        }
    }
    let lead_editions: Vec<usize> = (edition_from..title_end).collect();
    for &k in &lead_editions {
        used[k] = true;
    }
    title_end = edition_from.min(title_end);
    if year_at.is_none() && !has_episode && abs_at.is_none() {
        // `Title.Directors.Cut.2001.1080p`: a year after edition words.
        for k in boundary..n {
            match &slots[k] {
                Slot::Year(y) => {
                    p.year = Some(*y);
                    used[k] = true;
                    break;
                }
                Slot::Word(w)
                    if matches!(
                        w.tag,
                        Tag::Edition
                            | Tag::Language(_)
                            | Tag::Original
                            | Tag::GermanDual
                            | Tag::GermanMulti
                            | Tag::Other
                            | Tag::Multi
                            | Tag::Dual
                    ) => {}
                Slot::Cont | Slot::Plain => {}
                _ => break,
            }
        }
    }
    if let Some(y) = year_at {
        used[y] = true;
    }

    // The title, split on `AKA`.
    let title_toks: Vec<Token<'_>> = toks[title_start..title_end].to_vec();
    let mut parts: Vec<Vec<Token<'_>>> = vec![Vec::new()];
    for t in title_toks {
        if t.text.eq_ignore_ascii_case("aka") {
            parts.push(Vec::new());
        } else if let Some(last) = parts.last_mut() {
            last.push(t);
        }
    }
    let mut titles = parts
        .iter()
        .filter(|v| !v.is_empty())
        .map(|v| join_title(v));
    p.title = titles.next().unwrap_or_default();
    p.alt_titles = titles.collect();
    // `Part 2` in a title with no other numbering.
    if !has_episode && abs_at.is_none() {
        for k in title_start..title_end.saturating_sub(1) {
            if lower_is(toks[k].text, &["part", "pt"]) {
                if let Some(v) = digits(toks[k + 1].text).filter(|v| *v < 100) {
                    p.episodes.part = Some(v);
                }
            }
        }
    }

    // The group: the leading bracket of an anime-style name, else the text
    // after the last dash once the title has ended.
    let mut group_span = n..n;
    if let Some(g) = lead_group {
        p.group = Some(g);
    }
    if p.group.is_none() {
        let ok_slot = |k: usize| match &slots[k] {
            Slot::Plain | Slot::Year(_) => true,
            Slot::Word(w) => w.strength == Strength::Weak && !matches!(w.tag, Tag::Version(_)),
            _ => false,
        };
        // Revision words and hashes may follow a group: `-GRP.REPACK`, `[ABCD1234]`.
        let tail_ok = |from: usize| {
            (from..n).all(|k| match &slots[k] {
                Slot::Word(w) => {
                    w.strength == Strength::Weak || matches!(w.tag, Tag::Proper | Tag::Repack)
                }
                Slot::Ep(_) | Slot::Seasons(_) | Slot::Date(..) | Slot::Part(_) => false,
                _ => true,
            })
        };
        let usable = |k: usize| {
            let t = toks[k].text;
            ok_slot(k)
                && !used[k]
                && t.len() <= 30
                && !t.bytes().all(|b| b.is_ascii_digit())
                && !is_hash(t)
        };
        // `x265-LION[UTR]`, `FLAC.2.0-[Vodes]`, `x264 [GRP]`: one word in a final bracket.
        let last = n.saturating_sub(1);
        let trailing = (n > 1
            && last >= title_end
            && toks[last].depth > 0
            && toks[last].sep & sep::OPEN != 0
            && usable(last))
        .then_some(last);
        let tight_trailing = trailing.filter(|&k| toks[k].sep & sep::SPACE == 0);
        // The last dash outside brackets; a dash in a final bracket only
        // when there is none (`(... English - HONE)`).
        let dash_at = |depth_ok: &dyn Fn(usize) -> bool| {
            (title_end.max(title_start + 1)..n)
                .rev()
                .find(|&k| toks[k].dash() && depth_ok(k) && !used[k])
                .filter(|&g| usable(g) && tail_ok(g + 1))
        };
        let last_dash = dash_at(&|k| toks[k].depth == 0).or_else(|| dash_at(&|k| k == last));
        // `(1080p BluRay x265 afm72)`: the last word of a final bracket of tags.
        let bracket_tail = (n > 1
            && last >= title_end
            && toks[last].depth > 0
            && matches!(slots[last], Slot::Plain)
            && usable(last))
        .then(|| {
            let open = (0..last)
                .rev()
                .find(|&k| toks[k + 1].sep & sep::OPEN != 0 || toks[k].depth < toks[last].depth)
                .map_or(0, |k| k + 1);
            (open..last).any(|k| slots[k].strong()).then_some(last)
        })
        .flatten();
        let pick = tight_trailing.or(last_dash).or(trailing).or(bracket_tail);
        if let Some(g) = pick {
            // `E.N.D`: single letters joined by dots stay one group.
            let mut end = g;
            while end + 1 < n
                && toks[end + 1].sep == sep::DOT
                && toks[end].text.len() == 1
                && toks[end + 1].text.len() == 1
            {
                end += 1;
            }
            let text = &s[toks[g].start..toks[end].end()];
            let text = text.split('@').next().unwrap_or(text);
            p.group = Some(text.to_string());
            group_span = g..end + 1;
        }
    }

    // Tags after the title.
    let mut ev = Evidence::default();
    let mut editions: Vec<&str> = lead_editions.iter().map(|&k| toks[k].text).collect();
    for k in title_end..n {
        if used[k] || group_span.contains(&k) {
            continue;
        }
        match &slots[k] {
            Slot::Word(w) => {
                let text = &s[toks[k].start..toks[k + w.len - 1].end()];
                apply(&mut p, &mut ev, &mut editions, w, text);
            }
            Slot::Ep(se) => {
                match se.season {
                    Some(season) => {
                        if !p.episodes.seasons.contains(&season) {
                            p.episodes.seasons.push(season);
                        }
                        for e in &se.episodes {
                            if !p.episodes.episodes.contains(e) {
                                p.episodes.episodes.push(*e);
                            }
                        }
                    }
                    // `S07E54.Episode.47`: a second number with no season
                    // is part of the episode title.
                    None if p.episodes.episodes.is_empty() => {
                        p.episodes.episodes.extend(&se.episodes)
                    }
                    None => {}
                }
                if let Some(v) = se.version {
                    p.revision.version = p.revision.version.max(v);
                }
            }
            Slot::Seasons(list) => {
                for s in list {
                    if !p.episodes.seasons.contains(s) {
                        p.episodes.seasons.push(*s);
                    }
                }
            }
            Slot::Date(y, m, d) => p.episodes.air_date = Some((*y, *m, *d)),
            Slot::Part(v) => p.episodes.part = Some(*v),
            Slot::Complete(_) => p.episodes.complete = true,
            Slot::Imdb => p.imdb = Some(toks[k].text.to_ascii_lowercase()),
            Slot::Tmdb(id) => p.tmdb = Some(*id),
            Slot::Plain | Slot::Cont | Slot::Year(_) => {}
        }
    }
    // Episode numbers with no season: absolute numbers in an anime-style
    // name (`[Grp] Title-E36`), else a mini-series (`Band.of.Brothers.E05`).
    if p.episodes.seasons.is_empty() && !p.episodes.episodes.is_empty() {
        if anime || p.episodes.episodes.iter().any(|e| *e > 99) {
            p.episodes.absolute = std::mem::take(&mut p.episodes.episodes);
        } else {
            p.episodes.seasons.push(1);
        }
    }
    p.episodes.full_season = !p.episodes.seasons.is_empty()
        && p.episodes.episodes.is_empty()
        && p.episodes.absolute.is_empty()
        && p.episodes.air_date.is_none();
    // `German.DL` and `German.ML` are the words of German groups for a
    // release that has more than the German audio.
    if p.languages == ["German"] {
        p.original_language |= ev.german_dual || ev.german_multi;
        if ev.german_multi {
            p.languages.push("English");
        }
    }
    if !editions.is_empty() {
        let joined = editions.join(" ").replace(['.', '_'], " ");
        p.edition = Some(joined);
    }
    if ev.disc_codec && ev.encoded {
        ev.disc_codec = false;
    }
    p.resolution = ev.resolution;
    p.source = ev.source;
    // `Movie.2014.4K.COMPLETE.2160p.UltraHD.Blu-ray`: a full disc.
    if p.episodes.complete
        && p.episodes.seasons.is_empty()
        && ev.source == Source::Bluray
        && !ev.encoded
        && !ev.rip
        && ev.modifier == Modifier::None
    {
        ev.modifier = Modifier::BrDisk;
    }
    p.modifier = ev.modifier;
    p.quality = quality::quality(&ev);
    // Sonarr has no DVD-R quality: a DVD image of episodes is DVD.
    if p.quality == Quality::DvdR && !p.episodes.is_empty() {
        p.quality = Quality::Dvd;
    }
    if p.quality == Quality::Unknown {
        p.quality = quality::from_extension(p.extension.as_deref());
    }
    if p.title.is_empty() && p.episodes.is_empty() && p.quality == Quality::Unknown {
        p.junk = Some(Junk::Obfuscated);
    }
    p
}

fn push_unique(v: &mut Vec<&'static str>, x: &'static str) {
    if !v.contains(&x) {
        v.push(x);
    }
}

fn apply<'a>(
    p: &mut Parsed,
    ev: &mut Evidence,
    editions: &mut Vec<&'a str>,
    w: &Word,
    text: &'a str,
) {
    match w.tag {
        Tag::Resolution(r) => {
            if ev.resolution.is_none() || ev.uhd_hint {
                ev.resolution = Some(r);
                ev.uhd_hint = false;
            }
        }
        Tag::UhdHint => {
            if ev.resolution.is_none() {
                ev.resolution = Some(2160);
                ev.uhd_hint = true;
            }
        }
        Tag::Source(src) => {
            ev.source = src;
        }
        Tag::RipSource(src) => {
            ev.source = src;
            ev.rip = true;
        }
        Tag::SourceResolution(src, r) => {
            ev.source = src;
            if ev.resolution.is_none() {
                ev.resolution = Some(r);
            }
        }
        Tag::BlurayDisk => {
            ev.source = Source::Bluray;
            ev.modifier = Modifier::BrDisk;
        }
        Tag::Modifier(m) => {
            if ev.modifier != Modifier::BrDisk {
                ev.modifier = m;
            }
        }
        Tag::Encoder(c) => {
            ev.encoded = true;
            ev.any_codec = true;
            p.codec.get_or_insert(c);
        }
        Tag::Codec(c) => {
            ev.disc_codec = true;
            ev.any_codec = true;
            p.codec.get_or_insert(c);
        }
        Tag::BitDepth(b) => p.bit_depth = Some(b),
        Tag::Hdr(h) => push_unique(&mut p.hdr, h),
        Tag::Audio(a) => {
            push_unique(&mut p.audio, a);
            // `DDP5.1` carries its channels.
            if p.channels.is_none() {
                let b = text.as_bytes();
                if b.len() >= 3 && b[b.len() - 2] == b'.' && b[b.len() - 3].is_ascii_digit() {
                    p.channels = match text.get(text.len() - 3..).unwrap_or("") {
                        "5.1" => Some("5.1"),
                        "7.1" => Some("7.1"),
                        "2.0" => Some("2.0"),
                        "1.0" => Some("1.0"),
                        "6.1" => Some("6.1"),
                        "2.1" => Some("2.1"),
                        "5.0" => Some("5.0"),
                        _ => None,
                    };
                }
            }
        }
        Tag::Channels(c) => {
            p.channels.get_or_insert(c);
        }
        Tag::Service(sv) => {
            p.service.get_or_insert(sv);
        }
        Tag::Language(l) => push_unique(&mut p.languages, l),
        Tag::Original => p.original_language = true,
        Tag::GermanDual => ev.german_dual = true,
        Tag::GermanMulti => ev.german_multi = true,
        Tag::Multi => p.multi = true,
        Tag::Dual => p.dual = true,
        Tag::Edition => editions.push(text),
        Tag::Proper => p.revision.version = p.revision.version.max(2),
        Tag::Repack => {
            p.revision.version = p.revision.version.max(2);
            p.revision.repack = true;
        }
        Tag::RepackN(v) => {
            p.revision.version = p.revision.version.max(v);
            p.revision.repack = true;
        }
        Tag::Real => p.revision.real = p.revision.real.saturating_add(1),
        Tag::Version(v) => p.revision.version = p.revision.version.max(v),
        Tag::HardSub => {
            p.hardcoded_subs.get_or_insert_with(|| text.to_string());
        }
        Tag::Other => {}
    }
}
