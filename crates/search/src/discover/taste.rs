//! What someone likes, from what they watched: their tastes (a world such as
//! anime, and a genre), and how well a title fits one.
//!
//! Each taste gets a row of its own, and its row is scored against only the
//! watched titles of that taste. One score for the whole page would fill it
//! with whatever the person watches most.

use std::collections::{HashMap, HashSet};

use super::topic::{Era, Topic};

/// Where a title belongs. The genres mean something else in each: an adventure
/// anime is not an adventure film.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum World {
    /// Japanese animation, films and series.
    Anime,
    /// All other animation, films and series.
    Cartoons,
    /// Series that are not animated.
    Series,
    /// Films that are not animated.
    Films,
}

impl World {
    /// The word a row's title ends with.
    pub fn noun(self) -> &'static str {
        match self {
            World::Anime => "Anime",
            World::Cartoons => "Cartoons",
            World::Series => "Shows",
            World::Films => "Movies",
        }
    }
}

/// How a genre is recognised. TMDB has other genres for series than for films,
/// and none at all for some things people look for: keywords find those.
#[derive(Debug)]
pub struct Genre {
    /// The name in a row's title.
    pub label: &'static str,
    /// The names in `titles_metadata.genres`, from TMDB in English and TVDB.
    names: &'static [&'static str],
    /// TMDB's genre ids of series.
    pub series_ids: &'static [i64],
    /// TMDB's genre ids of films.
    pub film_ids: &'static [i64],
    /// The names in `titles_metadata.keywords`.
    keywords: &'static [&'static str],
    /// TMDB's ids of those keywords.
    pub keyword_ids: &'static [i64],
    /// The only world that has it, when one does.
    only: Option<World>,
    /// What watching it says about a person. Nearly every series is a drama.
    weight: f64,
    /// Only for who looks for it: it has a row on the page of a topic, and is no
    /// taste on the page of everything.
    niche: bool,
}

const PLAIN: Genre = Genre {
    label: "",
    names: &[],
    series_ids: &[],
    film_ids: &[],
    keywords: &[],
    keyword_ids: &[],
    only: None,
    weight: 1.0,
    niche: false,
};

/// TMDB's genre of animation, films and series.
pub const ANIMATION: i64 = 16;

/// The genres a taste can have. The place in this list is the genre's id.
pub const GENRES: &[Genre] = &[
    Genre {
        label: "Adventure",
        names: &["Action & Adventure", "Action", "Adventure"],
        series_ids: &[10759],
        film_ids: &[28, 12],
        weight: 0.85,
        ..PLAIN
    },
    Genre {
        label: "Sci-Fi & Fantasy",
        names: &["Sci-Fi & Fantasy", "Science Fiction", "Fantasy"],
        series_ids: &[10765],
        film_ids: &[878, 14],
        weight: 0.85,
        ..PLAIN
    },
    Genre {
        label: "Comedy",
        names: &["Comedy"],
        series_ids: &[35],
        film_ids: &[35],
        weight: 0.7,
        ..PLAIN
    },
    Genre {
        label: "Drama",
        names: &["Drama"],
        series_ids: &[18],
        film_ids: &[18],
        weight: 0.5,
        ..PLAIN
    },
    Genre {
        label: "Crime",
        names: &["Crime"],
        series_ids: &[80],
        film_ids: &[80],
        ..PLAIN
    },
    Genre {
        label: "Mystery",
        names: &["Mystery"],
        series_ids: &[9648],
        film_ids: &[9648],
        ..PLAIN
    },
    Genre {
        label: "Noir",
        keywords: &["noir", "neo-noir", "film noir", "nordic noir"],
        keyword_ids: &[379729, 207268, 9807, 191820],
        niche: true,
        ..PLAIN
    },
    Genre {
        label: "Documentary",
        names: &["Documentary"],
        series_ids: &[99],
        film_ids: &[99],
        ..PLAIN
    },
    Genre {
        label: "Family",
        names: &["Family", "Kids", "Children"],
        series_ids: &[10762, 10751],
        film_ids: &[10751],
        weight: 0.7,
        ..PLAIN
    },
    Genre {
        label: "War",
        names: &["War & Politics", "War"],
        series_ids: &[10768],
        film_ids: &[10752],
        ..PLAIN
    },
    Genre {
        label: "Western",
        names: &["Western"],
        series_ids: &[37],
        film_ids: &[37],
        ..PLAIN
    },
    Genre {
        label: "History",
        names: &["History"],
        film_ids: &[36],
        keywords: &["historical drama", "period drama", "costume drama"],
        keyword_ids: &[15126, 192772, 15060, 195013, 12995],
        ..PLAIN
    },
    Genre {
        label: "Martial Arts",
        keywords: &["martial arts", "wuxia", "xianxia"],
        keyword_ids: &[779, 184656, 234890],
        niche: true,
        ..PLAIN
    },
    Genre {
        label: "Medical",
        keywords: &["medical drama"],
        keyword_ids: &[208788],
        niche: true,
        ..PLAIN
    },
    Genre {
        label: "High School",
        keywords: &["high school"],
        keyword_ids: &[6270],
        niche: true,
        ..PLAIN
    },
    Genre {
        label: "Music",
        names: &["Music", "Musical"],
        film_ids: &[10402],
        ..PLAIN
    },
    Genre {
        label: "Reality",
        names: &["Reality"],
        series_ids: &[10764],
        ..PLAIN
    },
    Genre {
        label: "Romance",
        names: &["Romance"],
        film_ids: &[10749],
        keywords: &[
            "romance",
            "love",
            "romantic comedy",
            "love triangle",
            "teenage romance",
        ],
        keyword_ids: &[9840, 188_237, 128, 9673],
        ..PLAIN
    },
    Genre {
        label: "Horror",
        names: &["Horror"],
        film_ids: &[27],
        keywords: &["horror", "supernatural horror", "survival horror", "zombie"],
        keyword_ids: &[315_058, 256_183, 50_009, 12_377],
        ..PLAIN
    },
    Genre {
        label: "Thriller",
        names: &["Thriller", "Suspense"],
        film_ids: &[53],
        keywords: &[
            "thriller",
            "psychological thriller",
            "suspense",
            "conspiracy",
        ],
        keyword_ids: &[316_362, 12_565, 288_394, 10_410],
        ..PLAIN
    },
    Genre {
        label: "Post-Apocalyptic",
        keywords: &["post-apocalyptic", "post-apocalyptic future", "dystopia"],
        keyword_ids: &[359_337, 4458, 4565],
        ..PLAIN
    },
    Genre {
        label: "Sports",
        names: &["Sport", "Sports"],
        keywords: &["sports", "basketball", "baseball", "soccer", "volleyball"],
        keyword_ids: &[6075, 6496, 1480, 5605],
        ..PLAIN
    },
    Genre {
        label: "Isekai",
        keywords: &[
            "isekai",
            "parallel world",
            "reincarnation",
            "transported to another world",
        ],
        keyword_ids: &[237_451, 33_465, 5484],
        only: Some(World::Anime),
        ..PLAIN
    },
    Genre {
        label: "Slice of Life",
        keywords: &["slice of life", "iyashikei"],
        keyword_ids: &[9914, 291_483],
        only: Some(World::Anime),
        ..PLAIN
    },
];

/// A world, and a genre of it or all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Taste {
    /// The world.
    pub world: World,
    /// The genre, by its place in [`GENRES`]. None: the whole world.
    pub genre: Option<usize>,
}

/// A name as an id: "Sci-Fi & Fantasy" is `sci-fi-fantasy`.
fn slug(name: &str) -> String {
    name.to_lowercase().replace(" & ", "-").replace(' ', "-")
}

impl Taste {
    /// All of a world.
    pub fn whole(world: World) -> Taste {
        Taste { world, genre: None }
    }

    /// Each genre a world has.
    pub fn all_of(world: World) -> Vec<Taste> {
        (0..GENRES.len())
            .filter(|&genre| GENRES[genre].is_in(world))
            .map(|genre| Taste {
                world,
                genre: Some(genre),
            })
            .collect()
    }

    /// The genre itself.
    pub fn of(self) -> Option<&'static Genre> {
        self.genre.map(|genre| &GENRES[genre])
    }

    /// What watching it says about a person.
    fn weight(self) -> f64 {
        self.of().map_or(1.0, |genre| genre.weight)
    }

    /// Whether TMDB can be asked for its series, or for its films.
    pub fn is_listed(self, series: bool) -> bool {
        self.of().is_none_or(|genre| {
            !genre.native_ids(series).is_empty() || !genre.keyword_ids.is_empty()
        })
    }

    /// The row's title: "Adventure Anime".
    pub fn title(self) -> String {
        match self.of() {
            None => self.world.noun().to_string(),
            Some(genre) => format!("{} {}", genre.label, self.world.noun()),
        }
    }

    /// The row's title on a page that says the rest itself.
    pub fn heading(self) -> &'static str {
        match (self.of().map(|genre| genre.label), self.world) {
            (None, world) => world.noun(),
            (Some("Adventure"), _) => "Action & Adventure",
            (Some("History"), World::Series) => "Historical",
            (Some(label), _) => label,
        }
    }

    /// A name for the row that stays the same between builds.
    pub fn id(self) -> String {
        slug(&self.title())
    }

    /// Its name as a genre of the API. The type says shows or movies, so only
    /// one inside anime or cartoons has its world in it.
    pub fn genre_id(self) -> String {
        match (self.of().map(|genre| genre.label), self.world) {
            (Some("Adventure"), World::Series | World::Films) => "action-adventure".to_string(),
            (Some(label), World::Series | World::Films) => slug(label),
            _ => self.id(),
        }
    }
}

/// What is known of a title, whether it is watched, in a library or in a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Traits {
    /// Whether it is a series.
    pub series: bool,
    /// Where it belongs.
    pub world: World,
    /// Its genres, by their place in [`GENRES`].
    pub genres: HashSet<usize>,
    /// The original language, ISO 639-1.
    pub language: String,
    /// The year it came out, when that is known.
    pub year: Option<i64>,
    /// The mean vote, 0 to 10, pulled to the middle when few people voted.
    pub quality: f64,
}

/// The quality of a title nobody voted on.
const MIDDLE: f64 = 6.5;

/// The mean vote, counted as if 200 more people had given [`MIDDLE`].
pub fn quality(average: f64, votes: i64) -> f64 {
    let votes = votes.max(0) as f64;
    (average * votes + MIDDLE * 200.0) / (votes + 200.0)
}

fn world_of(series: bool, animated: bool, anime: bool, language: &str) -> World {
    if anime || (animated && language == "ja") {
        World::Anime
    } else if animated {
        World::Cartoons
    } else if series {
        World::Series
    } else {
        World::Films
    }
}

/// Keeps the genres `world` has.
fn genres_in(world: World, test: impl Fn(&Genre) -> bool) -> HashSet<usize> {
    GENRES
        .iter()
        .enumerate()
        .filter(|(_, g)| g.is_in(world) && test(g))
        .map(|(i, _)| i)
        .collect()
}

impl Traits {
    /// From the names a stored title has. `ids` are TMDB's genre ids by their
    /// name in the metadata language, for names that are not English.
    pub fn of_names(
        series: bool,
        genres: &[String],
        keywords: &[String],
        language: &str,
        ids: &HashMap<String, i64>,
    ) -> Traits {
        let has = |list: &[String], name: &str| list.iter().any(|x| x.eq_ignore_ascii_case(name));
        let ids: Vec<i64> = genres.iter().filter_map(|g| ids.get(g).copied()).collect();
        let anime = has(genres, "Anime") || has(keywords, "anime");
        let animated = has(genres, "Animation") || ids.contains(&ANIMATION);
        let world = world_of(series, animated, anime, language);
        Traits {
            series,
            world,
            genres: genres_in(world, |g| {
                g.names.iter().any(|n| has(genres, n))
                    || g.keywords.iter().any(|n| has(keywords, n))
                    || g.native_ids(series).iter().any(|id| ids.contains(id))
            }),
            language: language.to_string(),
            year: None,
            quality: MIDDLE,
        }
    }

    /// From the genre ids a TMDB list gives.
    pub fn of_ids(series: bool, ids: &[i64], language: &str, quality: f64) -> Traits {
        let world = world_of(series, ids.contains(&ANIMATION), false, language);
        Traits {
            series,
            world,
            genres: genres_in(world, |g| {
                g.native_ids(series).iter().any(|id| ids.contains(id))
            }),
            language: language.to_string(),
            year: None,
            quality,
        }
    }

    /// Whether the title is of `topic`; every title is of none.
    pub fn is_of(&self, topic: Option<&Topic>) -> bool {
        topic.is_none_or(|topic| {
            self.series == topic.of.is_series()
                && topic.genre().is_none_or(|genre| self.fits(genre))
                && topic.language().is_none_or(|l| l.is(&self.language))
                && topic
                    .era()
                    .and_then(Era::years)
                    .is_none_or(|(first, last)| {
                        self.year.is_some_and(|year| (first..=last).contains(&year))
                    })
        })
    }

    /// Whether the title fits `taste`.
    pub fn fits(&self, taste: Taste) -> bool {
        let of_genre = |genre| self.genres.contains(&genre);
        self.world == taste.world && taste.genre.is_none_or(of_genre)
    }

    /// The tastes it says something about.
    pub fn tastes(&self) -> Vec<Taste> {
        let genres = self.genres.iter().filter(|&&genre| !GENRES[genre].niche);
        let taste = |&genre: &usize| Taste {
            world: self.world,
            genre: Some(genre),
        };
        genres.map(taste).collect()
    }

    /// The one it says most about, or its whole world when it has no genre.
    pub fn main_taste(&self) -> Taste {
        let tastes = self.tastes().into_iter();
        tastes
            .max_by(|a, b| a.weight().total_cmp(&b.weight()).then(b.cmp(a)))
            .unwrap_or(Taste::whole(self.world))
    }
}

impl Genre {
    /// TMDB's genre ids for it, of series or of films.
    pub fn native_ids(&self, series: bool) -> &'static [i64] {
        if series {
            self.series_ids
        } else {
            self.film_ids
        }
    }

    /// Whether `world` has it.
    fn is_in(&self, world: World) -> bool {
        self.only.is_none_or(|only| only == world)
    }
}

/// Those of `all` beside the ones in `tastes`. Those that say little, such as
/// drama, are last: a title is in one row, and they would take it from the genre
/// someone looks for.
pub fn others(all: Vec<Taste>, tastes: &[(Taste, Vec<usize>)]) -> Vec<Taste> {
    let mut others = all;
    others.retain(|taste| !tastes.iter().any(|(other, _)| other == taste));
    others.sort_by(|a, b| b.weight().total_cmp(&a.weight()));
    others
}

/// How much a watched title counts: more for more episodes, by less each time,
/// and half as much every 120 days.
pub fn weight(plays: i64, age_days: f64) -> f64 {
    (1.0 + plays.max(0) as f64).log2() * 0.5f64.powf(age_days.max(0.0) / 120.0)
}

/// The fewest watched titles that make a taste.
const LEAST_WATCHED: usize = 2;
/// How much of a watched title's weight is left for the next taste after a row
/// covers it. A big interest gets several rows, and a small one still gets its
/// own.
const COVERED: f64 = 0.5;

/// The tastes in `watched` (traits and weight), at most `limit`, each with the
/// places in `watched` of its titles, heaviest first. The strongest is first,
/// and the worlds take turns after it. One world has at most half of the
/// places, unless the others cannot fill theirs: a title has several genres, so
/// without that the world someone watches most takes nearly all of them. `said`
/// gives the tastes that one title speaks for.
pub fn tastes(
    watched: &[(Traits, f64)],
    limit: usize,
    said: impl Fn(&Traits) -> Vec<Taste>,
) -> Vec<(Taste, Vec<usize>)> {
    let mut pool: HashMap<Taste, Vec<usize>> = HashMap::new();
    for (i, (traits, _)) in watched.iter().enumerate() {
        for taste in said(traits) {
            pool.entry(taste).or_default().push(i);
        }
    }
    pool.retain(|_, members| members.len() >= LEAST_WATCHED);
    let mut left: Vec<f64> = watched.iter().map(|(_, weight)| *weight).collect();
    let mut picked: Vec<(Taste, Vec<usize>)> = Vec::new();
    while picked.len() < limit {
        let full = |world: World| {
            picked
                .iter()
                .filter(|(taste, _)| taste.world == world)
                .count()
                >= limit.div_ceil(2)
        };
        let all_full = pool.keys().all(|taste| full(taste.world));
        let strength = |taste: &Taste, members: &[usize]| {
            taste.weight() * members.iter().map(|&i| left[i]).sum::<f64>()
        };
        // The taste itself breaks a tie, so the page is the same every time.
        let best = pool
            .iter()
            .filter(|(taste, _)| all_full || !full(taste.world))
            .map(|(taste, members)| (strength(taste, members), *taste))
            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        let Some((_, taste)) = best else { break };
        let mut members = pool.remove(&taste).unwrap_or_default();
        for &i in &members {
            left[i] *= COVERED;
        }
        members.sort_by(|&a, &b| watched[b].1.total_cmp(&watched[a].1).then(a.cmp(&b)));
        picked.push((taste, members));
    }
    mixed(picked, |(taste, _)| taste.world)
}

/// `rows` in their order, but never two of one world after each other while
/// another world has one left.
fn mixed<T>(mut rows: Vec<T>, world: impl Fn(&T) -> World) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(rows.len());
    while !rows.is_empty() {
        let last = out.last().map(&world);
        let next = rows
            .iter()
            .position(|row| Some(world(row)) != last)
            .unwrap_or(0);
        out.push(rows.remove(next));
    }
    out
}

/// No title is a perfect match.
const MOST_PERCENT: i64 = 99;

/// What the watched titles of one taste have in common.
pub struct Profile {
    genres: HashMap<usize, f64>,
    languages: HashMap<String, f64>,
}

impl Profile {
    /// The profile of `members`, places in `watched`.
    pub fn new(watched: &[(Traits, f64)], members: &[usize]) -> Profile {
        let total: f64 = members.iter().map(|&i| watched[i].1).sum();
        let mut profile = Profile {
            genres: HashMap::new(),
            languages: HashMap::new(),
        };
        if total <= 0.0 {
            return profile;
        }
        for &i in members {
            let (traits, weight) = &watched[i];
            let share = weight / total;
            *profile
                .languages
                .entry(traits.language.clone())
                .or_default() += share;
            for &genre in &traits.genres {
                *profile.genres.entry(genre).or_default() += share;
            }
        }
        profile
    }

    /// The language other than English that most of it is in, if one is.
    pub fn foreign_language(&self) -> Option<&str> {
        self.languages
            .iter()
            .find(|(language, share)| **share >= 0.5 && !matches!(language.as_str(), "en" | ""))
            .map(|(language, _)| language.as_str())
    }

    /// How well a title fits: `recommended` (0 to 1, how strongly the watched
    /// titles lead to it) counts most, then the language, the other genres and
    /// the votes. The weights come from a test that hid the last part of real
    /// histories and counted how much of it came back.
    pub fn score(&self, traits: &Traits, recommended: f64) -> f64 {
        let shared: f64 = traits
            .genres
            .iter()
            .filter_map(|g| self.genres.get(g))
            .sum();
        let genres = shared / (traits.genres.len().max(1) as f64).sqrt();
        let language = self.languages.get(&traits.language).copied().unwrap_or(0.0);
        recommended + 0.15 * genres + 0.3 * language + 0.03 * traits.quality
    }

    /// The highest score a title can have: all watched titles lead to it, in
    /// the language of most of them, with the genres most of them share, and a
    /// perfect vote.
    fn best(&self) -> f64 {
        let mut shares: Vec<f64> = self.genres.values().copied().collect();
        shares.sort_by(|a, b| b.total_cmp(a));
        let mut shared = 0.0;
        let genres = shares
            .iter()
            .enumerate()
            .map(|(i, share)| {
                shared += share;
                shared / ((i + 1) as f64).sqrt()
            })
            .fold(0.0, f64::max);
        let language = self.languages.values().copied().fold(0.0, f64::max);
        1.0 + 0.15 * genres + 0.3 * language + 0.03 * 10.0
    }

    /// A score as a percentage of the best there can be. It says how close a
    /// title is to what the user watches, not how likely they are to like it.
    pub fn percent(&self, score: f64) -> i64 {
        let share = (score / self.best()).clamp(0.0, 1.0);
        ((share * 100.0).round() as i64).min(MOST_PERCENT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(series: bool, genres: &[&str], keywords: &[&str], language: &str) -> Traits {
        let owned = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Traits::of_names(
            series,
            &owned(genres),
            &owned(keywords),
            language,
            &HashMap::new(),
        )
    }

    fn names(rows: &[(Taste, Vec<usize>)]) -> Vec<String> {
        rows.iter().map(|(taste, _)| taste.title()).collect()
    }

    #[test]
    fn a_title_is_put_in_its_world() {
        let world = |series, genres: &[&str], language| title(series, genres, &[], language).world;
        assert_eq!(world(true, &["Animation"], "ja"), World::Anime);
        assert_eq!(world(false, &["Animation"], "ja"), World::Anime);
        assert_eq!(world(true, &["Animation"], "en"), World::Cartoons);
        assert_eq!(world(true, &["Drama"], "ja"), World::Series);
        assert_eq!(world(false, &["Drama"], "en"), World::Films);
        // TVDB has a genre for it.
        assert_eq!(world(true, &["Anime"], "jpn"), World::Anime);
    }

    /// A list and a stored row say the same of a title, in any metadata language.
    #[test]
    fn the_main_taste_says_most_about_a_title() {
        let main = |series, genres: &[&str], language| {
            title(series, genres, &[], language).main_taste().title()
        };
        let both = ["Drama", "Mystery"];
        assert_eq!(main(true, &both, "en"), "Mystery Shows");
        assert_eq!(main(false, &["Drama"], "en"), "Drama Movies");
        assert_eq!(main(true, &["Animation"], "ja"), "Anime");
        assert_eq!(main(true, &[], "en"), "Shows");
    }

    #[test]
    fn genres_are_the_same_from_names_and_ids() {
        let adventure = title(true, &["Action & Adventure", "Drama"], &[], "en");
        let listed = Traits::of_ids(true, &[10759, 18], "en", MIDDLE);
        assert_eq!(adventure, listed);
        let german = Traits::of_names(
            false,
            &["Abenteuer".to_string(), "Animation".to_string()],
            &[],
            "en",
            &HashMap::from([("Abenteuer".to_string(), 12)]),
        );
        assert_eq!(german, Traits::of_ids(false, &[12, 16], "en", MIDDLE));
    }

    #[test]
    fn keywords_decide_what_tmdb_has_no_genre_for() {
        let romance = title(true, &["Animation", "Comedy"], &["romance", "isekai"], "ja");
        let labels: HashSet<&str> = romance.genres.iter().map(|&g| GENRES[g].label).collect();
        assert_eq!(labels, HashSet::from(["Comedy", "Romance", "Isekai"]));
        // Another world has no isekai row.
        let series = title(true, &["Drama"], &["parallel world"], "en");
        assert!(series
            .genres
            .iter()
            .all(|&g| GENRES[g].is_in(World::Series)));
        assert_eq!(series.genres.len(), 1);
    }

    /// Ten anime and two science fiction series: the series still get a row.
    #[test]
    fn a_big_interest_does_not_crowd_out_a_small_one() {
        let mut watched: Vec<(Traits, f64)> = (0..10)
            .map(|i| {
                let extra = ["Comedy", "Drama", "Mystery"][i % 3];
                let anime = title(true, &["Animation", "Action & Adventure", extra], &[], "ja");
                (anime, 4.0)
            })
            .collect();
        for _ in 0..2 {
            watched.push((title(true, &["Sci-Fi & Fantasy"], &[], "en"), 1.0));
        }
        let rows = tastes(&watched, 10, Traits::tastes);
        assert_eq!(names(&rows)[0], "Adventure Anime");
        let place = names(&rows)
            .iter()
            .position(|name| name == "Sci-Fi & Fantasy Shows");
        assert_eq!(place, Some(1), "{:?}", names(&rows));
        assert_eq!(
            rows[0].1.len(),
            10,
            "every adventure anime is behind its row"
        );
    }

    /// Every anime has five genres, every series two: the anime would take the
    /// most places, and have no more than half.
    #[test]
    fn one_world_has_at_most_half_of_the_rows() {
        let mut watched: Vec<(Traits, f64)> = Vec::new();
        for _ in 0..10 {
            let genres = [
                "Animation",
                "Action & Adventure",
                "Sci-Fi & Fantasy",
                "Comedy",
                "Drama",
                "Mystery",
            ];
            watched.push((title(true, &genres, &["romance", "isekai"], "ja"), 4.0));
        }
        let anime_only = watched.clone();
        for genres in [["Crime", "Drama"], ["Comedy", "Mystery"]] {
            for _ in 0..2 {
                watched.push((title(true, &genres, &[], "en"), 0.1));
            }
        }
        let worlds = |rows: Vec<(Taste, Vec<usize>)>| -> Vec<World> {
            rows.iter().map(|(taste, _)| taste.world).collect()
        };
        use World::{Anime, Series};
        assert_eq!(
            worlds(tastes(&watched, 6, Traits::tastes)),
            [Anime, Series, Anime, Series, Anime, Series]
        );
        // The others have four tastes: the places they leave go back to anime.
        let ten = worlds(tastes(&watched, 10, Traits::tastes));
        assert_eq!(ten.iter().filter(|w| **w == Series).count(), 4);
        assert!(ten.len() > 8, "{ten:?}");
        // Somebody who watches nothing else still gets a full page.
        assert_eq!(worlds(tastes(&anime_only, 6, Traits::tastes)), [Anime; 6]);
    }

    #[test]
    fn a_match_is_a_share_of_the_best_there_can_be() {
        let korean = title(true, &["Drama", "Crime"], &[], "ko");
        let profile = Profile::new(&[(korean.clone(), 2.0), (korean.clone(), 1.0)], &[0, 1]);
        let perfect = Traits {
            quality: 10.0,
            ..korean.clone()
        };
        let percent = |traits: &Traits, led: f64| profile.percent(profile.score(traits, led));
        assert_eq!(percent(&perfect, 1.0), MOST_PERCENT);
        assert!(percent(&korean, 1.0) > percent(&korean, 0.3));
        assert!(percent(&korean, 0.3) > percent(&korean, 0.0));
        let other = title(true, &["Comedy"], &[], "en");
        assert!(percent(&other, 0.0) < percent(&korean, 0.0));
    }

    #[test]
    fn one_watched_title_is_not_a_taste() {
        let watched = [
            (title(true, &["Crime"], &[], "en"), 5.0),
            (title(false, &["Crime"], &[], "en"), 5.0),
        ];
        assert!(tastes(&watched, 10, Traits::tastes).is_empty());
    }

    #[test]
    fn recent_and_longer_watching_counts_more() {
        assert!(weight(20, 0.0) > weight(2, 0.0));
        assert!((weight(3, 120.0) - weight(3, 0.0) / 2.0).abs() < 1e-9);
        // A clock that went back does not make a title count more.
        assert_eq!(weight(3, -5.0), weight(3, 0.0));
    }

    #[test]
    fn what_the_watched_titles_lead_to_comes_first() {
        let korean = title(true, &["Drama", "Crime"], &[], "ko");
        let watched = [(korean.clone(), 2.0), (korean.clone(), 1.0)];
        let profile = Profile::new(&watched, &[0, 1]);
        assert_eq!(profile.foreign_language(), Some("ko"));
        let english = title(true, &["Drama", "Crime"], &[], "en");
        assert!(profile.score(&korean, 0.0) > profile.score(&english, 0.0));
        assert!(profile.score(&english, 1.0) > profile.score(&korean, 0.0));
    }

    #[test]
    fn row_ids_are_plain_words() {
        for taste in Taste::all_of(World::Anime) {
            let id = taste.id();
            assert!(
                id.chars().all(|c| c.is_ascii_lowercase() || c == '-'),
                "{id}"
            );
        }
    }

    #[test]
    fn row_titles_are_in_title_case() {
        for world in [World::Anime, World::Cartoons, World::Series, World::Films] {
            for taste in Taste::all_of(world)
                .into_iter()
                .chain([Taste::whole(world)])
            {
                let title = taste.title();
                moss_platform::title_case::assert_title_case([&title, taste.heading()]);
            }
        }
    }
}
