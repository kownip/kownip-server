//! Makes a page: what the user watched, their tastes, the titles that could be
//! in each row, and which of them are.

use std::collections::{BTreeMap, HashMap, HashSet};

use moss_metadata::tmdb::{Filter, Listed};
use moss_metadata::Kind;
use moss_platform::timestamp::{Timestamp, DAY};

use super::lists::Ask;
use super::taste::{self, Profile, Taste, Traits, World, ANIMATION};
use super::topic::Topic;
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
fn days_before(now: Timestamp, days: i64) -> String {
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

/// The fewest votes of a title on a page of `topic` that no library holds.
fn least_votes(topic: Option<&Topic>) -> i64 {
    match topic.and_then(Topic::language) {
        Some(_) => LEAST_VOTES_IN_LANGUAGE,
        None => LEAST_VOTES,
    }
}

/// What to ask TMDB for a taste: one filter for each of its genre ids, or its
/// keywords where TMDB has no such genre. Keywords are less exact.
fn filters(taste: Taste, topic: Option<&Topic>, series: bool) -> Vec<Filter> {
    let genre = taste.of();
    let mut base = Filter {
        min_votes: least_votes(topic),
        page: 1,
        ..Filter::default()
    };
    if let Some(language) = topic.and_then(Topic::language) {
        base.language = language.tmdb();
    }
    if let Some(era) = topic.and_then(Topic::era) {
        (base.from, base.until) = era.days();
    }
    match taste.world {
        World::Anime => {
            base.genres.push(ANIMATION);
            base.language = "ja".to_string();
        }
        World::Cartoons => base.genres.push(ANIMATION),
        World::Series | World::Films => base.without_genres.push(ANIMATION),
    }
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
    /// of the services; of one topic, a row for each of its genres, and those the
    /// user watches come first.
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
        let tastes = match topic {
            None => taste::tastes(&watched, TASTE_ROWS),
            Some(topic) => {
                let mut tastes = taste::tastes(&watched, taste::GENRES.len());
                let others = taste::other_genres(topic.world, &tastes);
                tastes.extend(others.into_iter().map(|taste| (taste, Vec::new())));
                tastes
            }
        };

        // Every list of the page, asked for together.
        let mut asks: Vec<Ask> = Vec::new();
        let mut scorers: Vec<Scorer> = Vec::new();
        for (taste, members) in tastes {
            let profile = Profile::new(&watched, &members);
            let is_series = |i: &usize| held[keys[*i]].series;
            let (series, films) = match topic {
                None => (
                    members.iter().any(is_series),
                    members.iter().any(|i| !is_series(i)),
                ),
                Some(topic) => topic.world.kinds(),
            };
            let more_of = profile.foreign_language();
            let lists = popular(taste, topic, more_of, series, films);
            let popular = lists.iter().map(Ask::key).collect();
            asks.extend(lists);
            asks.extend(members.iter().take(LED_BY).filter_map(|&i| like(keys[i])));
            scorers.push(Scorer {
                taste,
                members,
                profile,
                popular,
            });
        }
        // What the services have is of every topic.
        let services = if topic.is_none() { SERVICES } else { &[] };
        for (_, _, ids) in services {
            asks.extend(ids.iter().flat_map(|&id| on_service(id, now)));
        }
        let (lists, mut complete) = self.lists(asks, now).await?;

        let mut ids: HashMap<Key, String> = HashMap::new();
        let mut rows = Vec::new();
        let mut used: HashSet<Key> = HashSet::new();
        // What is known of each title on the page, for its match.
        let mut shown: HashMap<Key, Traits> = HashMap::new();
        let mut leads: Vec<Leads> = scorers
            .iter()
            .map(|scorer| {
                let from = scorer.members.iter().take(LED_BY);
                let from: Vec<_> = from.map(|&i| (i, keys[i], watched[i].1)).collect();
                Leads::new(&from, &lists)
            })
            .collect();
        for (scorer, leads) in scorers.iter().zip(&leads) {
            let Scorer { taste, members, .. } = scorer;
            let picked = pick(reader, &held, &lists, scorer, leads, &used);
            if picked.len() < SHORTEST_ROW {
                continue;
            }
            let mut titles = Vec::with_capacity(picked.len());
            for (key, candidate) in picked {
                used.insert(key.clone());
                titles.push((key.clone(), candidate.source));
                shown.insert(key, candidate.traits);
            }
            rows.push(Row {
                id: taste.id(),
                kind: match topic {
                    None => RowKind::Taste,
                    Some(_) => RowKind::Genre,
                },
                title: match topic {
                    None => taste.title(),
                    Some(_) => taste.heading().to_string(),
                },
                because: members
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
    /// user did with it.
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
    async fn genre_ids(&self) -> &HashMap<String, i64> {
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

/// The titles of a taste's row, best first: those the user does not know and no
/// row above has.
fn pick<'a>(
    reader: &Reader,
    held: &'a HashMap<Key, Held>,
    lists: &'a HashMap<String, Vec<Listed>>,
    scorer: &Scorer,
    leads: &Leads,
    used: &HashSet<Key>,
) -> Vec<(Key, Candidate<'a>)> {
    let taste = scorer.taste;
    let topic = reader.topic.as_ref();
    let mut candidates: HashMap<Key, Candidate<'a>> = held
        .iter()
        .filter(|(_, title)| title.visible)
        .map(|(key, title)| {
            let candidate = Candidate {
                traits: title.traits.clone(),
                source: Source::Held(&title.metadata_id),
            };
            (key.clone(), candidate)
        })
        .collect();
    let mut offer = |item: &'a Listed, by_keyword: bool| {
        let key = Key::Tmdb(item.series, item.id);
        let quality = taste::quality(item.vote_average, item.votes);
        if let Some(candidate) = candidates.get_mut(&key) {
            candidate.traits.quality = quality;
            if by_keyword {
                candidate.traits.genres.insert(taste.genre);
            }
        } else if reader.beyond_libraries
            && item.votes >= least_votes(topic)
            && quality >= LEAST_QUALITY
            && !item.poster_path.is_empty()
        {
            let mut traits = of_listed(item, quality);
            if by_keyword {
                traits.genres.insert(taste.genre);
            }
            let source = Source::Listed(item);
            candidates.insert(key, Candidate { traits, source });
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
                && !used.contains(key)
                && !held.get(key).is_some_and(|title| title.known)
        })
        .map(|(key, candidate)| {
            let score = scorer.profile.score(&candidate.traits, leads.share(&key));
            (score, key, candidate)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored
        .into_iter()
        .take(ROW_LENGTH)
        .map(|(_, key, candidate)| (key, candidate))
        .collect()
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
}
