//! The default naming formats: what a path relative to a library root says
//! about the movie or show it holds. Port of `internal/catalog/scan/parse.go`.

use std::sync::OnceLock;

use regex::Regex;

/// What the default naming format yields for one movie file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedMovie {
    /// The title.
    pub title: String,
    /// The release year; 0 when the name carries none.
    pub year: i64,
    /// The edition, e.g. `Director's Cut`; empty when none.
    pub edition: String,
}

impl ParsedMovie {
    /// The key that groups files of the same movie.
    pub fn key(&self) -> String {
        format!("{}|{}", self.title.to_lowercase(), self.year)
    }
}

/// One episode of a series.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EpisodeRef {
    /// The season number.
    pub season: i64,
    /// The episode number.
    pub number: i64,
}

/// What the default show naming format yields for one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedShow {
    /// The series title.
    pub title: String,
    /// The series year; 0 unknown.
    pub year: i64,
    /// The episodes the file covers, ordered; empty when it carries no marker.
    pub episodes: Vec<EpisodeRef>,
    /// The name gives the season (`S02E05`, `2x05`, `Season 2 Episode 5`).
    /// When it does not (`Show - 005.mkv`, `Episode 5`), the season is the
    /// folder's and the number may be an absolute one: Sonarr's anime naming
    /// puts absolute numbers in season folders. See
    /// [`crate::at_absolute_in_season`].
    pub named_season: bool,
}

impl ParsedShow {
    /// Whether the file is an episode of a series the scan can name: it has an
    /// episode number and a title.
    pub fn placed(&self) -> bool {
        !self.episodes.is_empty() && !self.title.is_empty()
    }

    /// The key that groups files of the same series.
    pub fn key(&self) -> String {
        format!("{}|{}", self.title.to_lowercase(), self.year)
    }
}

/// Lowercases a title and drops a leading article.
pub fn sort_title(title: &str) -> String {
    let t = title.trim().to_lowercase();
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = t.strip_prefix(article) {
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    t
}

// Every pattern below is a literal, so `Regex::new` cannot fail here in
// practice: a typo would fail the ported Go parse tests on the first run, and
// each expect names its pattern for that case.
fn edition_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s*\{edition-([^}]+)\}").expect("edition regex"))
}

/// `Title (2021)` optionally followed by ` - Edition`.
fn paren_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(.*?)\s*\(((?:18|19|20|21)\d{2})\)\s*(?:-\s*(.+))?$").expect("paren year")
    })
}

/// Scene style: `Title.2021.1080p...` or `Title 2021 ...`.
fn scene_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.+?)[. _]((?:19|20)\d{2})(?:[. _]|$)").expect("scene year"))
}

fn spaces() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s+").expect("spaces"))
}

/// `S01E02`, `S01.E02` or `S01 E02`, optionally followed by more episodes:
/// `E03`, `-E03`. Names are matched with their underscores turned into spaces
/// (see [`parse_show`]), because `\b` does not see an underscore as a break.
fn season_episodes() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bS(\d{1,4})[ .]?E(\d{1,4})((?:(?:[ .]?-?|[ .]?[-+&][ .]?)(?:S\d{1,4})?E\d{1,4})*)")
            .expect("season episodes")
    })
}

fn extra_episode() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(-?)[ .]?(?:S(\d{1,4})|(\d{1,2})x)?[Ex]?(\d{1,4})").expect("extra episode")
    })
}

/// The episodes that a marker names after its first one, `first` of `season`:
/// `more` is the rest of the marker (`E02E03`, `-E03`, `-S01E02`, `x02`,
/// `-1x02`) and `after` the name behind it (`-03`). Two numbers with a dash are
/// a range. Another season ends the list.
fn more_episodes(season: Option<i64>, first: i64, more: &str, after: &str) -> Vec<i64> {
    let mut numbers = vec![first];
    let add = |number: i64, range: bool, numbers: &mut Vec<i64>| {
        let last = numbers[numbers.len() - 1];
        if range && number > last && number <= last + MAX_RANGE {
            numbers.extend(last + 1..=number);
        } else if !numbers.contains(&number) {
            numbers.push(number);
        }
    };
    for part in extra_episode().captures_iter(more) {
        let named = part.get(2).or(part.get(3));
        if named.is_some_and(|named| named.as_str().parse().ok() != season) {
            return numbers;
        }
        add(part[4].parse().unwrap_or(0), &part[1] == "-", &mut numbers);
    }
    if let Some(range) = episode_range_tail().captures(after) {
        let end: i64 = range[1].parse().unwrap_or(0);
        let last = numbers[numbers.len() - 1];
        if end > last && end <= last + MAX_RANGE {
            add(end, true, &mut numbers);
        }
    }
    numbers
}

/// What follows `S01E01` in `S01E01-03`: a range of episodes.
fn episode_range_tail() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^-(\d{1,4})(?:[^0-9]|$)").expect("episode range tail"))
}

/// The longest range `S01E01-03` may span.
const MAX_RANGE: i64 = 30;

/// `Season 1 Episode 2`.
fn season_word_episode() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\bseason[ .-]*(\d{1,4})[ .-]*(?:episode|ep)\.?[ .-]*(\d{1,4})\b")
            .expect("season word episode")
    })
}

/// `1x02`.
fn cross_episode() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(\d{1,2})x(\d{1,4})((?:-?x\d{1,4}|-\d{1,2}x\d{1,4})*)\b")
            .expect("cross episode")
    })
}

/// `Episode 4`, `Ep 04`, `Ep.4`, `EP04v2`: an episode number with no season.
fn episode_word() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(?:episodes?|ep)\.?[ .-]*(\d{1,4})()(?:v\d)?\b").expect("episode word")
    })
}

/// `E04` on its own (two digits or more, so `E3` is not one).
fn bare_e() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\bE(\d{2,4})((?:-?E\d{2,4})*)(?:v\d)?\b").expect("bare e"))
}

/// A year in parentheses: `Title (1999)`.
fn paren_year_anywhere() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\((?:19|20)\d{2}\)").expect("paren year anywhere"))
}

/// A trailing year in a dot- or space-separated name: `Show.Name.2020`.
fn trailing_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(.+?)[. _]((?:19|20)\d{2})$").expect("trailing year"))
}

/// Folder names that carry a season but no series title.
fn season_dir() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(?:(?:season|series|staffel|saison|temporada)[ ._-]*(\d{1,4})(?:[ ._-]*\((?:19|20)\d{2}\))?|s(\d{1,2})|specials?)$",
        )
        .expect("season dir")
    })
}

/// The season a season folder name stands for (`Specials` is 0); `None` for
/// any other name.
fn season_of_dir(name: &str) -> Option<i64> {
    let caps = season_dir().captures(name)?;
    let digits = caps.get(1).or_else(|| caps.get(2));
    Some(digits.map_or(0, |m| m.as_str().parse().unwrap_or(0)))
}

/// Go's `path.Base`.
pub(crate) fn path_base(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        Some(i) => trimmed[i + 1..].to_string(),
        None => trimmed.to_string(),
    }
}

/// Go's `path.Ext`.
pub(crate) fn path_ext(path: &str) -> String {
    let base = path_base(path);
    match base.rfind('.') {
        Some(i) => base[i..].to_string(),
        None => String::new(),
    }
}

/// Go's `path.Dir`.
pub(crate) fn path_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => clean_path(&path[..i]),
        None => ".".to_string(),
    }
}

/// Go's `path.Clean` for the shapes the scanner sees.
fn clean_path(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let rooted = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), Some(&last) if last != "..") {
                    parts.pop();
                } else if !rooted {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if rooted {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

/// Go's `path.Join`.
pub fn path_join(rel: &str, name: &str) -> String {
    if rel.is_empty() {
        return name.to_string();
    }
    format!("{rel}/{name}")
}

/// The release year of a film file name; 0 when it carries none. A date stamp
/// (`02.10.2025_WEBDL_clip`) is no release year.
pub fn film_year(name: &str) -> i64 {
    if date_like().is_match(name) {
        return 0;
    }
    parse_movie(name).year
}

/// Applies the default naming format to a path relative to the library root.
pub fn parse_movie(rel: &str) -> ParsedMovie {
    let rel = rel.replace('\\', "/");
    let stem = strip_ext(&path_base(&rel));

    let p = parse_name(&stem);
    if p.year == 0 {
        let dir = path_base(&path_dir(&rel));
        if dir != "." && dir != "/" {
            let d = parse_name(&dir);
            if d.year != 0 {
                return ParsedMovie {
                    title: d.title,
                    year: d.year,
                    edition: first_non_empty(&p.edition, &d.edition),
                };
            }
        }
    }
    p
}

fn strip_ext(name: &str) -> String {
    let ext = path_ext(name);
    if ext.is_empty() {
        name.to_string()
    } else {
        name[..name.len() - ext.len()].to_string()
    }
}

/// What a file name says about its episodes, before the title is cut out.
struct Marker {
    /// Where the marker starts in the name (the title is what comes before).
    start: usize,
    /// The season it names; `None` when it names none (the folders decide).
    season: Option<i64>,
    /// The episode numbers, in order.
    numbers: Vec<i64>,
}

/// Whether `season` can be a season number: up to 100, or a year (`S2024E05`).
fn plausible_season(season: i64) -> bool {
    season <= 100 || (1900..=2099).contains(&season)
}

/// The episode marker of a name (underscores already turned into spaces), by
/// strength: `S01E02`, `Season 1 Episode 2`, `1x02`, then the markers that
/// carry no season (`Episode 4`, `Ep 04`, `E04`).
fn find_marker(stem: &str) -> Option<Marker> {
    for m in season_episodes().captures_iter(stem) {
        let season: i64 = m[1].parse().unwrap_or(0);
        if !plausible_season(season) {
            continue;
        }
        // Cannot fail: group 0 is the whole match, and a match always has it.
        let whole = m.get(0).expect("match has group 0");
        let numbers = more_episodes(
            Some(season),
            m[2].parse().unwrap_or(0),
            &m[3],
            &stem[whole.end()..],
        );
        return Some(Marker {
            start: whole.start(),
            season: Some(season),
            numbers,
        });
    }
    if let Some(m) = season_word_episode().captures(stem) {
        let season: i64 = m[1].parse().unwrap_or(0);
        if plausible_season(season) {
            // Cannot fail: group 0 is the whole match.
            let whole = m.get(0).expect("match has group 0");
            return Some(Marker {
                start: whole.start(),
                season: Some(season),
                numbers: more_episodes(
                    Some(season),
                    m[2].parse().unwrap_or(0),
                    "",
                    &stem[whole.end()..],
                ),
            });
        }
    }
    if let Some(m) = cross_episode().captures(stem) {
        // Cannot fail: group 0 is the whole match.
        let whole = m.get(0).expect("match has group 0");
        let season = m[1].parse().unwrap_or(0);
        return Some(Marker {
            start: whole.start(),
            season: Some(season),
            numbers: more_episodes(
                Some(season),
                m[2].parse().unwrap_or(0),
                &m[3],
                &stem[whole.end()..],
            ),
        });
    }
    for re in [episode_word(), bare_e()] {
        if let Some(m) = re.captures(stem) {
            // Cannot fail: group 0 is the whole match.
            let whole = m.get(0).expect("match has group 0");
            // `Star Wars Episode 1 - The Phantom Menace (1999)`: a film year
            // after the number makes it a film in a series of films. A year
            // before it (`Show (2020) - Episode 4`) is the show's.
            if paren_year_anywhere().is_match(&stem[whole.end()..]) {
                continue;
            }
            return Some(Marker {
                start: whole.start(),
                season: None,
                numbers: more_episodes(
                    None,
                    m[1].parse().unwrap_or(0),
                    &m[2],
                    &stem[whole.end()..],
                ),
            });
        }
    }
    None
}

/// The season of the nearest season folder above `rel` (`Specials` is 0);
/// 1 when there is none.
fn folder_season(rel: &str) -> i64 {
    let mut dir = path_dir(rel);
    for _ in 0..3 {
        let base = path_base(&dir);
        if base == "." || base == "/" || base.is_empty() {
            break;
        }
        if let Some(season) = season_of_dir(&base) {
            return season;
        }
        let parent = path_dir(&dir);
        if parent == dir {
            break;
        }
        dir = parent;
    }
    1
}

/// Applies the default show naming format to a path relative to the root,
/// looking at the one file only. A file that numbers its episode only by a bare
/// number (`Show - 03.mkv`) needs its siblings to say so: see
/// [`episodes_in_folder`].
pub fn parse_show(rel: &str) -> ParsedShow {
    let rel = rel.replace('\\', "/");
    let stem = strip_ext(&path_base(&rel));
    // An underscore is a separator in a file name, but a word character to `\b`.
    let spaced = stem.replace('_', " ");

    let mut episodes: Vec<EpisodeRef> = Vec::new();
    let mut named_season = false;
    let (mut title, mut year) = if let Some(marker) = find_marker(&spaced) {
        named_season = marker.season.is_some();
        let season = marker.season.unwrap_or_else(|| folder_season(&rel));
        for number in marker.numbers {
            episodes.push(EpisodeRef { season, number });
        }
        split_title_year(&spaced[..marker.start])
    } else {
        // No episode marker: keep the title and year the movie parser would
        // find, leaving episodes empty for the caller to skip.
        let movie = parse_name(&stem);
        (movie.title, movie.year)
    };

    let (dir_title, dir_year) = show_dir_hints(&rel);
    if title.is_empty() {
        title = dir_title;
    }
    if year == 0 {
        year = dir_year;
    }
    ParsedShow {
        title: tidy_title(&title),
        year,
        episodes,
        named_season,
    }
}

/// Group names and tags that end the title part of a release name.
fn release_tag() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)[ ._-](?:\d{3,4}[pi]|[48]k|x26[45]|h[ .]?26[45]|hevc|avc|10bits?|web[ .-]?dl|webrip|blu-?ray|bdrip|brrip|dvdrip|hdtv|hdrip|aac\d?|flac|ac3|dts|ddp?\d?)(?:[ ._-]|$)",
        )
        .expect("release tag")
    })
}

/// A bracketed group or tag: `[SubsPlease]`, `[1080p]`, `(BD)`.
fn bracketed() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\[[^\]]*\]|\([^)]*\)").expect("bracketed"))
}

/// A date: `02.10.2025`, `2024-03-15`, `15.03.24` (an underscore after it is
/// no break to `\b`, so the edges are spelled out).
fn date_like() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|[^0-9])\d{1,4}[._-]\d{1,2}[._-]\d{2,4}(?:[^0-9]|$)").expect("date like")
    })
}

/// A year in a name: `2013`, `(1995)`.
fn any_year() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(?:19|20)\d{2}\b").expect("any year"))
}

/// A word of a name.
fn name_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[^ ._\-]+").expect("name token"))
}

/// A bare episode number: `03`, `#03`, `03v2`.
fn bare_number_token() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^#?(\d{1,4})(?:v\d)?$").expect("bare number token"))
}

/// A file name that ends its title in a bare number.
struct BareNumber {
    /// The words before the number, as written.
    title: String,
    /// The number.
    number: i64,
    /// The last number: another one for `01-02`.
    last: i64,
    /// The year the name carries; 0 when none.
    year: i64,
}

/// The bare episode number of a file name (extension removed), if it has one
/// that could be one: the last number outside brackets and before the release
/// tags, that is not a year, not part of a date or a time stamp.
fn bare_number(stem: &str) -> Option<BareNumber> {
    if date_like().is_match(stem) {
        return None;
    }
    let year = any_year()
        .find(stem)
        .and_then(|m| m.as_str().parse().ok())
        .unwrap_or(0);
    let plain = bracketed().replace_all(stem, " ");
    let cut = release_tag()
        .find(&plain)
        .map_or(plain.len(), |m| m.start());
    let plain = &plain[..cut];

    let tokens: Vec<regex::Match> = name_token().find_iter(plain).collect();
    let at = tokens
        .iter()
        .rposition(|t| bare_number_token().is_match(t.as_str()))?;
    let digits = |t: &regex::Match| t.as_str().bytes().all(|b| b.is_ascii_digit());
    // `130114_0730`, `5.1`: a number tied to another by one `_` or `.` is a
    // stamp or a version, not an episode.
    let tied = |a: &regex::Match, b: &regex::Match| {
        digits(a) && digits(b) && matches!(&plain[a.end()..b.start()], "_" | ".")
    };
    if at > 0 && tied(&tokens[at - 1], &tokens[at]) {
        return None;
    }
    if at + 1 < tokens.len() && tied(&tokens[at], &tokens[at + 1]) {
        return None;
    }
    let number: i64 = bare_number_token().captures(tokens[at].as_str())?[1]
        .parse()
        .ok()?;
    if (1900..=2099).contains(&number) {
        return None;
    }
    // `01-02`: a file with two episodes, or three.
    let first = at
        .checked_sub(1)
        .map(|before| tokens[before])
        .filter(|t| digits(t) && digits(&tokens[at]) && &plain[t.end()..tokens[at].start()] == "-");
    let first: Option<i64> = first.and_then(|t| t.as_str().parse().ok());
    let first = first.filter(|first| (1..=MAX_BARE_RANGE).contains(&(number - first)));
    let at = if first.is_some() { at - 1 } else { at };
    let title = tokens[..at]
        .iter()
        .map(|t| t.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    Some(BareNumber {
        title,
        number: first.unwrap_or(number),
        last: number,
        year,
    })
}

/// The most that the last bare number of a file is above its first.
const MAX_BARE_RANGE: i64 = 3;

/// A run of bare-numbered files needs at least this many.
const MIN_RUN: usize = 3;

/// The shows the files `names` of folder `dir_rel` (relative to the library
/// root; `""` for the root) hold, in the order of `names`: one entry each, with
/// no episodes for a file that is no episode. This is the one definition of
/// "an episode" that the scanner and the folder guess share, so they cannot
/// disagree about what a shows library holds.
///
/// A file is an episode when its own name says so ([`parse_show`]), or when its
/// name ends in a bare number and the folder holds a run of such names: at
/// least [`MIN_RUN`] files with the same words before the number, distinct and
/// mostly consecutive numbers, and at least half of the folder's files
/// (`[Group] Show - 03 [1080p].mkv`, `Show/01.mkv`). A number alone is too weak
/// a sign: it is also a year, a size, a time stamp or the second film of a
/// series. Names that carry different years are films, never a run.
pub fn episodes_in_folder(dir_rel: &str, names: &[String]) -> Vec<ParsedShow> {
    let dir = dir_rel.replace('\\', "/");
    let mut shows: Vec<ParsedShow> = names
        .iter()
        .map(|name| parse_show(&path_join(&dir, name)))
        .collect();

    let mut groups: std::collections::HashMap<String, Vec<(usize, BareNumber)>> =
        std::collections::HashMap::new();
    for (i, name) in names.iter().enumerate() {
        if !shows[i].episodes.is_empty() {
            continue;
        }
        if let Some(bare) = bare_number(&strip_ext(name)) {
            groups
                .entry(bare.title.to_lowercase())
                .or_default()
                .push((i, bare));
        }
    }
    for members in groups.into_values() {
        if members.len() < MIN_RUN || members.len() * 2 < names.len() {
            continue;
        }
        let mut numbers: Vec<i64> = members
            .iter()
            .flat_map(|(_, b)| b.number..=b.last)
            .collect();
        let named = numbers.len();
        numbers.sort_unstable();
        numbers.dedup();
        let (low, high) = (numbers[0], numbers[numbers.len() - 1]);
        if numbers.len() != named || high - low + 1 > 2 * named as i64 {
            continue;
        }
        // Films with years in their names, each its own year, are not episodes.
        let mut years: Vec<i64> = members.iter().map(|(_, b)| b.year).collect();
        years.sort_unstable();
        years.dedup();
        if years.len() > 1 {
            continue;
        }
        for (i, bare) in members {
            let full = path_join(&dir, &names[i]);
            let (dir_title, dir_year) = show_dir_hints(&full);
            let title = if bare.title.is_empty() {
                dir_title
            } else {
                bare.title
            };
            shows[i] = ParsedShow {
                title: tidy_title(&title),
                year: if bare.year != 0 { bare.year } else { dir_year },
                episodes: (bare.number..=bare.last)
                    .map(|number| EpisodeRef {
                        season: folder_season(&full),
                        number,
                    })
                    .collect(),
                named_season: false,
            };
        }
    }
    shows
}

/// Separates a title from a trailing `(2020)` or `.2020`.
fn split_title_year(s: &str) -> (String, i64) {
    let s = s
        .trim()
        .trim_matches(|c| c == ' ' || c == '-' || c == '.' || c == '_');
    if s.is_empty() {
        return (String::new(), 0);
    }
    if let Some(m) = paren_year().captures(s) {
        let year = m[2].parse().unwrap_or(0);
        return (m[1].trim().to_string(), year);
    }
    if let Some(m) = trailing_year().captures(s) {
        let year = m[2].parse().unwrap_or(0);
        return (m[1].trim().to_string(), year);
    }
    (s.to_string(), 0)
}

/// The series title and year from the folders above the file, skipping season
/// folders. The nearest folder wins.
/// The show folder of the episode file at `rel` (relative to the library
/// root): its nearest folder that is not a season folder, looking up as far
/// as [`show_dir_hints`] does. `None` for a file at the root or under season
/// folders only.
pub fn show_folder(rel: &str) -> Option<String> {
    let rel = rel.replace('\\', "/");
    let mut dir = path_dir(&rel);
    for _ in 0..3 {
        let base = path_base(&dir);
        if base == "." || base == "/" || base.is_empty() {
            return None;
        }
        if !season_dir().is_match(&base) {
            return Some(dir);
        }
        let parent = path_dir(&dir);
        if parent == dir {
            return None;
        }
        dir = parent;
    }
    None
}

fn show_dir_hints(rel: &str) -> (String, i64) {
    let mut title = String::new();
    let mut year = 0;
    let mut dir = path_dir(rel);
    for _ in 0..3 {
        let base = path_base(&dir);
        if base == "." || base == "/" || base.is_empty() {
            break;
        }
        if !season_dir().is_match(&base) {
            let (t, y) = split_title_year(&base);
            if title.is_empty() {
                title = t;
            }
            if year == 0 {
                year = y;
            }
        }
        let parent = path_dir(&dir);
        if parent == dir {
            break;
        }
        dir = parent;
    }
    (title, year)
}

fn parse_name(name: &str) -> ParsedMovie {
    let mut edition = String::new();
    let mut name = name.to_string();
    if let Some(m) = edition_tag().captures(&name) {
        edition = m[1].trim().to_string();
        name = edition_tag().replace_all(&name, "").into_owned();
    }
    let name = name.trim();
    if let Some(m) = paren_year().captures(name) {
        let year = m[2].parse().unwrap_or(0);
        return ParsedMovie {
            title: tidy_title(&m[1]),
            year,
            edition: first_non_empty(&edition, m.get(3).map(|g| g.as_str()).unwrap_or("")),
        };
    }
    if let Some(m) = scene_year().captures(name) {
        let year = m[2].parse().unwrap_or(0);
        return ParsedMovie {
            title: tidy_title(&m[1]),
            year,
            edition,
        };
    }
    ParsedMovie {
        title: tidy_title(name),
        year: 0,
        edition,
    }
}

/// Turns dot- or underscore-separated names into spaced titles.
fn tidy_title(s: &str) -> String {
    let s = if s.contains(' ') {
        s.to_string()
    } else {
        s.replace(['.', '_'], " ")
    };
    spaces().replace_all(s.trim(), " ").into_owned()
}

fn first_non_empty(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else {
        a.to_string()
    }
}

fn video_exts() -> &'static [&'static str] {
    &[
        ".mkv", ".mp4", ".m4v", ".webm", ".mov", ".avi", ".ts", ".m2ts",
    ]
}

/// Whether `name` has a video extension and is not hidden.
pub fn is_video_file(name: &str) -> bool {
    let base = path_base(name);
    !base.starts_with('.') && video_exts().contains(&path_ext(&base).to_lowercase().as_str())
}

/// Whether `name` is a season folder (`Season 1`, `S02`, `Specials`).
pub fn is_season_dir(name: &str) -> bool {
    season_dir().is_match(name)
}

#[cfg(test)]
mod tests;
