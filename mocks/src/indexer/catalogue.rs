//! The releases the mock lists: made once from the titles and the seed, then
//! searched by the API.

use std::collections::HashMap;

use sha1::{Digest, Sha1};

use super::{IndexerTitle, TitleKind};
use crate::rng::Rng;

/// What makes a release a trap for the client, beyond its name and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    /// `PROPER`: a fix of an earlier release of the same group or another.
    Proper,
    /// `REPACK`: the same group's fix of its own release.
    Repack,
    /// A German dub only (`GERMAN`, not the dual-language `GERMAN.DL`): the
    /// wrong language for a film made in English.
    WrongLanguage,
    /// Holds only the sample clip: a normal name, a tiny size.
    SampleOnly,
    /// A fake: a normal name and size, but its video is an `.exe`.
    Fake,
}

/// One release the indexer lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockRelease {
    /// The indexer's id for it: `m<tmdb>-v<n>` for a film,
    /// `s<tvdb>-s01e02-v<n>` for an episode, `s<tvdb>-s01-v<n>` for a season
    /// (`x<index>` when the title has no such id).
    pub guid: String,
    /// The release name.
    pub name: String,
    /// The index of its title in the indexer's titles.
    pub title: usize,
    /// Film or show.
    pub kind: TitleKind,
    /// The season, for a show.
    pub season: Option<u32>,
    /// The episode; `None` for a season pack.
    pub episode: Option<u32>,
    /// 480, 720, 1080 or 2160.
    pub resolution: u32,
    /// The Newznab subcategory (`2040` Movies/HD, `5045` TV/UHD, ...).
    pub category: u32,
    /// The size of all its files, in bytes.
    pub size: u64,
    /// When it was posted, Unix seconds.
    pub published: i64,
    /// How often it was downloaded.
    pub grabs: u32,
    /// Torrent seeders.
    pub seeders: u32,
    /// Torrent leechers.
    pub leechers: u32,
    /// The trap it is, if any.
    pub edge: Option<Edge>,
    /// Its files: `(name, bytes)`.
    pub files: Vec<(String, u64)>,
    /// The torrent's info hash, lower-case hex.
    pub info_hash: String,
}

impl MockRelease {
    /// The audio language, when it is not the original.
    pub fn language(&self) -> Option<&'static str> {
        (self.edge == Some(Edge::WrongLanguage)).then_some("German")
    }

    /// The Newznab top-level category (`2000`, `5000`).
    pub fn parent_category(&self) -> u32 {
        self.category / 1000 * 1000
    }

    /// The torrent's piece length and piece hashes, fixed by the guid.
    pub(super) fn pieces(&self) -> (u64, Vec<u8>) {
        let mut length: u64 = 256 * 1024;
        while self.size / length > 1000 {
            length *= 2;
        }
        let count = self.size.div_ceil(length).max(1);
        let mut pieces = Vec::with_capacity(count as usize * 20);
        for n in 0..count {
            pieces.extend_from_slice(&Sha1::digest(format!("{}:{n}", self.guid)));
        }
        (length, pieces)
    }
}

/// One kind of release: the part of the name after the title, and what it
/// means.
struct Variant {
    tail: &'static str,
    resolution: u32,
    category: u32,
    /// MB per minute of runtime.
    rate: u64,
    groups: &'static [&'static str],
    edge: Option<Edge>,
}

const WEB: &[&str] = &["NTb", "FLUX", "CMRG", "SMURF", "EDITH", "KiNGS"];
const WEBRIP: &[&str] = &["YTS", "PSA", "RARBG", "MeGusta"];
const BLURAY: &[&str] = &["SPARKS", "AMIABLE", "GECKOS", "DON", "ROVERS"];
const UHD: &[&str] = &["FraMeSToR", "TERMiNAL", "SWTYBLZ"];
const HDTV: &[&str] = &["LOL", "DIMENSION", "KILLERS", "AVS"];
const SD: &[&str] = &["mSD", "ION10", "TBS"];
const GERMAN: &[&str] = &["WvF", "4SJ", "SAUERKRAUT"];

const fn v(
    tail: &'static str,
    resolution: u32,
    category: u32,
    rate: u64,
    groups: &'static [&'static str],
    edge: Option<Edge>,
) -> Variant {
    Variant {
        tail,
        resolution,
        category,
        rate,
        groups,
        edge,
    }
}

/// A film's releases, in guid order.
const MOVIE: &[Variant] = &[
    v(
        "2160p.UHD.BluRay.x265.10bit.HDR.DTS-HD.MA.7.1",
        2160,
        2045,
        100,
        UHD,
        None,
    ),
    v(
        "2160p.WEB-DL.DDP5.1.Atmos.DV.HDR.H.265",
        2160,
        2045,
        80,
        WEB,
        None,
    ),
    v("1080p.BluRay.x264.DTS", 1080, 2040, 40, BLURAY, None),
    v("1080p.WEB-DL.DDP5.1.H.264", 1080, 2040, 30, WEB, None),
    v(
        "1080p.WEBRip.x265.10bit.AAC5.1",
        1080,
        2040,
        20,
        WEBRIP,
        None,
    ),
    v("720p.BluRay.x264.DTS", 720, 2040, 25, BLURAY, None),
    v("720p.WEBRip.x264.AAC", 720, 2040, 12, WEBRIP, None),
    v("480p.WEB-DL.x264.AAC", 480, 2030, 8, SD, None),
    v(
        "PROPER.1080p.WEB-DL.DDP5.1.H.264",
        1080,
        2040,
        30,
        WEB,
        Some(Edge::Proper),
    ),
    v(
        "REPACK.1080p.BluRay.x264.DTS",
        1080,
        2040,
        40,
        BLURAY,
        Some(Edge::Repack),
    ),
    v(
        "GERMAN.1080p.WEB.H264",
        1080,
        2010,
        30,
        GERMAN,
        Some(Edge::WrongLanguage),
    ),
    v(
        "1080p.BluRay.x264",
        1080,
        2040,
        40,
        BLURAY,
        Some(Edge::SampleOnly),
    ),
    v(
        "1080p.WEB-DL.DDP5.1.H.264",
        1080,
        2040,
        30,
        WEB,
        Some(Edge::Fake),
    ),
];

/// Every episode's releases.
const EPISODE: &[Variant] = &[
    v("2160p.WEB-DL.DDP5.1.H.265", 2160, 5045, 60, WEB, None),
    v("1080p.WEB-DL.DDP5.1.H.264", 1080, 5040, 30, WEB, None),
    v("720p.HDTV.x264", 720, 5040, 15, HDTV, None),
    v("480p.WEBRip.x264", 480, 5030, 8, SD, None),
];

/// The extra releases of a season's first episode.
const FIRST_EPISODE: &[Variant] = &[
    v(
        "PROPER.1080p.WEB-DL.DDP5.1.H.264",
        1080,
        5040,
        30,
        WEB,
        Some(Edge::Proper),
    ),
    v(
        "GERMAN.1080p.WEB.H264",
        1080,
        5020,
        30,
        GERMAN,
        Some(Edge::WrongLanguage),
    ),
    v(
        "1080p.WEB-DL.DDP5.1.H.264",
        1080,
        5040,
        30,
        WEB,
        Some(Edge::SampleOnly),
    ),
    v(
        "1080p.WEB-DL.DDP5.1.H.264",
        1080,
        5040,
        30,
        WEB,
        Some(Edge::Fake),
    ),
];

/// The extra release of a season's second episode.
const SECOND_EPISODE: &[Variant] = &[v(
    "REPACK.720p.HDTV.x264",
    720,
    5040,
    15,
    HDTV,
    Some(Edge::Repack),
)];

/// A season's packs.
const SEASON: &[Variant] = &[
    v("2160p.WEB-DL.DDP5.1.H.265", 2160, 5045, 60, WEB, None),
    v("1080p.BluRay.x264", 1080, 5040, 40, BLURAY, None),
    v("720p.WEBRip.x264", 720, 5040, 12, WEBRIP, None),
];

const MB: u64 = 1_000_000;
const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

/// The titles and their releases, newest first.
#[derive(Debug)]
pub(super) struct Catalogue {
    titles: Vec<IndexerTitle>,
    releases: Vec<MockRelease>,
    by_guid: HashMap<String, usize>,
}

/// What a release belongs to, before its variant.
struct Slot<'a> {
    index: usize,
    title: &'a IndexerTitle,
    /// `m603`, `s81189`.
    id: String,
    season: Option<u32>,
    episode: Option<u32>,
    /// Minutes of video.
    minutes: u64,
    /// How long before the anchor it was first posted, seconds.
    age: i64,
}

impl Catalogue {
    pub(super) fn build(titles: Vec<IndexerTitle>, rng: &Rng, anchor: i64) -> Catalogue {
        let mut releases = Vec::new();
        for (index, title) in titles.iter().enumerate() {
            let id = match title.kind {
                TitleKind::Movie => title.tmdb_id.map(|i| format!("m{i}")),
                TitleKind::Show => title.tvdb_id.map(|i| format!("s{i}")),
            }
            .unwrap_or_else(|| format!("x{index}"));
            let mut rng = rng.fork(&id);
            let runtime = u64::from(title.runtime());
            match title.kind {
                TitleKind::Movie => {
                    let slot = Slot {
                        index,
                        title,
                        id,
                        season: None,
                        episode: None,
                        minutes: runtime,
                        age: rng.range(2 * DAY as u64, 120 * DAY as u64) as i64,
                    };
                    add(&mut releases, &slot, MOVIE, 0, &mut rng, anchor);
                }
                TitleKind::Show => {
                    let total: u32 = title.seasons.iter().map(|(_, n)| n).sum();
                    let mut aired = 0;
                    for &(season, count) in &title.seasons {
                        for episode in 1..=count {
                            aired += 1;
                            // One episode a week, the last one a day ago.
                            let age = i64::from(total - aired) * 7 * DAY + DAY;
                            let mut slot = Slot {
                                index,
                                title,
                                id: id.clone(),
                                season: Some(season),
                                episode: Some(episode),
                                minutes: runtime,
                                age,
                            };
                            let mut extra: Vec<&Variant> = Vec::new();
                            if episode == 1 {
                                extra.extend(FIRST_EPISODE);
                            }
                            if episode == 2 {
                                extra.extend(SECOND_EPISODE);
                            }
                            let first = add(&mut releases, &slot, EPISODE, 0, &mut rng, anchor);
                            for (n, variant) in extra.into_iter().enumerate() {
                                add_one(&mut releases, &slot, variant, first + n, &mut rng, anchor);
                            }
                            if episode == count {
                                // The packs come a few days after the last
                                // episode.
                                slot.episode = None;
                                slot.minutes = runtime * u64::from(count);
                                slot.age = (age - 3 * DAY).max(HOUR);
                                add(&mut releases, &slot, SEASON, 0, &mut rng, anchor);
                            }
                        }
                    }
                }
            }
        }
        releases.sort_by(|a, b| {
            b.published
                .cmp(&a.published)
                .then_with(|| a.guid.cmp(&b.guid))
        });
        let by_guid = releases
            .iter()
            .enumerate()
            .map(|(n, r)| (r.guid.clone(), n))
            .collect();
        Catalogue {
            titles,
            releases,
            by_guid,
        }
    }

    pub(super) fn titles(&self) -> &[IndexerTitle] {
        &self.titles
    }

    pub(super) fn releases(&self) -> &[MockRelease] {
        &self.releases
    }

    pub(super) fn release(&self, guid: &str) -> Option<&MockRelease> {
        self.by_guid.get(guid).map(|&n| &self.releases[n])
    }

    /// The releases `search` asks for, newest first.
    pub(super) fn search(&self, search: &Search) -> Vec<&MockRelease> {
        self.releases
            .iter()
            .filter(|r| search.matches(r, &self.titles[r.title]))
            .collect()
    }
}

/// Adds every variant of `variants` for `slot`, numbered from `first`;
/// returns the next number.
fn add(
    out: &mut Vec<MockRelease>,
    slot: &Slot<'_>,
    variants: &[Variant],
    first: usize,
    rng: &mut Rng,
    anchor: i64,
) -> usize {
    for (n, variant) in variants.iter().enumerate() {
        add_one(out, slot, variant, first + n, rng, anchor);
    }
    first + variants.len()
}

fn add_one(
    out: &mut Vec<MockRelease>,
    slot: &Slot<'_>,
    variant: &Variant,
    number: usize,
    rng: &mut Rng,
    anchor: i64,
) {
    let group = rng.pick(variant.groups).copied().unwrap_or("NOGRP");
    let numbers = match (slot.season, slot.episode) {
        (Some(s), Some(e)) => format!(".S{s:02}E{e:02}"),
        (Some(s), None) => format!(".S{s:02}"),
        // A film with no known year (a seed title with no release date).
        _ if slot.title.year == 0 => String::new(),
        _ => format!(".{}", slot.title.year),
    };
    let name = format!(
        "{}{numbers}.{}-{group}",
        scene_name(&slot.title.title),
        variant.tail
    );
    let guid = match (slot.season, slot.episode) {
        (Some(s), Some(e)) => format!("{}-s{s:02}e{e:02}-v{number}", slot.id),
        (Some(s), None) => format!("{}-s{s:02}-v{number}", slot.id),
        _ => format!("{}-v{number}", slot.id),
    };
    // 80 % to 120 % of the usual rate.
    let percent = rng.range(80, 120);
    let video = slot.minutes * variant.rate * MB * percent / 100;
    let nfo = 2_000 + rng.range(0, 6_000);
    let main = match variant.edge {
        Some(Edge::SampleOnly) => (
            format!("{name}-sample.mkv"),
            30 * MB + rng.range(0, 40 * MB),
        ),
        Some(Edge::Fake) => (format!("{name}.mkv.exe"), video),
        _ => (format!("{name}.mkv"), video),
    };
    let files = vec![main, (format!("{name}.nfo"), nfo)];
    let size = files.iter().map(|(_, b)| b).sum();
    // Fixes and dubs come later than the release they follow.
    let later = match variant.edge {
        Some(Edge::Proper | Edge::Repack) => DAY,
        Some(Edge::WrongLanguage) => 2 * DAY,
        _ => 0,
    };
    let jitter = rng.range(0, 6 * HOUR as u64) as i64;
    let published = anchor - (slot.age - later - jitter).max(10 * 60);
    let popular = match variant.resolution {
        2160 | 1080 => 3_000,
        720 => 1_500,
        _ => 300,
    };
    let mut release = MockRelease {
        guid,
        name,
        title: slot.index,
        kind: slot.title.kind,
        season: slot.season,
        episode: slot.episode,
        resolution: variant.resolution,
        category: variant.category,
        size,
        published,
        grabs: rng.range(0, popular) as u32,
        // A 480p torrent has no seeders left.
        seeders: if variant.resolution == 480 {
            0
        } else {
            rng.range(1, 400) as u32
        },
        leechers: rng.range(0, 60) as u32,
        edge: variant.edge,
        files,
        info_hash: String::new(),
    };
    release.info_hash = hex(&Sha1::digest(super::feed::torrent_info(&release)));
    out.push(release);
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A title as release names write it: Latin accents folded to ASCII,
/// apostrophes dropped, `&` as `and`, every other run of characters that are
/// not part of a word (spaces, punctuation, symbols such as emoji) one dot.
/// Letters, digits and marks of any script stay, as real indexers carry
/// titles in their original script (`לילה.בעיר`, `静かな川`).
pub(crate) fn scene_name(title: &str) -> String {
    let folded = fold(title).replace(['\'', '’'], "").replace('&', " and ");
    let mut out = String::new();
    for word in folded
        .split(|c: char| !(is_word_char(c) || c == '-'))
        .filter(|w| !w.trim_matches('-').is_empty())
    {
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(word.trim_matches('-'));
    }
    out
}

/// Whether `c` belongs to a word of a title or release name: a letter or
/// digit of any script, or a combining mark (Hebrew points, the vowel signs
/// of Indic scripts, an accent written as its own character).
pub(crate) fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || unicode_normalization::char::is_combining_mark(c)
}

/// `text` composed (NFC: an accent written as its own character joins its
/// letter), then Latin letters with accents as plain ASCII; other characters
/// as they are.
fn fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    text.nfc()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'A',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'È' | 'É' | 'Ê' | 'Ë' => 'E',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'O',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
            'ñ' => 'n',
            'Ñ' => 'N',
            'ç' => 'c',
            'Ç' => 'C',
            c => c,
        })
        .collect()
}

/// The words of `text` for matching a query: lower case, accents folded,
/// apostrophes dropped (`Ocean's` is `oceans`), split at anything else that
/// is not part of a word ([`is_word_char`]).
pub(super) fn words(text: &str) -> Vec<String> {
    fold(text)
        .replace(['\'', '’'], "")
        .to_lowercase()
        .split(|c: char| !is_word_char(c))
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// The search functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Function {
    Search,
    Movie,
    TvSearch,
}

/// What a search asks for.
#[derive(Debug, Clone, Default)]
pub(super) struct Search {
    pub function: Option<Function>,
    /// The query's words; every one must be in the release name.
    pub words: Vec<String>,
    pub imdb: Option<u64>,
    pub tmdb: Option<u32>,
    pub tvdb: Option<u32>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub categories: Vec<u32>,
}

impl Search {
    fn matches(&self, release: &MockRelease, title: &IndexerTitle) -> bool {
        match self.function {
            Some(Function::Movie) if release.kind != TitleKind::Movie => return false,
            Some(Function::TvSearch) if release.kind != TitleKind::Show => return false,
            _ => {}
        }
        // Any id given names the title (a client may send several).
        let ids = [
            self.imdb
                .map(|i| title.imdb_id.as_deref().and_then(imdb_number) == Some(i)),
            self.tmdb.map(|i| title.tmdb_id == Some(i)),
            self.tvdb.map(|i| title.tvdb_id == Some(i)),
        ];
        if ids.iter().any(Option::is_some) && !ids.contains(&Some(true)) {
            return false;
        }
        if let Some(season) = self.season {
            if release.season != Some(season) {
                return false;
            }
            // An episode search lists that episode, not the season's packs.
            if self.episode.is_some() && release.episode != self.episode {
                return false;
            }
        }
        if !self.categories.is_empty()
            && !self
                .categories
                .iter()
                .any(|&c| c == release.category || c == release.parent_category())
        {
            return false;
        }
        if !self.words.is_empty() {
            let name = words(&release.name);
            if !self.words.iter().all(|w| name.contains(w)) {
                return false;
            }
        }
        true
    }
}

/// The number of an IMDb id: `tt0096895`, `0096895` and `96895` are 96895.
pub(super) fn imdb_number(id: &str) -> Option<u64> {
    let digits = id.trim().trim_start_matches("tt").trim_start_matches("TT");
    digits.parse().ok().filter(|&n| n > 0)
}
