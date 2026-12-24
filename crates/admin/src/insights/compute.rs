//! The insights' arithmetic over history rows, with no I/O: which viewings are
//! plays of the range, and the counts and rankings the endpoints answer with.
//! Names and titles are looked up by the caller.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono_tz::Tz;

use moss_platform::timestamp::Timestamp;
use moss_playback::history::logic::{self, Row, MODE_TRANSCODE};

/// The play method of a source's own container and codecs.
pub const METHOD_DIRECT_PLAY: &str = "direct_play";
/// The play method of a new container or converted audio with the video copied.
pub const METHOD_DIRECT_STREAM: &str = "direct_stream";
/// The play method of a re-encoded video.
pub const METHOD_TRANSCODE: &str = "transcode";

/// How a session was delivered: its recorded `play_method`, or, for a row that
/// has none, its `mode` (a remux is a direct play, as no finer fact is known).
pub fn method(row: &Row) -> &'static str {
    match row.play_method.as_str() {
        METHOD_DIRECT_PLAY => METHOD_DIRECT_PLAY,
        METHOD_DIRECT_STREAM => METHOD_DIRECT_STREAM,
        METHOD_TRANSCODE => METHOD_TRANSCODE,
        _ if row.mode == MODE_TRANSCODE => METHOD_TRANSCODE,
        _ => METHOD_DIRECT_PLAY,
    }
}

use super::buckets::{self, WEEK_HOURS};

/// What a request narrows the history to.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// The start of the range, inclusive.
    pub from: Timestamp,
    /// The end of the range, exclusive.
    pub to: Timestamp,
    /// Only plays and sessions in this library.
    pub library_id: Option<String>,
    /// Only this user's plays and sessions.
    pub user_id: Option<String>,
}

impl Filter {
    /// Whether `row` (a session, or a play's first session) is in the range
    /// and passes the filters.
    pub fn admits(&self, row: &Row) -> bool {
        row.started_at >= self.from
            && row.started_at < self.to
            && self
                .library_id
                .as_ref()
                .is_none_or(|id| *id == row.library_id)
            && self.user_id.as_ref().is_none_or(|id| *id == row.user_id)
    }
}

/// A movie or a show, the unit the title lists count in.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TitleKey {
    /// `movie` or `series`.
    pub kind: &'static str,
    /// The movie or series id.
    pub id: String,
}

/// One play: a viewing that is a play, taken at its first session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Play {
    /// Who played.
    pub user_id: String,
    /// `movie` or `episode`.
    pub owner_kind: String,
    /// The movie or episode id.
    pub owner_id: String,
    /// The series of an episode; empty for a movie.
    pub series_id: String,
    /// The library of the first session.
    pub library_id: String,
    /// The start of the first session.
    pub started_at: Timestamp,
    /// The viewing's watch time.
    pub watch_ms: i64,
    /// Whether the viewing completed.
    pub completed: bool,
    /// Whether the play method (the session with the most watch time) is a
    /// remux.
    pub direct: bool,
    /// The play method of that session: one of the `METHOD_` constants.
    pub method: &'static str,
}

impl Play {
    /// The movie or show the play counts for; `None` for an episode whose
    /// series is unknown.
    pub fn title(&self) -> Option<TitleKey> {
        if self.owner_kind == "movie" {
            return Some(TitleKey {
                kind: "movie",
                id: self.owner_id.clone(),
            });
        }
        (!self.series_id.is_empty()).then(|| TitleKey {
            kind: "series",
            id: self.series_id.clone(),
        })
    }
}

/// The plays of the range: one per viewing of `rows` that is a play and
/// whose first session `filter` admits, ordered by start.
///
/// Invariants: each viewing gives at most one play; a play's `started_at`
/// is in `[from, to)`; `watch_ms` and `completed` are its viewing's.
pub fn plays(rows: &[Row], filter: &Filter) -> Vec<Play> {
    logic::viewings(rows)
        .into_iter()
        .filter(|viewing| viewing.play && filter.admits(&rows[viewing.first()]))
        .map(|viewing| {
            let first = &rows[viewing.first()];
            Play {
                user_id: first.user_id.clone(),
                owner_kind: first.owner_kind.clone(),
                owner_id: first.owner_id.clone(),
                series_id: first.series_id.clone(),
                library_id: first.library_id.clone(),
                started_at: first.started_at,
                watch_ms: viewing.watch_ms,
                completed: viewing.completed,
                direct: method(&rows[viewing.method]) != METHOD_TRANSCODE,
                method: method(&rows[viewing.method]),
            }
        })
        .collect()
}

/// The sessions `filter` admits: started in the range, in the library, of
/// the user.
pub fn sessions<'a>(rows: &'a [Row], filter: &Filter) -> Vec<&'a Row> {
    rows.iter().filter(|row| filter.admits(row)).collect()
}

// --- playback ----------------------------------------------------------------

/// One bucket of the playback series.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaybackPoint {
    /// Plays of movies.
    pub movie_plays: i64,
    /// Plays of episodes.
    pub episode_plays: i64,
    /// Watch time of movie plays.
    pub movie_watch_ms: i64,
    /// Watch time of episode plays.
    pub episode_watch_ms: i64,
    /// Plays whose method is a direct play.
    pub direct_plays: i64,
    /// Plays whose method is a direct stream.
    pub direct_stream_plays: i64,
    /// Plays whose method is a transcode.
    pub transcode_plays: i64,
    /// Watch time of direct plays.
    pub direct_watch_ms: i64,
    /// Watch time of direct streams.
    pub direct_stream_watch_ms: i64,
    /// Watch time of transcoded plays.
    pub transcode_watch_ms: i64,
    /// Distinct users with a play in the bucket.
    pub people: i64,
}

/// The plays per bucket of `starts`.
///
/// Invariants: one point per start; each play of `[from, to)` counts in
/// exactly one point; the sum of `movie_plays + episode_plays` over the
/// points is the number of plays, as is the sum of
/// `direct_plays + direct_stream_plays + transcode_plays`.
pub fn playback_series(
    plays: &[Play],
    starts: &[Timestamp],
    from: Timestamp,
    to: Timestamp,
) -> Vec<PlaybackPoint> {
    let mut points = vec![PlaybackPoint::default(); starts.len()];
    let mut people: Vec<HashSet<&str>> = vec![HashSet::new(); starts.len()];
    for play in plays {
        let Some(i) = buckets::index(starts, from, to, play.started_at) else {
            continue;
        };
        let point = &mut points[i];
        if play.owner_kind == "movie" {
            point.movie_plays += 1;
            point.movie_watch_ms += play.watch_ms;
        } else {
            point.episode_plays += 1;
            point.episode_watch_ms += play.watch_ms;
        }
        match play.method {
            METHOD_DIRECT_PLAY => {
                point.direct_plays += 1;
                point.direct_watch_ms += play.watch_ms;
            }
            METHOD_DIRECT_STREAM => {
                point.direct_stream_plays += 1;
                point.direct_stream_watch_ms += play.watch_ms;
            }
            _ => {
                point.transcode_plays += 1;
                point.transcode_watch_ms += play.watch_ms;
            }
        }
        people[i].insert(play.user_id.as_str());
    }
    for (point, people) in points.iter_mut().zip(people) {
        point.people = people.len() as i64;
    }
    points
}

/// Plays by the hour of the week their first session started in `tz`.
///
/// Invariant: [`WEEK_HOURS`] entries summing to the number of plays.
pub fn hours(plays: &[Play], tz: Tz) -> Vec<i64> {
    let mut out = vec![0; WEEK_HOURS];
    for play in plays {
        out[buckets::hour_of_week(play.started_at, tz)] += 1;
    }
    out
}

/// Plays by hour of the day, from the hour-of-week grid [`hours`] makes
/// (Monday 00:00 first): 24 entries.
///
/// Invariant: the entries sum to the grid's sum.
pub fn by_hour(week: &[i64]) -> Vec<i64> {
    let mut out = vec![0; 24];
    for (i, n) in week.iter().enumerate() {
        out[i % 24] += n;
    }
    out
}

/// Plays by day of the week, Monday first, from the hour-of-week grid
/// [`hours`] makes: 7 entries.
///
/// Invariant: the entries sum to the grid's sum.
pub fn by_weekday(week: &[i64]) -> Vec<i64> {
    let mut out = vec![0; 7];
    for (i, n) in week.iter().enumerate() {
        out[(i / 24) % 7] += n;
    }
    out
}

// --- titles --------------------------------------------------------------------

/// What the title lists count for one movie, show or library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stat {
    /// Plays.
    pub plays: i64,
    /// Watch time of the plays.
    pub watch_ms: i64,
    /// Distinct users with a play.
    pub viewers: i64,
    /// Plays that completed.
    pub completed: i64,
}

/// How the top lists are ranked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    /// Most plays first.
    Plays,
    /// Most watch time first.
    Watch,
    /// Most viewers first.
    Viewers,
}

impl Sort {
    /// Reads the wire name.
    pub fn parse(text: &str) -> Option<Sort> {
        match text {
            "plays" => Some(Sort::Plays),
            "watch" => Some(Sort::Watch),
            "viewers" => Some(Sort::Viewers),
            _ => None,
        }
    }

    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Sort::Plays => "plays",
            Sort::Watch => "watch",
            Sort::Viewers => "viewers",
        }
    }

    /// The ranking key of `stat`, largest first: the chosen count, then the
    /// others.
    fn key(self, stat: &Stat) -> (i64, i64, i64) {
        match self {
            Sort::Plays => (stat.plays, stat.watch_ms, stat.viewers),
            Sort::Watch => (stat.watch_ms, stat.plays, stat.viewers),
            Sort::Viewers => (stat.viewers, stat.plays, stat.watch_ms),
        }
    }
}

/// Adds the plays up per key; `key` returning `None` leaves a play out.
///
/// Invariant: each counted play adds 1 to `plays` of exactly one key.
pub fn stats<K: Ord + Clone>(
    plays: &[Play],
    key: impl Fn(&Play) -> Option<K>,
) -> BTreeMap<K, Stat> {
    let mut out: BTreeMap<K, Stat> = BTreeMap::new();
    let mut viewers: BTreeMap<K, HashSet<&str>> = BTreeMap::new();
    for play in plays {
        let Some(k) = key(play) else {
            continue;
        };
        let stat = out.entry(k.clone()).or_default();
        stat.plays += 1;
        stat.watch_ms += play.watch_ms;
        stat.completed += i64::from(play.completed);
        viewers.entry(k).or_default().insert(play.user_id.as_str());
    }
    for (k, users) in viewers {
        if let Some(stat) = out.get_mut(&k) {
            stat.viewers = users.len() as i64;
        }
    }
    out
}

/// The entries ranked by `sort`, largest first, ties by key.
pub fn ranked<K: Ord + Clone>(stats: &BTreeMap<K, Stat>, sort: Sort) -> Vec<(K, Stat)> {
    let mut out: Vec<(K, Stat)> = stats.iter().map(|(k, s)| (k.clone(), s.clone())).collect();
    out.sort_by(|(ka, a), (kb, b)| sort.key(b).cmp(&sort.key(a)).then_with(|| ka.cmp(kb)));
    out
}

/// The titles with at least `min_plays` plays, the largest share of plays
/// that did not complete first, then the most plays, ties by key.
pub fn unfinished<K: Ord + Clone>(stats: &BTreeMap<K, Stat>, min_plays: i64) -> Vec<(K, Stat)> {
    let mut out: Vec<(K, Stat)> = stats
        .iter()
        .filter(|(_, s)| s.plays >= min_plays)
        .map(|(k, s)| (k.clone(), s.clone()))
        .collect();
    // a's share is larger than b's when (a.plays - a.completed) * b.plays >
    // (b.plays - b.completed) * a.plays: compared without division.
    out.sort_by(|(ka, a), (kb, b)| {
        let left = (b.plays - b.completed) * a.plays;
        let right = (a.plays - a.completed) * b.plays;
        left.cmp(&right)
            .then_with(|| b.plays.cmp(&a.plays))
            .then_with(|| ka.cmp(kb))
    });
    out
}

// --- library -------------------------------------------------------------------

/// How many `at` fall in each bucket of `starts`, and the sum of `weight`.
///
/// Invariant: one entry per start.
pub fn per_bucket(
    items: impl IntoIterator<Item = (Timestamp, i64)>,
    starts: &[Timestamp],
    from: Timestamp,
    to: Timestamp,
) -> Vec<(i64, i64)> {
    let mut out = vec![(0, 0); starts.len()];
    for (at, weight) in items {
        if let Some(i) = buckets::index(starts, from, to, at) {
            out[i].0 += 1;
            out[i].1 += weight;
        }
    }
    out
}

/// For each title added in the range (key and added time): the time from
/// added to its first play that started at or after that, `None` when it has
/// none. In the order of `added`.
///
/// Invariants: one entry per `added`; every delay is ≥ 0.
pub fn first_play_delays(added: &[(TitleKey, Timestamp)], plays: &[Play]) -> Vec<Option<i64>> {
    let mut starts: HashMap<TitleKey, Vec<Timestamp>> = HashMap::new();
    for play in plays {
        if let Some(key) = play.title() {
            starts.entry(key).or_default().push(play.started_at);
        }
    }
    added
        .iter()
        .map(|(key, added_at)| {
            starts
                .get(key)
                .and_then(|starts| starts.iter().filter(|at| *at >= added_at).min())
                .map(|at| at.0 - added_at.0)
        })
        .collect()
}

/// For the titles added in the range (key and added time): how many have a
/// play that started at or after they were added, and the median time from
/// added to that first play (`None` when none has).
///
/// Invariant: the count is at most `added.len()`; every delay is ≥ 0.
pub fn first_plays(added: &[(TitleKey, Timestamp)], plays: &[Play]) -> (i64, Option<i64>) {
    let mut delays: Vec<i64> = first_play_delays(added, plays)
        .into_iter()
        .flatten()
        .collect();
    (delays.len() as i64, median(&mut delays))
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The labels of [`first_play_split`], in its order.
pub const FIRST_PLAY_LABELS: [&str; 5] = ["day", "week", "month", "longer", "never"];

/// How many of `delays` (see [`first_play_delays`]) fall within a day, a
/// week (7 days), a month (30 days), longer, and are `None`, in the order of
/// [`FIRST_PLAY_LABELS`]. A delay on a limit counts in the shorter class.
///
/// Invariant: the five counts sum to `delays.len()`.
pub fn first_play_split(delays: &[Option<i64>]) -> [i64; 5] {
    let mut out = [0; 5];
    for delay in delays {
        let class = match delay {
            Some(d) if *d <= DAY_MS => 0,
            Some(d) if *d <= 7 * DAY_MS => 1,
            Some(d) if *d <= 30 * DAY_MS => 2,
            Some(_) => 3,
            None => 4,
        };
        out[class] += 1;
    }
    out
}

/// The label a title with no content rating is counted under.
pub const NOT_RATED: &str = "Not rated";

/// The decade `year` falls in (1994 is 1990); `None` for an unknown year
/// (0 or less).
pub fn decade(year: i64) -> Option<i64> {
    (year > 0).then(|| year - year % 10)
}

/// Counts per decade of `years` (see [`decade`]), oldest first; a year with
/// no decade is left out.
///
/// Invariants: the counts sum to the number of years with a decade; decades
/// are strictly increasing and multiples of 10.
pub fn decades(years: impl IntoIterator<Item = i64>) -> Vec<(i64, i64)> {
    let mut out: BTreeMap<i64, i64> = BTreeMap::new();
    for year in years {
        if let Some(d) = decade(year) {
            *out.entry(d).or_default() += 1;
        }
    }
    out.into_iter().collect()
}

/// The median, the lower-middle mean for an even count; `None` when empty.
pub fn median(values: &mut [i64]) -> Option<i64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let n = values.len();
    Some(if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2
    })
}

/// Counts per label, most first, ties by label, at most `limit`.
pub fn counted(counts: HashMap<String, i64>, limit: usize) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = counts.into_iter().collect();
    out.sort_by(|(na, a), (nb, b)| b.cmp(a).then_with(|| na.cmp(nb)));
    out.truncate(limit);
    out
}

// --- devices -------------------------------------------------------------------

/// The label of a session with no client name.
pub const UNKNOWN_CLIENT: &str = "Unknown client";
/// The label of an unknown codec or transcode reason.
pub const UNKNOWN: &str = "Unknown";

/// The resolution labels, in the order the answer lists them.
pub const RESOLUTIONS: [&str; 5] = ["2160p", "1080p", "720p", "SD", "Unknown"];

/// The class of a source picture. A side about the class's own size counts
/// (a 3840×1600 scope picture is 2160p, a 1440×1080 one is 1080p); 0 on both
/// sides is `Unknown`.
pub fn resolution(width: i64, height: i64) -> &'static str {
    if width <= 0 && height <= 0 {
        "Unknown"
    } else if width >= 3200 || height >= 1800 {
        "2160p"
    } else if width >= 1600 || height >= 900 {
        "1080p"
    } else if width >= 1000 || height >= 600 {
        "720p"
    } else {
        "SD"
    }
}

/// Sessions, split by play method, per label.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Split {
    /// Sessions.
    pub sessions: i64,
    /// Of those, direct plays (see [`method`]).
    pub direct_play: i64,
    /// Of those, direct streams.
    pub direct_stream: i64,
    /// Of those, transcodes.
    pub transcode: i64,
    /// The latest last request.
    pub last_seen_at: Timestamp,
}

/// Sessions per label of `label`.
pub fn split<'a>(
    sessions: &[&'a Row],
    label: impl Fn(&'a Row) -> String,
) -> HashMap<String, Split> {
    let mut out: HashMap<String, Split> = HashMap::new();
    for row in sessions {
        let entry = out.entry(label(row)).or_default();
        entry.sessions += 1;
        match method(row) {
            METHOD_DIRECT_PLAY => entry.direct_play += 1,
            METHOD_DIRECT_STREAM => entry.direct_stream += 1,
            _ => entry.transcode += 1,
        }
        entry.last_seen_at = entry.last_seen_at.max(row.last_seen_at);
    }
    out
}

/// The entries of `split`, most sessions first, ties by label, at most
/// `limit`.
pub fn by_sessions(split: HashMap<String, Split>, limit: usize) -> Vec<(String, Split)> {
    let mut out: Vec<(String, Split)> = split.into_iter().collect();
    out.sort_by(|(na, a), (nb, b)| b.sessions.cmp(&a.sessions).then_with(|| na.cmp(nb)));
    out.truncate(limit);
    out
}

/// The label of a session with no value for a detail.
pub const NONE_RECORDED: &str = "Not recorded";

/// Sessions per method, in the order direct play, direct stream, transcode.
pub fn method_counts(sessions: &[&Row]) -> [i64; 3] {
    let mut out = [0; 3];
    for row in sessions {
        out[match method(row) {
            METHOD_DIRECT_PLAY => 0,
            METHOD_DIRECT_STREAM => 1,
            _ => 2,
        }] += 1;
    }
    out
}

/// Sessions of each label of `label` (a `None` label is left out), most first,
/// ties by label, of at least `min` sessions.
pub fn label_counts<'a>(
    sessions: &[&'a Row],
    label: impl Fn(&'a Row) -> Option<String>,
    min: i64,
) -> Vec<(String, i64)> {
    let mut counts: HashMap<String, i64> = HashMap::new();
    for row in sessions {
        if let Some(name) = label(row) {
            *counts.entry(name).or_default() += 1;
        }
    }
    counted(counts, usize::MAX)
        .into_iter()
        .filter(|(_, count)| *count >= min)
        .collect()
}

/// Whether a session ended without media bytes: closed, and no byte sent.
pub fn failed_start(row: &Row) -> bool {
    row.ended_at.is_some() && row.bytes == 0
}

// --- one title, one person, the people list, the history list --------------------

/// The movie or show a session is of; `None` for an episode whose series is
/// unknown. The same key [`Play::title`] gives for the play of the session.
pub fn row_title(row: &Row) -> Option<TitleKey> {
    if row.owner_kind == "movie" {
        return Some(TitleKey {
            kind: "movie",
            id: row.owner_id.clone(),
        });
    }
    (!row.series_id.is_empty()).then(|| TitleKey {
        kind: "series",
        id: row.series_id.clone(),
    })
}

/// The plays of `key`.
pub fn plays_of(plays: &[Play], key: &TitleKey) -> Vec<Play> {
    plays
        .iter()
        .filter(|play| play.title().as_ref() == Some(key))
        .cloned()
        .collect()
}

/// The sessions of `key`.
pub fn sessions_of<'a>(sessions: &[&'a Row], key: &TitleKey) -> Vec<&'a Row> {
    sessions
        .iter()
        .copied()
        .filter(|row| row_title(row).as_ref() == Some(key))
        .collect()
}

/// Plays and watch time per bucket of `starts`.
///
/// Invariants: one entry per start; the plays sum to the number of plays in
/// `[from, to)`.
pub fn plays_per_bucket(
    plays: &[Play],
    starts: &[Timestamp],
    from: Timestamp,
    to: Timestamp,
) -> Vec<(i64, i64)> {
    per_bucket(
        plays.iter().map(|play| (play.started_at, play.watch_ms)),
        starts,
        from,
        to,
    )
}

/// One user who watched a title, from the plays and sessions of that title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    /// The user.
    pub user_id: String,
    /// Plays of the title.
    pub plays: i64,
    /// Watch time of those plays.
    pub watch_ms: i64,
    /// The latest last request of the user's sessions.
    pub last_seen_at: Timestamp,
    /// The furthest end position among the sessions counted (see
    /// [`viewers`]).
    pub furthest_position_ms: i64,
    /// The duration the latest session saw.
    pub duration_ms: i64,
    /// The episode of the latest session, for a show.
    pub last_episode: Option<String>,
}

/// The users with a play in `plays`, most watch time first, then most plays,
/// then user id, at most `limit`. `sessions` are the sessions of the same
/// title (the same filter) and give the rest: the latest session (by start,
/// then session id) names the last episode of an episode session and the
/// duration; the furthest position is the largest end position among the
/// user's sessions of a movie, or of that last episode.
///
/// Invariants: users are distinct; `plays ≥ 1`; `last_seen_at` is the largest
/// `last_seen_at` of the user's sessions when there are any; the result is
/// ordered as said.
pub fn viewers(plays: &[Play], sessions: &[&Row], limit: usize) -> Vec<Viewer> {
    let per_user = stats(plays, |play| Some(play.user_id.clone()));
    let mut out: Vec<Viewer> = per_user
        .into_iter()
        .map(|(user_id, stat)| {
            let mine: Vec<&Row> = sessions
                .iter()
                .copied()
                .filter(|row| row.user_id == user_id)
                .collect();
            let latest = mine.iter().copied().max_by(|a, b| {
                (a.started_at, a.session_id.as_str()).cmp(&(b.started_at, b.session_id.as_str()))
            });
            let last_episode = latest
                .filter(|row| row.owner_kind != "movie")
                .map(|row| row.owner_id.clone());
            let furthest = mine
                .iter()
                .filter(|row| last_episode.as_ref().is_none_or(|id| *id == row.owner_id))
                .map(|row| row.end_position_ms)
                .max()
                .unwrap_or(0);
            Viewer {
                last_seen_at: mine
                    .iter()
                    .map(|row| row.last_seen_at)
                    .max()
                    .unwrap_or_default(),
                furthest_position_ms: furthest.max(0),
                duration_ms: latest.map_or(0, |row| row.duration_ms),
                last_episode,
                plays: stat.plays,
                watch_ms: stat.watch_ms,
                user_id,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.watch_ms
            .cmp(&a.watch_ms)
            .then_with(|| b.plays.cmp(&a.plays))
            .then_with(|| a.user_id.cmp(&b.user_id))
    });
    out.truncate(limit);
    out
}

/// How the people list is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeopleSort {
    /// Most watch time first.
    Watch,
    /// Most plays first.
    Plays,
    /// Latest session first.
    LastSeen,
    /// A to Z.
    Name,
}

impl PeopleSort {
    /// Reads the wire name.
    pub fn parse(text: &str) -> Option<PeopleSort> {
        match text {
            "watch" => Some(PeopleSort::Watch),
            "plays" => Some(PeopleSort::Plays),
            "last_seen" => Some(PeopleSort::LastSeen),
            "name" => Some(PeopleSort::Name),
            _ => None,
        }
    }

    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            PeopleSort::Watch => "watch",
            PeopleSort::Plays => "plays",
            PeopleSort::LastSeen => "last_seen",
            PeopleSort::Name => "name",
        }
    }
}

/// What the people list sorts and searches by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonKey {
    /// The user id.
    pub id: String,
    /// The display name.
    pub name: String,
    /// Plays.
    pub plays: i64,
    /// Watch time.
    pub watch_ms: i64,
    /// The latest session's last request.
    pub last_seen_at: Timestamp,
}

/// Whether `name` contains `q`, ignoring case; an empty `q` matches all.
pub fn name_matches(name: &str, q: &str) -> bool {
    q.is_empty() || name.to_lowercase().contains(&q.to_lowercase())
}

/// The people whose name matches `q`, in the order of `sort`: the chosen
/// key largest first (`Name`: A to Z, ignoring case), then the other keys,
/// then name, then id.
///
/// Invariants: the result is a permutation of the matching input; the order
/// is total and does not depend on the input order.
pub fn people_order(people: &[PersonKey], q: &str, sort: PeopleSort) -> Vec<PersonKey> {
    let mut out: Vec<PersonKey> = people
        .iter()
        .filter(|p| name_matches(&p.name, q))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let by_name = || {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        };
        let counts = |x: &PersonKey| (x.watch_ms, x.plays);
        match sort {
            PeopleSort::Watch => counts(b).cmp(&counts(a)).then_with(by_name),
            PeopleSort::Plays => (b.plays, b.watch_ms)
                .cmp(&(a.plays, a.watch_ms))
                .then_with(by_name),
            PeopleSort::LastSeen => b
                .last_seen_at
                .cmp(&a.last_seen_at)
                .then_with(|| counts(b).cmp(&counts(a)))
                .then_with(by_name),
            PeopleSort::Name => by_name(),
        }
    });
    out
}

/// The `limit` entries of `items` after the first `offset`.
///
/// Invariant: the result has at most `limit` entries and is a run of `items`.
pub fn page<T>(items: Vec<T>, offset: usize, limit: usize) -> Vec<T> {
    items.into_iter().skip(offset).take(limit).collect()
}

/// What the history list narrows the sessions to besides the range, the
/// library and the user.
#[derive(Debug, Clone, Default)]
pub struct HistoryFilter {
    /// Only sessions of this movie or show.
    pub title: Option<TitleKey>,
    /// Only sessions of the client with this label (see [`client_label`]).
    pub client: Option<String>,
    /// Only sessions with this mode.
    pub mode: Option<String>,
    /// Only sessions with this play method (see [`method`]).
    pub method: Option<String>,
    /// `Some(true)`: only failed starts; `Some(false)`: only the others.
    pub failed_start: Option<bool>,
}

/// The client a session is listed under: its name, or [`UNKNOWN_CLIENT`].
pub fn client_label(row: &Row) -> String {
    if row.client_name.is_empty() {
        UNKNOWN_CLIENT.to_string()
    } else {
        row.client_name.clone()
    }
}

impl HistoryFilter {
    /// Whether `row` passes.
    pub fn admits(&self, row: &Row) -> bool {
        self.title
            .as_ref()
            .is_none_or(|key| row_title(row).as_ref() == Some(key))
            && self
                .client
                .as_ref()
                .is_none_or(|client| *client == client_label(row))
            && self.mode.as_ref().is_none_or(|mode| *mode == row.mode)
            && self.method.as_ref().is_none_or(|m| m == method(row))
            && self
                .failed_start
                .is_none_or(|failed| failed == failed_start(row))
    }
}

/// Where a history page starts: after the session with this start and id.
pub type HistoryCursor = (Timestamp, String);

/// The key a session is ordered by in the history list.
pub fn history_key(row: &Row) -> HistoryCursor {
    (row.started_at, row.session_id.clone())
}

/// A page of the history list.
pub struct HistoryPage<'a> {
    /// The sessions of the page, newest first by `(started_at, session_id)`.
    pub rows: Vec<&'a Row>,
    /// Whether more follow.
    pub more: bool,
    /// Every session the filter admits, on any page.
    pub total: usize,
}

/// A page of the history list: of `sessions` those `filter` admits, newest
/// first by `(started_at, session_id)`, the `limit` after `after` and after
/// `skip` more.
///
/// Invariants: at most `limit` sessions; strictly descending by key, all
/// below `after`; following the cursor of each page's last session, or
/// skipping `limit` more for each page, visits every admitted session exactly
/// once; `total` is the same on every page.
pub fn history_page<'a>(
    sessions: &[&'a Row],
    filter: &HistoryFilter,
    after: Option<&HistoryCursor>,
    skip: usize,
    limit: usize,
) -> HistoryPage<'a> {
    let mut rows: Vec<&'a Row> = sessions
        .iter()
        .copied()
        .filter(|row| filter.admits(row))
        .collect();
    let total = rows.len();
    rows.retain(|row| after.is_none_or(|after| history_key(row) < *after));
    rows.sort_by_key(|row| std::cmp::Reverse(history_key(row)));
    rows.drain(..skip.min(rows.len()));
    let more = rows.len() > limit;
    rows.truncate(limit);
    HistoryPage { rows, more, total }
}

#[cfg(test)]
mod tests;
