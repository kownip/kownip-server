//! Makes a page: what the user watched, their tastes, the titles that could be
//! in each row, and which of them are.

use std::collections::{BTreeMap, HashMap, HashSet};

use moss_metadata::tmdb::{Filter, Listed};
use moss_metadata::Kind;
use moss_platform::timestamp::{Timestamp, DAY};

use super::lists::Ask;
use super::order::{mixed, woven, Dice, POOL};
use super::studio::{Ids, Studio};
use super::taste::{self, Profile, Taste, Traits, World, ANIMATION};
use super::topic::{Era, Topic, Type};
use super::{Discover, Match, Page, Reader, Reason, Row, RowKind};
use crate::online::store_results;
use crate::provider::online_result;
use crate::{Result, Scope, KIND_MOVIE, KIND_SERIES};

/// The most rows of tastes.
const TASTE_ROWS: usize = 10;
/// The most titles in a row.
const ROW_LENGTH: usize = 20;
/// A row with fewer titles is left out.
pub(super) const SHORTEST_ROW: usize = 4;
/// The most rows of studios on the page of a genre, and the fewest titles of a
/// studio that has one.
const STUDIO_ROWS: usize = 6;
const LEAST_OF_STUDIO: usize = 6;
/// A list of TMDB that is this long has another page.
const FULL_LIST: usize = 20;
/// The watched titles of a taste whose recommendations are asked for.
const LED_BY: usize = 6;
/// The watched titles a row names.
const BECAUSE: usize = 3;
/// Two titles are as good as named beside each other when their lists, of 20
/// titles each, share this many.
const SHARED: f64 = 8.0;
/// The watched titles a match names.
const MATCHED_BY: usize = 2;
/// Playing a title this long says something, finished or not.
const WATCHED_MS: i64 = 5 * 60 * 1000;
/// What a title counts that is marked watched and never played here. It was
/// seen, but the mark says nothing about when or how much of it.
const ONLY_MARKED: f64 = 0.3;
/// The fewest votes and the lowest quality of a title no library holds.
pub(super) const LEAST_VOTES: i64 = 50;
const LEAST_QUALITY: f64 = 6.3;
/// The fewest votes when someone looks at one language: fewer people voted on
/// what is good in it.
const LEAST_VOTES_IN_LANGUAGE: i64 = 3;
/// What the page of one genre asks TMDB for: this many pages of its most popular
/// titles and of its best rated, and one of the new and one of the old ones,
/// which are seldom among the others.
const POPULAR_PAGES: i64 = 3;
const RATED_PAGES: i64 = 2;
/// The best rated have this many times the votes another title needs: a few high
/// votes are easy to get.
const RATED_VOTES: i64 = 4;
/// A title is new this long after its first release.
const NEW_DAYS: i64 = 540;
/// The latest releases are of this month and of this many before it.
const LATEST_MONTHS: usize = 5;
/// A series that began earlier is among the latest this long after an episode.
const LATEST_EPISODE_DAYS: i64 = 30;
/// A title this many years old is a classic.
const CLASSIC_YEARS: i64 = 25;
/// The lowest quality in the row of the best rated.
const HIGH_QUALITY: f64 = 7.3;
/// The lowest quality of a hidden gem, and the most votes it has.
const GEM_QUALITY: f64 = 6.9;
const GEM_VOTES: i64 = 400;
/// A film is on a service's row this long after its release, and a series this
/// long after its last episode. Without it the rows fill with the same old
/// titles on every service.
const NEW_FILM_DAYS: i64 = 540;
const NEW_EPISODE_DAYS: i64 = 90;
/// News, reality, soap and talk shows: on every day, so always popular.
const DAILY_SHOWS: &[i64] = &[10763, 10764, 10766, 10767];

/// The streaming services with a row, by TMDB's ids of watch providers. A
/// service that is not in the server's region has no titles there, and no row.
/// Paramount+ has another id in some regions.
const SERVICES: &[(&str, &str, &[i64])] = &[
    ("netflix", "Netflix", &[8]),
    ("apple-tv", "Apple TV", &[350]),
    ("disney-plus", "Disney+", &[337]),
    ("prime-video", "Prime Video", &[9]),
    ("hbo-max", "HBO Max", &[1899]),
    ("hulu", "Hulu", &[15]),
    ("paramount-plus", "Paramount+", &[2303, 531]),
];

/// A title, the same one in every library and list: whether it is a series, and
/// its TMDB id, or its `titles_metadata` id when it has none.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    Tmdb(bool, i64),
    Stored(String),
}

/// A title some library holds.
struct Held {
    metadata_id: String,
    title: String,
    /// The libraries that have it.
    libraries: Vec<String>,
    traits: Traits,
    series: bool,
    /// Whether a library the user sees has a file of it.
    visible: bool,
    /// What the user played of it: how many episodes (1 for a film), and when
    /// last.
    played: Option<(i64, Timestamp)>,
    /// When the user last marked it, or a part of it, watched.
    marked: Option<Timestamp>,
    /// Whether the user knows it: they played or marked any of it.
    known: bool,
}

/// A title that can be in a row.
struct Candidate<'a> {
    traits: Traits,
    source: Source<'a>,
    /// What a list says of it, if one has it.
    listed: Option<&'a Listed>,
}

fn popularity(title: &Candidate<'_>) -> f64 {
    title.listed.map_or(0.0, |item| item.popularity)
}

fn quality(title: &Candidate<'_>) -> f64 {
    title.traits.quality
}

/// A row before its titles have ids.
struct Draft<'a> {
    id: String,
    kind: RowKind,
    title: String,
    topic: Option<Topic>,
    /// The places in the history of the watched titles behind it.
    members: &'a [usize],
    titles: Vec<(Key, Candidate<'a>)>,
}

#[derive(Clone, Copy)]
enum Source<'a> {
    /// The `titles_metadata` id of a title in a library.
    Held(&'a str),
    /// A title of a TMDB list.
    Listed(&'a Listed),
}

/// A watched title of a taste.
struct Watched<'a> {
    /// Its place in the history.
    place: usize,
    key: &'a Key,
    weight: f64,
    /// What TMDB recommends beside it, for those that were asked for.
    list: &'a [Listed],
}

/// What the watched titles of a taste lead to: TMDB's recommendations beside
/// each, which count by the title's weight and their place in its list.
struct Leads {
    /// By title, each watched title (its place in the history) and how strongly
    /// it leads there, strongest first.
    to: HashMap<Key, Vec<(usize, f64)>>,
    /// The strongest sum of one title.
    most: f64,
    /// The keys of the lists.
    lists: Vec<String>,
}

impl Leads {
    /// `from` are watched titles: their place in the history, and their weight.
    fn new(from: &[(usize, &Key, f64)], lists: &HashMap<String, Vec<Listed>>) -> Leads {
        let mut to: HashMap<Key, Vec<(usize, f64)>> = HashMap::new();
        for (i, key, weight) in from {
            let Some(ask) = like(key) else { continue };
            for (place, item) in lists.get(&ask.key()).into_iter().flatten().enumerate() {
                let strength = weight * (1.0 - place as f64 / 40.0);
                let key = Key::Tmdb(item.series, item.id);
                to.entry(key).or_default().push((*i, strength));
            }
        }
        for by in to.values_mut() {
            by.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        let sum = |by: &Vec<(usize, f64)>| by.iter().map(|(_, strength)| strength).sum();
        let most = to.values().map(sum).fold(0.0, f64::max);
        let asks = from.iter().filter_map(|(_, key, _)| like(key));
        Leads {
            to,
            most,
            lists: asks.map(|ask| ask.key()).collect(),
        }
    }

    /// Adds what the list beside `key` itself says. A watched title leads to
    /// `key` when it is in that list, as much as if `key` were in its own, and
    /// when the lists beside the two share titles. TMDB often names neither
    /// beside the other, although both are beside the same ones.
    fn join(&mut self, key: &Key, list: &[Listed], watched: &[Watched<'_>]) {
        let beside: HashMap<Key, usize> = list
            .iter()
            .enumerate()
            .map(|(place, item)| (Key::Tmdb(item.series, item.id), place))
            .collect();
        let mut by = self.to.remove(key).unwrap_or_default();
        for title in watched {
            let named = beside
                .get(title.key)
                .map_or(0.0, |&place| 1.0 - place as f64 / 40.0);
            let shared = title
                .list
                .iter()
                .filter(|item| beside.contains_key(&Key::Tmdb(item.series, item.id)))
                .count();
            let strength = title.weight * named.max((shared as f64 / SHARED).min(1.0));
            match by.iter_mut().find(|(other, _)| *other == title.place) {
                Some((_, known)) => *known = known.max(strength),
                None if strength > 0.0 => by.push((title.place, strength)),
                None => {}
            }
        }
        if by.is_empty() {
            return;
        }
        by.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        self.most = self.most.max(by.iter().map(|(_, strength)| strength).sum());
        self.to.insert(key.clone(), by);
    }

    /// How strongly they lead to `key`, 0 to 1.
    fn share(&self, key: &Key) -> f64 {
        let Some(by) = self.to.get(key).filter(|_| self.most > 0.0) else {
            return 0.0;
        };
        by.iter().map(|(_, strength)| strength).sum::<f64>() / self.most
    }
}

/// A taste with what its row and its matches are scored by.
struct Scorer {
    taste: Taste,
    /// The places in the history of its titles, heaviest first.
    members: Vec<usize>,
    profile: Profile,
    /// The keys of its lists of popular titles.
    popular: Vec<String>,
    /// It is of one studio, or of some days. Only `popular` says which titles
    /// those are: what is known of a title does not say it.
    only_listed: bool,
    /// The rows that it has instead of its own.
    rows: Vec<(String, String)>,
    /// The keys of the lists whose titles are behind the others.
    behind: Vec<String>,
}

/// What came out in some days, and the rows it has on the page of a genre.
#[derive(Default)]
struct Release {
    /// The id and the title of each row; the most popular are in the first.
    rows: Vec<(String, String)>,
    /// The days, as a filter.
    days: Filter,
    /// The days before, for what goes on since then. Such a title is behind the
    /// others: a series that never stops would lead every season.
    before: Option<Filter>,
}

impl Release {
    fn new(rows: &[(&str, &str)], (from, until): (String, String)) -> Release {
        let row = |(id, title): &(&str, &str)| (id.to_string(), title.to_string());
        Release {
            rows: rows.iter().map(row).collect(),
            days: Filter {
                from,
                until,
                ..Filter::default()
            },
            before: None,
        }
    }

    /// The series that began before the day `from` and have an episode between
    /// the days `aired`. An anime goes on as a new season of the old series.
    fn returning(from: &str, aired: (String, String)) -> Release {
        let mut release = Release::new(
            &[("returning", "Returning Shows")],
            (String::new(), day_before(from)),
        );
        (release.days.since, release.days.aired_until) = aired;
        release
    }

    /// Those of a page. On one without a genre each genre has a row, of what is
    /// new. None when its topic is not of some days.
    fn all(topic: &Topic, now: Timestamp) -> Option<Vec<Release>> {
        let series = topic.of.is_series();
        let today = days_before(now, 0);
        match topic.era()? {
            Era::Years(..) => None,
            Era::Days(first, last) => {
                let rows = [("popular", "Most Popular"), ("more", "More to Explore")];
                let days = (first.to_string(), last.to_string());
                let mut release = Release::new(&rows, days);
                if release.days.until < new_since(now) {
                    // Who liked it has voted by now.
                    release.days.min_votes = least_votes(Some(topic));
                }
                Some(vec![release])
            }
            Era::Season(season, year) => {
                let days = season.days(year);
                let rows: &[_] = if series {
                    &[("new", "New Shows"), ("more", "More New Shows")]
                } else {
                    &[("popular", "Most Popular"), ("more", "More to Explore")]
                };
                let mut all = vec![Release::new(rows, days.clone())];
                if series && topic.genre().is_some() {
                    let (season, year) = season.after(year, -1);
                    let before = Release::returning(&days.0, season.days(year)).days;
                    let first = days.0.clone();
                    all.push(Release {
                        before: Some(before),
                        ..Release::returning(&first, days)
                    });
                }
                Some(all)
            }
            Era::Latest => {
                let months = last_months(&today);
                let first = months.last()?.1.clone();
                if topic.genre().is_none() {
                    return Some(vec![Release::new(&[], (first, today))]);
                }
                let month = |(title, from, until): &(String, String, String)| {
                    let until = until.min(&today).clone();
                    Release::new(&[(&from[..7], title)], (from.clone(), until))
                };
                let mut all: Vec<Release> = months.iter().map(month).collect();
                if series {
                    let since = days_before(now, LATEST_EPISODE_DAYS);
                    all.push(Release::returning(&first, (since, today)));
                }
                Some(all)
            }
        }
    }

    /// Its lists for a taste.
    fn asks(&self, taste: Taste, topic: &Topic) -> Vec<Ask> {
        let pages = self.rows.len().max(1) as i64 + 1;
        Release::lists(&self.days, pages, taste, topic)
    }

    /// The lists of what goes on since before.
    fn asks_before(&self, taste: Taste, topic: &Topic) -> Vec<Ask> {
        let days = self.before.iter();
        days.flat_map(|days| Release::lists(days, 3, taste, topic))
            .collect()
    }

    /// Nobody has voted on most of what is new, so that is no matter unless the
    /// days are long ago or a rating is asked for.
    fn lists(days: &Filter, pages: i64, taste: Taste, topic: &Topic) -> Vec<Ask> {
        let series = topic.of.is_series();
        let filters = filters(taste, Some(topic), series).into_iter();
        filters
            .flat_map(|filter| {
                (1..=pages).map(move |page| Filter {
                    page,
                    min_votes: topic.rating().map_or(days.min_votes, |_| LEAST_VOTES),
                    since: days.since.clone(),
                    aired_until: days.aired_until.clone(),
                    from: days.from.clone(),
                    until: days.until.clone(),
                    ..filter.clone()
                })
            })
            .map(|filter| Ask::Popular(kind_of(series), filter))
            .collect()
    }
}

/// The day before `day`, ISO.
fn day_before(day: &str) -> String {
    Timestamp::parse_rfc3339(&format!("{day}T00:00:00Z"))
        .map_or_else(|| day.to_string(), |day| days_before(day, 1))
}

/// The month of `today` and the [`LATEST_MONTHS`] before it, the newest first:
/// the name ("December 2026"), the first and the last day.
fn last_months(today: &str) -> Vec<(String, String, String)> {
    const NAMES: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut first = format!("{}-01", &today[..7]);
    let mut last = today.to_string();
    let mut months = Vec::with_capacity(LATEST_MONTHS + 1);
    for _ in 0..=LATEST_MONTHS {
        let month: usize = first[5..7].parse().unwrap_or(1);
        let name = format!("{} {}", NAMES[month - 1], &first[..4]);
        let before = day_before(&first);
        months.push((name, first, last));
        first = format!("{}-01", &before[..7]);
        last = before;
    }
    months
}

/// The `places` most popular of `titles`, those in `behind` after the others; of
/// the latest, the newest of these first. Also those that have no place.
fn released<'a>(
    mut titles: Vec<(Key, Candidate<'a>)>,
    places: usize,
    latest: bool,
    behind: &HashSet<Key>,
) -> (Vec<(Key, Candidate<'a>)>, Vec<(Key, Candidate<'a>)>) {
    titles.sort_by(|a, b| {
        let order = behind.contains(&a.0).cmp(&behind.contains(&b.0));
        order.then_with(|| popularity(&b.1).total_cmp(&popularity(&a.1)))
    });
    let rest = titles.split_off(places.min(titles.len()));
    if latest {
        let date = |title: &Candidate<'a>| title.listed.map_or("", |item| item.date.as_str());
        titles.sort_by(|a, b| date(&b.1).cmp(date(&a.1)));
    }
    (titles, rest)
}

/// A studio that can have a row on the page of a genre.
struct Maker {
    studio: &'static Studio,
    /// The page that has all of it.
    topic: Topic,
    /// The lists of its titles.
    asks: Vec<Ask>,
    scorer: Scorer,
}

impl Maker {
    /// The studios of the page's genre. `watched` is what the user watched of
    /// that, and `members` the places in it, heaviest first.
    fn all(topic: &Topic, watched: &[(Traits, f64)], members: &[usize]) -> Vec<Maker> {
        // A studio makes too little in a season for a row.
        let whole = topic.studio().is_none() && !topic.is_dated();
        let Some(taste) = topic.genre().filter(|_| whole) else {
            return Vec::new();
        };
        let series = topic.of.is_series();
        let maker = |studio: &'static Studio| {
            let of_studio = topic.clone().in_studio(studio.id)?;
            let filters = filters(taste, Some(&of_studio), series).into_iter();
            let asks: Vec<Ask> = filters
                .map(|filter| Ask::Popular(kind_of(series), filter))
                .collect();
            let scorer = Scorer {
                taste,
                members: Vec::new(),
                profile: Profile::new(watched, members),
                popular: asks.iter().map(Ask::key).collect(),
                only_listed: true,
                rows: Vec::new(),
                behind: Vec::new(),
            };
            let genre = Topic::of(topic.of).in_genre(&taste.genre_id())?;
            Some(Maker {
                studio,
                topic: genre.in_studio(studio.id)?,
                asks,
                scorer,
            })
        };
        topic.studios().into_iter().filter_map(maker).collect()
    }

    /// Adds the second page of each of its lists that has one, and answers them.
    fn ask_more(&mut self, lists: &HashMap<String, Vec<Listed>>) -> Vec<Ask> {
        let full = |ask: &&Ask| {
            let list = lists.get(&ask.key());
            list.is_some_and(|list| list.len() >= FULL_LIST)
        };
        let more: Vec<Ask> = self.asks.iter().filter(full).map(second_page).collect();
        self.scorer.popular.extend(more.iter().map(Ask::key));
        more
    }
}

fn names(list: Option<String>) -> Vec<String> {
    list.and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn kind_of(series: bool) -> Kind {
    if series {
        Kind::Series
    } else {
        Kind::Movie
    }
}

/// The ISO date `days` before `now`.
pub(super) fn days_before(now: Timestamp, days: i64) -> String {
    now.sub(days * DAY).rfc3339().chars().take(10).collect()
}

/// What a list of TMDB says of a title.
fn of_listed(item: &Listed, quality: f64) -> Traits {
    Traits {
        year: item.date.get(..4).and_then(|year| year.parse().ok()),
        ..Traits::of_ids(item.series, &item.genres, &item.language, quality)
    }
}

/// The lists of popular titles that fit a taste, of series and of films,
/// whichever its watched titles are. Without a topic that has a language, those
/// of `language` besides all languages.
fn popular(
    taste: Taste,
    topic: Option<&Topic>,
    language: Option<&str>,
    series: bool,
    films: bool,
) -> Vec<Ask> {
    let mut asks = Vec::new();
    for is_series in [(series, true), (films, false)]
        .into_iter()
        .filter_map(|(wanted, is_series)| wanted.then_some(is_series))
    {
        for filter in filters(taste, topic, is_series) {
            if let (Some(language), true) = (language, filter.language.is_empty()) {
                let language = language.to_string();
                asks.push((
                    is_series,
                    Filter {
                        language,
                        ..filter.clone()
                    },
                ));
            }
            asks.push((
                is_series,
                Filter {
                    page: 2,
                    ..filter.clone()
                },
            ));
            asks.push((is_series, filter));
        }
    }
    asks.into_iter()
        .map(|(series, filter)| Ask::Popular(kind_of(series), filter))
        .collect()
}

/// The lists for the page of the one genre `taste`. An era says itself what is
/// old and what is new.
fn all_of(taste: Taste, topic: &Topic, now: Timestamp) -> Vec<Ask> {
    let series = topic.of.is_series();
    let mut asks = Vec::new();
    for filter in filters(taste, Some(topic), series) {
        asks.extend((1..=POPULAR_PAGES).map(|page| Filter {
            page,
            ..filter.clone()
        }));
        asks.extend((1..=RATED_PAGES).map(|page| Filter {
            page,
            best_rated: true,
            min_votes: filter.min_votes * RATED_VOTES,
            ..filter.clone()
        }));
        if topic.era().is_none() {
            // The first of a month, so that the list is asked for once a month.
            let from = format!("{}-01", &new_since(now)[..7]);
            let until = format!("{}-12-31", last_classic_year(now));
            asks.push(Filter {
                from,
                ..filter.clone()
            });
            asks.push(Filter { until, ..filter });
        }
    }
    asks.into_iter()
        .map(|filter| Ask::Popular(kind_of(series), filter))
        .collect()
}

/// The page after the first one of a list.
fn second_page(ask: &Ask) -> Ask {
    match ask.clone() {
        Ask::Popular(kind, filter) => Ask::Popular(kind, Filter { page: 2, ..filter }),
        like => like,
    }
}

/// The first day of what is new, ISO.
fn new_since(now: Timestamp) -> String {
    days_before(now, NEW_DAYS)
}

/// The last year of the classics.
fn last_classic_year(now: Timestamp) -> i64 {
    let year: i64 = days_before(now, 0)[..4].parse().unwrap_or_default();
    year - CLASSIC_YEARS
}

/// The fewest votes of a title on a page of `topic` that no library holds.
fn least_votes(topic: Option<&Topic>) -> i64 {
    // The page shows no rating of fewer votes.
    if topic.and_then(Topic::rating).is_some() {
        return LEAST_VOTES;
    }
    match topic.and_then(Topic::language) {
        Some(_) => LEAST_VOTES_IN_LANGUAGE,
        None => LEAST_VOTES,
    }
}

/// What to ask TMDB for a taste: one filter for each of its genre ids, or its
/// keywords where TMDB has no such genre. Keywords are less exact.
fn filters(taste: Taste, topic: Option<&Topic>, series: bool) -> Vec<Filter> {
    let mut base = Filter {
        min_votes: least_votes(topic),
        min_rating: topic.and_then(Topic::rating),
        page: 1,
        ..Filter::default()
    };
    if let Some(language) = topic.and_then(Topic::language) {
        base.language = language.tmdb();
    }
    if let Some((first, last)) = topic.and_then(Topic::era).and_then(Era::years) {
        (base.from, base.until) = (format!("{first}-01-01"), format!("{last}-12-31"));
    }
    match topic.and_then(Topic::studio).map(|studio| &studio.ids) {
        Some(Ids::Companies(ids)) => base.companies = ids.to_vec(),
        Some(Ids::Networks(ids)) => base.networks = ids.to_vec(),
        None => {}
    }
    match taste.world {
        World::Anime => {
            base.genres.push(ANIMATION);
            base.language = "ja".to_string();
        }
        World::Cartoons => base.genres.push(ANIMATION),
        World::Series | World::Films => base.without_genres.push(ANIMATION),
    }
    let Some(genre) = taste.of() else {
        return vec![base];
    };
    let ids = genre.native_ids(series);
    if ids.is_empty() && !genre.keyword_ids.is_empty() {
        base.keywords = genre.keyword_ids.to_vec();
        return vec![base];
    }
    ids.iter()
        .map(|&id| {
            let mut filter = base.clone();
            filter.genres.push(id);
            filter
        })
        .collect()
}

/// The lists of one service: series, then films.
fn on_service(id: i64, now: Timestamp) -> [Ask; 2] {
    let filter = |days, without: &[i64]| Filter {
        service: Some(id),
        since: days_before(now, days),
        without_genres: without.to_vec(),
        min_votes: LEAST_VOTES,
        page: 1,
        ..Filter::default()
    };
    [
        Ask::Popular(Kind::Series, filter(NEW_EPISODE_DAYS, DAILY_SHOWS)),
        Ask::Popular(Kind::Movie, filter(NEW_FILM_DAYS, &[])),
    ]
}

/// One of `a`, one of `b`, and so on; the rest of the longer one at the end.
fn by_turns<T>(a: Vec<T>, b: Vec<T>) -> Vec<T> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    let (mut a, mut b) = (a.into_iter(), b.into_iter());
    loop {
        let (x, y) = (a.next(), b.next());
        if x.is_none() && y.is_none() {
            return out;
        }
        out.extend(x);
        out.extend(y);
    }
}

impl Discover {
    /// Makes the page of `reader`: of everything, rows of their tastes and then
    /// of the services; of a topic, a row for each of its genres, and those the
    /// user watches come first; of one genre, its titles in a few groups. Between
    /// the rows of a page with a genre are some of studios that made it. Of a
    /// season or the latest, the rows are [`Release`]s, the titles that the user
    /// knows too: what came out is the same for everyone.
    pub(super) async fn build(&self, reader: &Reader, now: Timestamp) -> Result<Page> {
        let held = self.held(reader).await?;
        let topic = reader.topic.as_ref();

        let mut keys: Vec<&Key> = held
            .iter()
            .filter(|(_, title)| title.played.is_some() || title.marked.is_some())
            .filter(|(_, title)| title.traits.is_of(topic))
            .map(|(key, _)| key)
            .collect();
        keys.sort();
        let watched: Vec<(Traits, f64)> = keys
            .iter()
            .map(|key| {
                let title = &held[*key];
                let age = |at: Timestamp| now.since_ms(at) as f64 / 86_400_000.0;
                let weight = match (title.played, title.marked) {
                    (Some((plays, at)), _) => taste::weight(plays, age(at)),
                    (None, Some(at)) => ONLY_MARKED * taste::weight(1, age(at)),
                    (None, None) => 0.0,
                };
                (title.traits.clone(), weight)
            })
            .collect();
        // The one genre of the page.
        let only = topic.filter(|topic| topic.parts().is_none());
        let only = only.and_then(Topic::genre);
        // All that the user watched of the topic, heaviest first.
        let mut all: Vec<usize> = (0..watched.len()).collect();
        all.sort_by(|&a, &b| watched[b].1.total_cmp(&watched[a].1).then(a.cmp(&b)));
        let tastes = match (only, topic.and_then(Topic::parts)) {
            (Some(taste), _) => vec![(taste, all.clone())],
            (None, None) => taste::tastes(&watched, TASTE_ROWS, Traits::tastes),
            (None, Some(parts)) => {
                // Anime is one genre of shows, and has its own on its own page.
                let said = |traits: &Traits| {
                    let mut said = traits.tastes();
                    said.push(Taste::whole(traits.world));
                    said.retain(|taste| parts.contains(taste));
                    said
                };
                let mut tastes = taste::tastes(&watched, parts.len(), said);
                let others = taste::others(parts.clone(), &tastes);
                tastes.extend(others.into_iter().map(|taste| (taste, Vec::new())));
                tastes
            }
        };

        let releases = topic.and_then(|topic| Some((topic, Release::all(topic, now)?)));
        let latest = topic.and_then(Topic::era) == Some(Era::Latest);

        // Every list of the page, asked for together.
        let mut asks: Vec<Ask> = Vec::new();
        let mut scorers: Vec<Scorer> = Vec::new();
        for (taste, members) in tastes {
            asks.extend(members.iter().take(LED_BY).filter_map(|&i| like(keys[i])));
            if let Some((topic, releases)) = &releases {
                for release in releases {
                    let lists = release.asks(taste, topic);
                    let before = release.asks_before(taste, topic);
                    scorers.push(Scorer {
                        taste,
                        members: members.clone(),
                        profile: Profile::new(&watched, &members),
                        popular: lists.iter().map(Ask::key).collect(),
                        only_listed: true,
                        rows: release.rows.clone(),
                        behind: before.iter().map(Ask::key).collect(),
                    });
                    asks.extend(lists);
                    asks.extend(before);
                }
                continue;
            }
            let profile = Profile::new(&watched, &members);
            let is_series = |i: &usize| held[keys[*i]].series;
            let (series, films) = match topic {
                None => (
                    members.iter().any(is_series),
                    members.iter().any(|i| !is_series(i)),
                ),
                Some(topic) => (topic.of.is_series(), !topic.of.is_series()),
            };
            let more_of = profile.foreign_language();
            let lists = match topic.filter(|_| only.is_some()) {
                Some(topic) => all_of(taste, topic, now),
                None => popular(taste, topic, more_of, series, films),
            };
            let popular = lists.iter().map(Ask::key).collect();
            asks.extend(lists);
            scorers.push(Scorer {
                taste,
                members,
                profile,
                popular,
                only_listed: topic.is_some_and(|topic| topic.studio().is_some()),
                rows: Vec::new(),
                behind: Vec::new(),
            });
        }
        let mut makers = topic.map_or_else(Vec::new, |topic| Maker::all(topic, &watched, &all));
        if !makers.is_empty() {
            asks.extend(makers.iter().flat_map(|maker| maker.asks.clone()));
            asks.extend(all.iter().take(LED_BY).filter_map(|&i| like(keys[i])));
        }
        // What the services have is of every topic.
        let services = if topic.is_none() { SERVICES } else { &[] };
        for (_, _, ids) in services {
            asks.extend(ids.iter().flat_map(|&id| on_service(id, now)));
        }
        let (mut lists, mut complete) = self.lists(asks, now).await?;

        // Another order, and other studios, each day.
        let dice = Dice::new((reader.key(), days_before(now, 0)));
        let leads_of = |members: &[usize], lists: &HashMap<String, Vec<Listed>>| {
            let from = members.iter().take(LED_BY);
            let from: Vec<_> = from.map(|&i| (i, keys[i], watched[i].1)).collect();
            Leads::new(&from, lists)
        };
        let to_all = leads_of(&all, &lists);
        let none = HashSet::new();
        makers.retain(|maker| {
            let found = candidates(reader, &held, &lists, &maker.scorer, &to_all, &none);
            found.len() >= LEAST_OF_STUDIO
        });
        dice.of("studios")
            .shuffle(&mut makers, |maker| maker.studio.id);
        makers.truncate(STUDIO_ROWS);
        let more = makers.iter_mut().flat_map(|maker| maker.ask_more(&lists));
        let (more, all_there) = self.lists(more.collect(), now).await?;
        lists.extend(more);
        complete &= all_there;

        let mut ids: HashMap<Key, String> = HashMap::new();
        let mut rows = Vec::new();
        let mut used: HashSet<Key> = HashSet::new();
        // What is known of each title on the page, for its match.
        let mut shown: HashMap<Key, Traits> = HashMap::new();
        let mut leads: Vec<Leads> = scorers
            .iter()
            .map(|scorer| leads_of(&scorer.members, &lists))
            .collect();
        let mut drafts: Vec<Draft<'_>> = Vec::new();
        for (scorer, leads) in scorers.iter().zip(&leads) {
            let Scorer { taste, members, .. } = scorer;
            let mut found = candidates(reader, &held, &lists, scorer, leads, &used);
            let behind = scorer.behind.iter().filter_map(|key| lists.get(key));
            let behind: HashSet<Key> = behind
                .flatten()
                .map(|item| Key::Tmdb(item.series, item.id))
                .collect();
            if only.is_some() && releases.is_some() {
                for (id, title) in &scorer.rows {
                    let (titles, rest) = released(found, ROW_LENGTH, latest, &behind);
                    found = rest;
                    if !titles.is_empty() {
                        drafts.push(Draft {
                            id: id.clone(),
                            kind: RowKind::Group,
                            title: title.clone(),
                            topic: None,
                            members: &[],
                            titles,
                        });
                    }
                }
                continue;
            }
            if only.is_some() {
                drafts.extend(grouped(found, members, now, &dice));
                continue;
            }
            let (found, _) = if releases.is_some() {
                released(found, ROW_LENGTH, latest, &behind)
            } else {
                found.truncate(POOL);
                mixed(found, ROW_LENGTH, quality, &dice.of(&taste.id()))
            };
            if found.len() < SHORTEST_ROW {
                continue;
            }
            used.extend(found.iter().map(|(key, _)| key.clone()));
            let series = found.iter().any(|(_, title)| title.traits.series);
            let of = topic.map_or(if series { Type::Shows } else { Type::Movies }, |t| t.of);
            drafts.push(Draft {
                id: taste.id(),
                kind: match topic {
                    None => RowKind::Taste,
                    Some(_) => RowKind::Genre,
                },
                title: match topic {
                    None => taste.title(),
                    Some(_) => taste.heading().to_string(),
                },
                topic: Topic::of(of).in_genre(&taste.genre_id()),
                members,
                titles: found,
            });
        }
        // A studio takes no title from the other rows: its row without what it is
        // known for, or that genre without it, would look wrong.
        makers.truncate(drafts.len());
        let of_studios = makers.iter().map(|maker| {
            let mut found = candidates(reader, &held, &lists, &maker.scorer, &to_all, &none);
            found.truncate(POOL);
            let Studio { id, name, .. } = maker.studio;
            Draft {
                id: id.to_string(),
                kind: RowKind::Studio,
                title: name.to_string(),
                topic: Some(maker.topic.clone()),
                members: &[],
                titles: mixed(found, ROW_LENGTH, quality, &dice.of(id)).0,
            }
        });
        for draft in woven(drafts, of_studios.collect()) {
            let mut titles = Vec::with_capacity(draft.titles.len());
            for (key, candidate) in draft.titles {
                used.insert(key.clone());
                titles.push((key.clone(), candidate.source));
                shown.insert(key, candidate.traits);
            }
            rows.push(Row {
                id: draft.id,
                kind: draft.kind,
                title: draft.title,
                topic: draft.topic,
                because: draft
                    .members
                    .iter()
                    .map(|&i| &held[keys[i]])
                    .filter(|title| title.in_scope(&reader.scope))
                    .take(BECAUSE)
                    .map(Held::reason)
                    .collect(),
                titles: self.ids_of(titles, &mut ids, now).await?,
            });
        }
        for (id, name, providers) in services {
            let list = |kind: usize| -> Vec<&Listed> {
                providers
                    .iter()
                    .filter_map(|&id| lists.get(&on_service(id, now)[kind].key()))
                    .flatten()
                    .filter(|item| !item.poster_path.is_empty())
                    .collect()
            };
            let mut seen = HashSet::new();
            let titles: Vec<(Key, Source<'_>)> = by_turns(list(0), list(1))
                .into_iter()
                .map(|item| (Key::Tmdb(item.series, item.id), item))
                .filter(|(key, _)| seen.insert(key.clone()))
                .filter_map(|(key, item)| {
                    let title = held.get(&key).filter(|title| title.visible);
                    let source = match title {
                        Some(title) => Source::Held(&title.metadata_id),
                        None if reader.beyond_libraries => Source::Listed(item),
                        None => return None,
                    };
                    shown.entry(key.clone()).or_insert_with(|| {
                        let quality = taste::quality(item.vote_average, item.votes);
                        match title {
                            Some(title) => Traits {
                                quality,
                                ..title.traits.clone()
                            },
                            None => of_listed(item, quality),
                        }
                    });
                    Some((key, source))
                })
                .take(ROW_LENGTH)
                .collect();
            if titles.len() < SHORTEST_ROW {
                continue;
            }
            rows.push(Row {
                id: (*id).to_string(),
                kind: RowKind::Service,
                title: format!("Popular on {name}"),
                topic: None,
                because: Vec::new(),
                titles: self.ids_of(titles, &mut ids, now).await?,
            });
        }
        // The titles of the services are the same for every user, and so are the
        // lists beside them.
        let popular: Vec<&Key> = if scorers.is_empty() {
            Vec::new()
        } else {
            shown.keys().filter(|key| !used.contains(*key)).collect()
        };
        let asks = popular.iter().filter_map(|key| like(key)).collect();
        let (beside, all_there) = self.lists(asks, now).await?;
        complete &= all_there;
        for (scorer, leads) in scorers.iter().zip(&mut leads) {
            let of_taste: Vec<Watched<'_>> = scorer
                .members
                .iter()
                .map(|&place| Watched {
                    place,
                    key: keys[place],
                    weight: watched[place].1,
                    list: like(keys[place])
                        .and_then(|ask| lists.get(&ask.key()))
                        .map_or(&[], Vec::as_slice),
                })
                .collect();
            for key in &popular {
                if let Some(list) = like(key).and_then(|ask| beside.get(&ask.key())) {
                    leads.join(key, list, &of_taste);
                }
            }
        }

        let mut matches = BTreeMap::new();
        for (key, id) in &ids {
            // What the user has seen needs no match.
            if held.get(key).is_some_and(|title| title.known) {
                continue;
            }
            let Some(traits) = shown.get(key) else {
                continue;
            };
            if let Some((percent, by)) = best_match(key, traits, &scorers, &leads) {
                let because = by.iter().map(|&i| held[keys[i]].reason()).collect();
                matches.insert(id.clone(), Match { percent, because });
            }
        }
        let on_tmdb = ids.keys().filter_map(|key| match key {
            Key::Tmdb(series, id) => Some((*series, *id)),
            Key::Stored(_) => None,
        });
        let (mut found, all_there) = self.showcases(on_tmdb.collect(), now).await?;
        complete &= all_there;
        let mut showcases = BTreeMap::new();
        for (key, id) in ids {
            if let Key::Tmdb(series, tmdb_id) = key {
                if let Some(showcase) = found.remove(&(series, tmdb_id)) {
                    showcases.insert(id, showcase);
                }
            }
        }
        Ok(Page {
            version: super::PAGE_VERSION,
            rows,
            matches,
            showcases,
            beyond_libraries: reader.beyond_libraries,
            complete,
        })
    }

    /// Every film and series of the libraries that has metadata, with what the
    /// user did with it. Also what the user played and no library has any more:
    /// such a title is only known, and in no row.
    async fn held(&self, reader: &Reader) -> Result<HashMap<Key, Held>> {
        let genre_ids = self.genre_ids().await;
        let (played, marked) = self.watched(&reader.user_id).await?;
        let mut held: HashMap<Key, Held> = HashMap::new();
        for (kind, table) in [(KIND_MOVIE, "movies"), (KIND_SERIES, "series")] {
            let series = kind == KIND_SERIES;
            let rows = self
                .db
                .query(&format!(
                    "SELECT o.id, o.library_id, t.id, t.title, t.genres, t.keywords, \
                     t.original_language, t.year, \
                     COALESCE(x.external_id, CASE WHEN t.provider = 'tmdb' THEN t.provider_id END), \
                     COALESCE(d.searchable, 0) \
                     FROM {table} o \
                     JOIN titles_metadata t ON t.id = o.metadata_id \
                     LEFT JOIN external_ids x ON x.owner_kind = '{kind}' \
                     AND x.owner_id = o.id AND x.provider = 'tmdb' \
                     LEFT JOIN search_docs d ON d.kind = '{kind}' AND d.ref_id = o.id \
                     ORDER BY o.id"
                ))
                .fetch_all(&self.db)
                .await?;
            for row in rows {
                let owner: String = row.get_index(0)?;
                let library: String = row.get_index(1)?;
                let metadata_id: String = row.get_index(2)?;
                let language: Option<String> = row.get_index(6)?;
                let tmdb: Option<String> = row.get_index(8)?;
                let key = match tmdb.and_then(|id| id.parse().ok()) {
                    Some(id) => Key::Tmdb(series, id),
                    None => Key::Stored(metadata_id.clone()),
                };
                let owned = (series, owner);
                let played = played.get(&owned).copied();
                let marked = marked.get(&owned).copied();
                let visible = row.get_index::<i64>(9)? == 1
                    && (reader.scope.all || reader.scope.libraries.contains(&library));
                let title = Held {
                    metadata_id,
                    title: row.get_index(3)?,
                    libraries: vec![library],
                    traits: Traits {
                        year: row.get_index(7)?,
                        ..Traits::of_names(
                            series,
                            &names(row.get_index(4)?),
                            &names(row.get_index(5)?),
                            &language.unwrap_or_default(),
                            genre_ids,
                        )
                    },
                    visible,
                    series,
                    played: played.filter(|p| p.enough).map(|p| (p.parts, p.last)),
                    marked: marked.filter(|m| m.watched).map(|m| m.last),
                    known: played.is_some() || marked.is_some(),
                };
                match held.get_mut(&key) {
                    None => {
                        held.insert(key, title);
                    }
                    Some(same) => same.join(title),
                }
            }
        }
        let seen = self
            .db
            .query(
                "SELECT DISTINCT owner_kind, tmdb_id FROM playback_history \
                 WHERE user_id = ? AND tmdb_id IS NOT NULL",
            )
            .bind(reader.user_id.as_str())
            .fetch_all(&self.db)
            .await?;
        for row in seen {
            let series = row.get_index::<String>(0)? != KIND_MOVIE;
            if let Ok(id) = row.get_index::<String>(1)?.parse() {
                let title = held.entry(Key::Tmdb(series, id)).or_insert_with(|| Held {
                    metadata_id: String::new(),
                    title: String::new(),
                    libraries: Vec::new(),
                    traits: Traits::of_names(series, &[], &[], "", genre_ids),
                    series,
                    visible: false,
                    played: None,
                    marked: None,
                    known: true,
                });
                title.known = true;
            }
        }
        Ok(held)
    }

    /// What the user played, and what they have progress in, by film or series.
    #[allow(clippy::type_complexity)]
    async fn watched(
        &self,
        user_id: &str,
    ) -> Result<(
        HashMap<(bool, String), Played>,
        HashMap<(bool, String), Marked>,
    )> {
        let rows = self
            .db
            .query(
                "SELECT owner_kind, COALESCE(series_id, owner_id), \
                 COUNT(DISTINCT CASE WHEN completed OR watch_ms >= ? THEN owner_id END), \
                 MAX(started_at) \
                 FROM playback_history WHERE user_id = ? \
                 GROUP BY owner_kind, COALESCE(series_id, owner_id)",
            )
            .bind(WATCHED_MS)
            .bind(user_id)
            .fetch_all(&self.db)
            .await?;
        let mut played = HashMap::new();
        for row in rows {
            let kind: String = row.get_index(0)?;
            let parts: i64 = row.get_index(2)?;
            played.insert(
                (kind != KIND_MOVIE, row.get_index(1)?),
                Played {
                    parts,
                    enough: parts > 0,
                    last: Timestamp(row.get_index(3)?),
                },
            );
        }
        let rows = self
            .db
            .query(
                "SELECT p.owner_kind, COALESCE(e.series_id, p.owner_id), \
                 MAX(CASE WHEN p.watched THEN 1 ELSE 0 END), MAX(p.updated_at) \
                 FROM watch_progress p \
                 LEFT JOIN episodes e ON p.owner_kind = 'episode' AND e.id = p.owner_id \
                 WHERE p.user_id = ? \
                 GROUP BY p.owner_kind, COALESCE(e.series_id, p.owner_id)",
            )
            .bind(user_id)
            .fetch_all(&self.db)
            .await?;
        let mut marked = HashMap::new();
        for row in rows {
            let kind: String = row.get_index(0)?;
            marked.insert(
                (kind != KIND_MOVIE, row.get_index(1)?),
                Marked {
                    watched: row.get_index::<i64>(2)? == 1,
                    last: Timestamp(row.get_index(3)?),
                },
            );
        }
        Ok((played, marked))
    }

    /// TMDB's genre ids by name in the metadata language. Empty when that is
    /// English, whose names are in [`taste::GENRES`], and when TMDB does not
    /// answer; the next page asks again.
    pub(super) async fn genre_ids(&self) -> &HashMap<String, i64> {
        static NONE: std::sync::LazyLock<HashMap<String, i64>> =
            std::sync::LazyLock::new(HashMap::new);
        if self.tmdb.language().starts_with("en") {
            return &NONE;
        }
        let ids = self
            .genre_ids
            .get_or_try_init(|| async {
                let mut ids = self.tmdb.genre_ids(Kind::Series).await?;
                ids.extend(self.tmdb.genre_ids(Kind::Movie).await?);
                Ok::<_, moss_metadata::Error>(ids.into_iter().collect())
            })
            .await;
        ids.unwrap_or_else(|e| {
            if !e.is_not_configured() {
                tracing::warn!(error = %e, "search: cannot fetch TMDB's genres");
            }
            &NONE
        })
    }

    /// The `titles_metadata` ids of `titles`, in their order. A title of a list
    /// gets a row, as a result of an online search does.
    async fn ids_of(
        &self,
        titles: Vec<(Key, Source<'_>)>,
        ids: &mut HashMap<Key, String>,
        now: Timestamp,
    ) -> Result<Vec<String>> {
        let mut out = Vec::with_capacity(titles.len());
        for (key, source) in titles {
            if let Some(id) = ids.get(&key) {
                out.push(id.clone());
                continue;
            }
            let id = match source {
                Source::Held(id) => Some(id.to_string()),
                Source::Listed(item) => {
                    let kind = if item.series { KIND_SERIES } else { KIND_MOVIE };
                    let result = online_result(item.clone().into(), Some(&*self.tmdb)).await;
                    store_results(&*self.store, now, "tmdb", vec![(kind, result)])
                        .await
                        .map_err(|e| crate::context("store a title", e))?
                        .pop()
                }
            };
            if let Some(id) = id {
                ids.insert(key, id.clone());
                out.push(id);
            }
        }
        Ok(out)
    }
}

/// What a user played of a film or series.
#[derive(Clone, Copy)]
struct Played {
    /// The films or episodes they watched, not just opened.
    parts: i64,
    enough: bool,
    last: Timestamp,
}

/// The progress a user has in a film or series.
#[derive(Clone, Copy)]
struct Marked {
    watched: bool,
    last: Timestamp,
}

impl Held {
    /// Adds the copy of the same title in another library.
    fn join(&mut self, other: Held) {
        if other.visible && !self.visible {
            self.metadata_id = other.metadata_id;
            self.visible = true;
        }
        self.played = match (self.played, other.played) {
            (Some((a, x)), Some((b, y))) => Some((a.max(b), x.max(y))),
            (a, b) => a.or(b),
        };
        self.marked = self.marked.max(other.marked);
        self.known |= other.known;
        self.libraries.extend(other.libraries);
    }

    fn in_scope(&self, scope: &Scope) -> bool {
        scope.all || self.libraries.iter().any(|id| scope.libraries.contains(id))
    }

    fn reason(&self) -> Reason {
        Reason {
            title: self.title.clone(),
            libraries: self.libraries.clone(),
        }
    }
}

/// The list of what TMDB recommends beside a title, when it has a TMDB id.
fn like(key: &Key) -> Option<Ask> {
    match key {
        Key::Tmdb(series, id) => Some(Ask::Like(kind_of(*series), *id)),
        Key::Stored(_) => None,
    }
}

/// How close a title is to the taste it fits best, in percent, and the places
/// in the history of the watched titles that lead to it: those TMDB recommends
/// it beside, or else the ones the taste is made of.
fn best_match(
    key: &Key,
    traits: &Traits,
    scorers: &[Scorer],
    leads: &[Leads],
) -> Option<(i64, Vec<usize>)> {
    let fits = scorers.iter().zip(leads);
    let (percent, scorer, leads) = fits
        .filter(|(scorer, _)| traits.fits(scorer.taste))
        .map(|(scorer, leads)| {
            let score = scorer.profile.score(traits, leads.share(key));
            (scorer.profile.percent(score), scorer, leads)
        })
        // The first of equals: the row nearest the top.
        .rev()
        .max_by_key(|(percent, ..)| *percent)?;
    let by = match leads.to.get(key) {
        Some(by) => by.iter().map(|(i, _)| *i).take(MATCHED_BY).collect(),
        None => scorer.members.iter().copied().take(MATCHED_BY).collect(),
    };
    Some((percent, by))
}

/// The titles that can be in a row, best first: those the user does not know and
/// no row in `used` has. Of what came out in some days, all: also what the user
/// knows, and what few people voted on or like.
fn candidates<'a>(
    reader: &Reader,
    held: &'a HashMap<Key, Held>,
    lists: &'a HashMap<String, Vec<Listed>>,
    scorer: &Scorer,
    leads: &Leads,
    used: &HashSet<Key>,
) -> Vec<(Key, Candidate<'a>)> {
    let taste = scorer.taste;
    let topic = reader.topic.as_ref();
    let dated = topic.is_some_and(Topic::is_dated);
    // What no list says the rating of is in no page of one.
    let rated = |candidate: &Candidate<'_>| {
        topic.and_then(Topic::rating).is_none_or(|least| {
            let rated =
                |item: &Listed| item.votes >= LEAST_VOTES && item.vote_average >= least as f64;
            candidate.listed.is_some_and(rated)
        })
    };
    let named: Option<HashSet<Key>> = scorer.only_listed.then(|| {
        let named = scorer.popular.iter().filter_map(|key| lists.get(key));
        let key = |item: &Listed| Key::Tmdb(item.series, item.id);
        named.flatten().map(key).collect()
    });
    let mut candidates: HashMap<Key, Candidate<'a>> = held
        .iter()
        .filter(|(_, title)| title.visible)
        .map(|(key, title)| {
            let candidate = Candidate {
                traits: title.traits.clone(),
                source: Source::Held(&title.metadata_id),
                listed: None,
            };
            (key.clone(), candidate)
        })
        .collect();
    let mut offer = |item: &'a Listed, by_keyword: bool| {
        let key = Key::Tmdb(item.series, item.id);
        let quality = taste::quality(item.vote_average, item.votes);
        if let Some(candidate) = candidates.get_mut(&key) {
            candidate.traits.quality = quality;
            candidate.listed = Some(item);
            if by_keyword {
                candidate.traits.genres.extend(taste.genre);
            }
        } else if reader.beyond_libraries
            && (dated || (item.votes >= least_votes(topic) && quality >= LEAST_QUALITY))
            && !item.poster_path.is_empty()
        {
            let mut traits = of_listed(item, quality);
            if by_keyword {
                traits.genres.extend(taste.genre);
            }
            let candidate = Candidate {
                traits,
                source: Source::Listed(item),
                listed: Some(item),
            };
            candidates.insert(key, candidate);
        }
    };
    for key in &leads.lists {
        for item in lists.get(key).into_iter().flatten() {
            offer(item, false);
        }
    }
    for key in &scorer.popular {
        // A list of keywords says what the genre ids of its titles do not.
        let by_keyword = !key.contains("/k[]/");
        for item in lists.get(key).into_iter().flatten() {
            offer(item, by_keyword);
        }
    }
    let mut scored: Vec<(f64, Key, Candidate<'a>)> = candidates
        .into_iter()
        .filter(|(key, candidate)| {
            candidate.traits.fits(taste)
                && candidate.traits.is_of(topic)
                && rated(candidate)
                && !used.contains(key)
                && named.as_ref().is_none_or(|named| named.contains(key))
                && (dated || !held.get(key).is_some_and(|title| title.known))
        })
        .map(|(key, candidate)| {
            let score = scorer.profile.score(&candidate.traits, leads.share(&key));
            (score, key, candidate)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored
        .into_iter()
        .map(|(_, key, candidate)| (key, candidate))
        .collect()
}

/// The rows of the page of one genre, from its titles, those nearest what the
/// user watches first. A title is in one of them. `members` are the watched
/// titles of the genre.
fn grouped<'a>(
    titles: Vec<(Key, Candidate<'a>)>,
    members: &'a [usize],
    now: Timestamp,
    dice: &Dice,
) -> Vec<Draft<'a>> {
    type Test<'t> = &'t dyn Fn(&Candidate<'_>) -> bool;
    type Value = fn(&Candidate<'_>) -> f64;
    /// Moves a row of the titles that pass `test` out of `from`: of those with
    /// the highest value, and none when they are too few for a row.
    fn take<'a>(
        from: &mut Vec<(Key, Candidate<'a>)>,
        test: Test<'_>,
        value: Value,
        dice: &Dice,
    ) -> Vec<(Key, Candidate<'a>)> {
        let (mut fit, others): (Vec<_>, Vec<_>) = from.drain(..).partition(|(_, c)| test(c));
        fit.sort_by(|a, b| {
            let order = value(&b.1).total_cmp(&value(&a.1));
            order.then_with(|| a.0.cmp(&b.0))
        });
        let rest = fit.split_off(if fit.len() < SHORTEST_ROW {
            0
        } else {
            fit.len().min(POOL)
        });
        let (row, left) = mixed(fit, ROW_LENGTH, quality, dice);
        *from = others;
        from.extend(left);
        from.extend(rest);
        row
    }

    let mut rows = Vec::new();
    let mut add = |id: &str, title: &str, members, titles: Vec<_>| {
        if !titles.is_empty() {
            rows.push(Draft {
                id: id.to_string(),
                kind: RowKind::Group,
                title: title.to_string(),
                topic: None,
                members,
                titles,
            });
        }
    };
    let all: Test<'_> = &|_| true;
    let mut left = titles;
    let small = left.len() <= 2 * ROW_LENGTH;
    let first = match left.len() {
        // All of a small genre, in one row or in two that are as long.
        n if n <= ROW_LENGTH => n,
        n if small => n.div_ceil(2),
        _ => POOL,
    };
    let (id, title) = if members.is_empty() {
        left.sort_by(|a, b| popularity(&b.1).total_cmp(&popularity(&a.1)));
        ("popular", "Most Popular")
    } else {
        ("picked", "Picked for You")
    };
    let rest = left.split_off(first);
    let (row, others) = mixed(left, ROW_LENGTH, quality, &dice.of(id));
    left = others;
    left.extend(rest);
    add(id, title, members, row);
    if small {
        let more = take(&mut left, all, popularity, &dice.of("more"));
        add("more", "More to Explore", &[], more);
        return rows;
    }
    let high: Test<'_> = &|title| quality(title) >= HIGH_QUALITY;
    let rated = take(&mut left, high, quality, &dice.of("rated"));
    add("rated", "Highest Rated", &[], rated);
    let since = new_since(now);
    let new: Test<'_> = &|title| title.listed.is_some_and(|item| item.date >= since);
    let new = take(&mut left, new, popularity, &dice.of("new"));
    add("new", "New Releases", &[], new);
    let gem: Test<'_> = &|title| {
        quality(title) >= GEM_QUALITY && title.listed.is_some_and(|item| item.votes <= GEM_VOTES)
    };
    let gems = take(&mut left, gem, quality, &dice.of("gems"));
    add("gems", "Hidden Gems", &[], gems);
    let until = last_classic_year(now);
    let old: Test<'_> = &|title| title.traits.year.is_some_and(|year| year <= until);
    let classics = take(&mut left, old, popularity, &dice.of("classics"));
    add("classics", "Classics", &[], classics);
    let more = take(&mut left, all, popularity, &dice.of("more"));
    add("more", "More to Explore", &[], more);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(ids: &[i64]) -> Vec<Listed> {
        let item = |&id: &i64| Listed {
            series: true,
            id,
            ..Listed::default()
        };
        ids.iter().map(item).collect()
    }

    /// TMDB names neither of two titles beside the other. What they have in
    /// common is that the same titles are beside both.
    #[test]
    fn titles_that_share_recommendations_lead_to_each_other() {
        let (seen, near, far) = (Key::Tmdb(true, 1), Key::Tmdb(true, 2), Key::Tmdb(true, 3));
        let beside_seen = list(&[10, 11, 12, 13]);
        let lists = HashMap::from([(like(&seen).expect("ask").key(), beside_seen.clone())]);
        let mut leads = Leads::new(&[(7, &seen, 2.0)], &lists);
        assert_eq!(leads.share(&near), 0.0);
        let watched = [Watched {
            place: 7,
            key: &seen,
            weight: 2.0,
            list: &beside_seen,
        }];
        leads.join(&near, &list(&[13, 12, 11, 10]), &watched);
        leads.join(&far, &list(&[20, 21]), &watched);
        assert_eq!(leads.share(&near), 0.5);
        assert_eq!(leads.to[&near][0].0, 7, "it names the watched title");
        assert_eq!(leads.share(&far), 0.0);
        // Named outright counts more.
        leads.join(&far, &list(&[1, 20]), &watched);
        assert_eq!(leads.share(&far), 1.0);
    }

    /// A title of the genre: its id, year, votes and mean vote. A lower id is
    /// more popular.
    fn of_genre(id: i64, year: i64, votes: i64, vote_average: f64) -> Listed {
        Listed {
            id,
            date: format!("{year}-06-01"),
            votes,
            vote_average,
            popularity: 1000.0 - id as f64,
            ..Listed::default()
        }
    }

    fn groups(listed: &[Listed], members: &[usize]) -> Vec<(String, Vec<i64>)> {
        let now = Timestamp::parse_rfc3339("2027-01-01T00:00:00Z").expect("time");
        let titles = listed.iter().map(|item| {
            let quality = taste::quality(item.vote_average, item.votes);
            let candidate = Candidate {
                traits: of_listed(item, quality),
                source: Source::Listed(item),
                listed: Some(item),
            };
            (Key::Tmdb(item.series, item.id), candidate)
        });
        let rows = grouped(titles.collect(), members, now, &Dice::new("a day")).into_iter();
        let ids = |row: &Draft<'_>| {
            let id = |(key, _): &(Key, Candidate<'_>)| match key {
                Key::Tmdb(_, id) => *id,
                Key::Stored(_) => 0,
            };
            row.titles.iter().map(id).collect()
        };
        rows.map(|row| (row.title.clone(), ids(&row))).collect()
    }

    #[test]
    fn a_large_genre_has_a_row_for_each_thing_to_look_for() {
        let mut listed: Vec<Listed> = (1..=30).map(|i| of_genre(i, 2015, 900, 7.0)).collect();
        listed.extend((101..=105).map(|i| of_genre(i, 2015, 5000, 8.5)));
        listed.extend((201..=205).map(|i| of_genre(i, 2026, 900, 7.0)));
        listed.extend((301..=305).map(|i| of_genre(i, 2015, 200, 7.8)));
        listed.extend((401..=405).map(|i| of_genre(i, 1950, 900, 7.0)));
        let rows = groups(&listed, &[]);
        // The hundreds of its ids, and how many titles it has.
        let of: Vec<(&str, Vec<i64>, usize)> = rows
            .iter()
            .map(|(title, ids)| {
                let mut hundreds: Vec<i64> = ids.iter().map(|id| id / 100).collect();
                hundreds.sort();
                hundreds.dedup();
                (title.as_str(), hundreds, ids.len())
            })
            .collect();
        assert_eq!(
            of,
            [
                ("Most Popular", vec![0], 20),
                ("Highest Rated", vec![1], 5),
                ("New Releases", vec![2], 5),
                ("Hidden Gems", vec![3], 5),
                ("Classics", vec![4], 5),
                ("More to Explore", vec![0], 10),
            ]
        );
        // Without enough old ones they are among the others.
        let rows = groups(&listed[..47], &[]);
        assert!(rows.iter().all(|(title, _)| title != "Classics"));
        assert_eq!(rows.last().map(|(_, ids)| ids.len()), Some(12));
    }

    #[test]
    fn a_small_genre_is_shown_whole() {
        let listed: Vec<Listed> = (1..=22).map(|i| of_genre(i, 2015, 60, 6.8)).collect();
        let sizes = |n: usize, members: &[usize]| -> Vec<(String, usize)> {
            let rows = groups(&listed[..n], members).into_iter();
            rows.map(|(title, ids)| (title, ids.len())).collect()
        };
        assert_eq!(sizes(18, &[]), [("Most Popular".to_string(), 18)]);
        assert_eq!(
            sizes(22, &[0]),
            [
                ("Picked for You".to_string(), 11),
                ("More to Explore".to_string(), 11)
            ]
        );
        assert_eq!(sizes(2, &[]), [("Most Popular".to_string(), 2)]);
        assert!(sizes(0, &[]).is_empty());
    }
}
