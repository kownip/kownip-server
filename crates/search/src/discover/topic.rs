//! What a Discover page is of when it is not of everything: shows or movies,
//! and of these only those of one genre, by one studio, in one language or from
//! one time, such as noir shows, or French movies of the 1980s.

use moss_platform::timestamp::Timestamp;
use serde::{Deserialize, Serialize};

use super::studio::{self, Studio};
use super::taste::{Taste, World};

/// Shows or movies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Type {
    /// Films.
    Movies,
    /// Series.
    Shows,
}

impl Type {
    /// Both of them.
    pub const ALL: [Type; 2] = [Type::Movies, Type::Shows];

    /// Its name in the API and the database.
    pub fn id(self) -> &'static str {
        match self {
            Type::Movies => "movies",
            Type::Shows => "shows",
        }
    }

    /// Its name for a person.
    pub fn name(self) -> &'static str {
        self.live_action().noun()
    }

    /// Whether its titles are series.
    pub fn is_series(self) -> bool {
        self == Type::Shows
    }

    /// The world of its titles that are not animated.
    fn live_action(self) -> World {
        match self {
            Type::Movies => World::Films,
            Type::Shows => World::Series,
        }
    }

    /// Its genres. Anime and cartoons are a genre each, and no other genre has
    /// an animated title.
    fn genres(self) -> Vec<Taste> {
        let mut genres = Taste::all_of(self.live_action());
        genres.extend([World::Anime, World::Cartoons].map(Taste::whole));
        genres
    }

    /// The genres someone can choose from, by name. A genre that TMDB has no
    /// list for, such as reality films, is left out.
    pub fn choices(self) -> Vec<Taste> {
        let mut genres = self.genres();
        genres.retain(|genre| genre.is_listed(self.is_series()));
        genres.sort_by_key(|genre| genre.heading());
        genres
    }

    /// The ids of every genre a page can be of, those inside anime and cartoons
    /// too.
    pub fn genre_ids(self) -> Vec<String> {
        self.pages().iter().map(|genre| genre.genre_id()).collect()
    }

    fn pages(self) -> Vec<Taste> {
        let mut pages = self.genres();
        pages.extend([World::Anime, World::Cartoons].map(Taste::all_of).concat());
        pages
    }
}

/// An original language of films and series.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Language {
    /// ISO 639-1.
    pub code: &'static str,
    /// Its English name.
    pub name: &'static str,
    /// The other codes TMDB and TVDB have for it, and for what a viewer takes
    /// for the same: TMDB keeps Cantonese (`cn`) apart.
    #[serde(skip)]
    also: &'static [&'static str],
}

const fn language(
    code: &'static str,
    name: &'static str,
    also: &'static [&'static str],
) -> Language {
    Language { code, name, also }
}

/// The languages with enough titles on TMDB for a page.
const LANGUAGES: &[Language] = &[
    language("ar", "Arabic", &["ara"]),
    language("zh", "Chinese", &["cn", "zho", "chi", "yue"]),
    language("da", "Danish", &["dan"]),
    language("nl", "Dutch", &["nld", "dut"]),
    language("en", "English", &["eng"]),
    language("fi", "Finnish", &["fin"]),
    language("fr", "French", &["fra", "fre"]),
    language("de", "German", &["deu", "ger"]),
    language("he", "Hebrew", &["heb"]),
    language("hi", "Hindi", &["hin"]),
    language("id", "Indonesian", &["ind"]),
    language("it", "Italian", &["ita"]),
    language("ja", "Japanese", &["jpn"]),
    language("ko", "Korean", &["kor"]),
    language("no", "Norwegian", &["nor", "nb", "nob"]),
    language("pl", "Polish", &["pol"]),
    language("pt", "Portuguese", &["por"]),
    language("ru", "Russian", &["rus"]),
    language("es", "Spanish", &["spa"]),
    language("sv", "Swedish", &["swe"]),
    language("tl", "Tagalog", &["tgl", "fil"]),
    language("ta", "Tamil", &["tam"]),
    language("te", "Telugu", &["tel"]),
    language("th", "Thai", &["tha"]),
    language("tr", "Turkish", &["tur"]),
];

impl Language {
    /// Whether `code`, as TMDB or TVDB gives it, is this language.
    pub fn is(&self, code: &str) -> bool {
        self.code == code || self.also.contains(&code)
    }

    /// What TMDB is asked for: its codes for it.
    pub fn tmdb(&self) -> String {
        match self.code {
            "zh" => "zh|cn".to_string(),
            code => code.to_string(),
        }
    }
}

/// Whether `world` has titles in the language `code`. Anime is Japanese, and
/// Japanese animation is anime.
fn speaks(world: World, code: &str) -> bool {
    match world {
        World::Anime => code == "ja",
        World::Cartoons => code != "ja",
        World::Series | World::Films => true,
    }
}

/// A quarter of a year of new shows. Each begins some days before its first
/// month does, as its first shows do: one of December 27 is a winter show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Season {
    /// From December 22 of the year before.
    Winter,
    /// From March 22.
    Spring,
    /// From June 21.
    Summer,
    /// From September 21.
    Fall,
}

impl Season {
    /// In the order of a year.
    const ALL: [Season; 4] = [Season::Winter, Season::Spring, Season::Summer, Season::Fall];

    fn id(self) -> &'static str {
        match self {
            Season::Winter => "winter",
            Season::Spring => "spring",
            Season::Summer => "summer",
            Season::Fall => "fall",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Season::Winter => "Winter",
            Season::Spring => "Spring",
            Season::Summer => "Summer",
            Season::Fall => "Fall",
        }
    }

    /// Its last month and day.
    fn end(self) -> &'static str {
        match self {
            Season::Winter => "03-21",
            Season::Spring => "06-20",
            Season::Summer => "09-20",
            Season::Fall => "12-21",
        }
    }

    /// Its first and its last day in `year`, ISO.
    pub fn days(self, year: i64) -> (String, String) {
        let first = match self {
            Season::Winter => format!("{}-12-22", year - 1),
            Season::Spring => format!("{year}-03-22"),
            Season::Summer => format!("{year}-06-21"),
            Season::Fall => format!("{year}-09-21"),
        };
        (first, format!("{year}-{}", self.end()))
    }

    /// The one that `day` (ISO) is in, and its year.
    fn of(day: &str) -> Option<(Season, i64)> {
        let (year, rest) = (day.get(..4)?.parse().ok()?, day.get(5..10)?);
        let season = Season::ALL.into_iter().find(|season| rest <= season.end());
        Some(season.map_or((Season::Winter, year + 1), |season| (season, year)))
    }

    /// The one `n` after this one.
    pub fn after(self, year: i64, n: i64) -> (Season, i64) {
        let at = year * 4 + self as i64 + n;
        (Season::ALL[at.rem_euclid(4) as usize], at.div_euclid(4))
    }
}

/// A day of the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day([u8; 10]);

impl Day {
    /// The day that `text` names, as in 2026-10-04.
    fn of(text: &str) -> Option<Day> {
        let at = Timestamp::parse_rfc3339(&format!("{text}T00:00:00Z"))?;
        // Not February 30.
        let is_real = at.rfc3339().starts_with(text);
        let day = text.as_bytes().try_into().ok().filter(|_| is_real)?;
        ("1900".."2100").contains(&&text[..4]).then_some(Day(day))
    }
}

impl std::fmt::Display for Day {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

/// A time in which films and series came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Era {
    /// The last months.
    Latest,
    /// One season of a year: Fall 2026.
    Season(Season, i64),
    /// From the first year to the last.
    Years(i64, i64),
    /// From the first day to the last, as someone set them.
    Days(Day, Day),
}

/// The first decade. Before it there is too little for a decade each.
const FIRST_DECADE: i64 = 1980;
const BEFORE_DECADES: Era = Era::Years(1870, FIRST_DECADE - 1);
/// The years before this one that have all their seasons among the choices.
const YEARS_OF_SEASONS: i64 = 2;
/// The fewest single years among the choices.
const SINGLE_YEARS: i64 = 10;

/// An era that someone can choose.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct EraChoice {
    /// Its name in the API.
    pub id: String,
    /// Its name for a person.
    pub name: String,
}

impl Era {
    /// The choices on `today` (ISO), the newest first, in steps that grow: the
    /// latest, the seasons from the next one back through two full years, single
    /// years down to the first of a decade, and the decades before that. What is
    /// no longer among them has a page too, so a pin of it stays.
    pub fn choices(today: &str) -> Vec<EraChoice> {
        let Some((now, year)) = Season::of(today) else {
            return Vec::new();
        };
        let before = now as i64 + YEARS_OF_SEASONS * 4;
        let seasons = (-before..=1).rev().map(|n| now.after(year, n));
        let newest = year - YEARS_OF_SEASONS - 1;
        let oldest = (newest - SINGLE_YEARS + 1).div_euclid(10) * 10;
        let years = (oldest..=newest).rev().map(|year| Era::Years(year, year));
        let decades = (FIRST_DECADE..oldest).step_by(10);
        let decades: Vec<Era> = decades.map(|first| Era::Years(first, first + 9)).collect();
        std::iter::once(Era::Latest)
            .chain(seasons.map(|(season, year)| Era::Season(season, year)))
            .chain(years)
            .chain(decades.into_iter().rev())
            .chain([BEFORE_DECADES])
            .map(|era| EraChoice {
                id: era.id(),
                name: era.name(),
            })
            .collect()
    }

    /// The era with this id.
    fn by_id(id: &str) -> Option<Era> {
        if id == "latest" {
            return Some(Era::Latest);
        }
        if id == BEFORE_DECADES.id() {
            return Some(BEFORE_DECADES);
        }
        if let Some((first, last)) = id.split_once("..") {
            let (first, last) = (Day::of(first)?, Day::of(last)?);
            return (first <= last).then_some(Era::Days(first, last));
        }
        let year = |text: &str| -> Option<i64> {
            let plain = text.len() == 4 && text.bytes().all(|b| b.is_ascii_digit());
            let year = text.parse().ok().filter(|_| plain)?;
            (1900..2100).contains(&year).then_some(year)
        };
        if let Some(first) = id.strip_suffix('s') {
            let first = year(first).filter(|first| *first >= FIRST_DECADE && first % 10 == 0)?;
            return Some(Era::Years(first, first + 9));
        }
        let Some((season, of)) = id.split_once('-') else {
            return year(id).map(|year| Era::Years(year, year));
        };
        let season = Season::ALL.into_iter().find(|one| one.id() == season)?;
        Some(Era::Season(season, year(of)?))
    }

    fn id(self) -> String {
        match self {
            Era::Latest => "latest".to_string(),
            Era::Season(season, year) => format!("{}-{year}", season.id()),
            Era::Years(first, last) if first == last => first.to_string(),
            BEFORE_DECADES => format!("before-{FIRST_DECADE}"),
            Era::Years(first, _) => format!("{first}s"),
            Era::Days(first, last) => format!("{first}..{last}"),
        }
    }

    fn name(self) -> String {
        match self {
            Era::Latest => "Latest Releases".to_string(),
            Era::Season(season, year) => format!("{} {year}", season.name()),
            Era::Years(first, last) if first == last => first.to_string(),
            BEFORE_DECADES => format!("Before {FIRST_DECADE}"),
            Era::Years(first, _) => format!("{first}s"),
            Era::Days(first, last) => format!("{first} to {last}"),
        }
    }

    /// Its first and its last year. None for one that is of days: the year of a
    /// title does not say whether it is in that.
    pub fn years(self) -> Option<(i64, i64)> {
        match self {
            Era::Years(first, last) => Some((first, last)),
            Era::Latest | Era::Season(..) | Era::Days(..) => None,
        }
    }
}

/// What a page is of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Topic {
    /// Shows or movies.
    #[serde(rename = "type")]
    pub of: Type,
    /// One of [`Type::genre_ids`]. None: every genre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    genre: Option<String>,
    /// The id of one of [`Topic::studios`]. None: every studio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    studio: Option<String>,
    /// A code of [`Topic::languages`]. None: every language.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    /// The id of an [`Era`]. None: every year.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    era: Option<String>,
    /// One of [`RATINGS`]. None: every rating.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rating: Option<i64>,
}

/// The lowest ratings that someone can choose, of 10.
pub const RATINGS: [i64; 3] = [8, 7, 6];

impl Topic {
    /// All of a type.
    pub fn of(of: Type) -> Topic {
        Topic {
            of,
            genre: None,
            studio: None,
            language: None,
            era: None,
            rating: None,
        }
    }

    /// Only the titles of a genre, when its type has that, by any studio.
    pub fn in_genre(self, id: &str) -> Option<Topic> {
        let known = self.of.pages().iter().any(|genre| genre.genre_id() == id);
        let genre = Some(id.to_string());
        known.then_some(Topic {
            genre,
            studio: None,
            ..self
        })
    }

    /// Only the titles of a studio, when its genre has that.
    pub fn in_studio(self, id: &str) -> Option<Topic> {
        let found = self.studios().into_iter().find(|s| s.id == id)?;
        let studio = Some(found.id.to_string());
        Some(Topic { studio, ..self })
    }

    /// Only the titles in a language, when its genre has that.
    pub fn in_language(self, code: &str) -> Option<Topic> {
        let found = self.languages().into_iter().find(|l| l.code == code)?;
        let language = Some(found.code.to_string());
        Some(Topic { language, ..self })
    }

    /// Only the titles of an era, when there is one with this id.
    pub fn in_era(self, id: &str) -> Option<Topic> {
        let era = Some(Era::by_id(id)?.id());
        Some(Topic { era, ..self })
    }

    /// Only the titles rated `least` or better, when that is a choice.
    pub fn in_rating(self, least: &str) -> Option<Topic> {
        let known = RATINGS.into_iter().find(|one| one.to_string() == least);
        known.map(|least| Topic {
            rating: Some(least),
            ..self
        })
    }

    /// The studios it can be narrowed to: none without a genre, because those of
    /// anime and of films have nothing in common.
    pub fn studios(&self) -> Vec<&'static Studio> {
        let genre = self.genre();
        genre.map_or_else(Vec::new, |genre| studio::studios(self.of, genre.world))
    }

    /// The languages it can be narrowed to. Anime has only one.
    pub fn languages(&self) -> Vec<&'static Language> {
        let world = self.genre().map(|genre| genre.world);
        LANGUAGES
            .iter()
            .filter(|language| match world {
                Some(World::Anime) => false,
                Some(world) => speaks(world, language.code),
                None => true,
            })
            .collect()
    }

    /// Its genre.
    pub fn genre(&self) -> Option<Taste> {
        let id = self.genre.as_deref()?;
        let mut pages = self.of.pages().into_iter();
        pages.find(|genre| genre.genre_id() == id)
    }

    /// The genres its page has a row for each of. None: its genre has no others
    /// in it, or only one studio or some days of it are asked for, and the page is
    /// of that one.
    pub fn parts(&self) -> Option<Vec<Taste>> {
        if self.studio.is_some() || (self.genre.is_some() && self.is_dated()) {
            return None;
        }
        let mut parts = match self.genre() {
            None => self.of.genres(),
            Some(whole) if whole.genre.is_none() => Taste::all_of(whole.world),
            Some(_) => return None,
        };
        if let Some(language) = self.language() {
            parts.retain(|part| speaks(part.world, language.code));
        }
        Some(parts)
    }

    /// Its studio.
    pub fn studio(&self) -> Option<&'static Studio> {
        self.studio.as_deref().and_then(studio::by_id)
    }

    /// Its language.
    pub fn language(&self) -> Option<&'static Language> {
        let code = self.language.as_deref()?;
        LANGUAGES.iter().find(|language| language.code == code)
    }

    /// Its era.
    pub fn era(&self) -> Option<Era> {
        self.era.as_deref().and_then(Era::by_id)
    }

    /// Whether it is of some days, not of years: a season, or the latest.
    pub fn is_dated(&self) -> bool {
        self.era().is_some_and(|era| era.years().is_none())
    }

    /// The lowest rating of its titles, of 10.
    pub fn rating(&self) -> Option<i64> {
        self.rating
    }

    /// Its name in the database: `shows`, `shows/genre=noir/language=fr`.
    pub fn id(&self) -> String {
        let narrowed = [
            ("genre", &self.genre),
            ("studio", &self.studio),
            ("language", &self.language),
            ("era", &self.era),
        ];
        let mut id = self.of.id().to_string();
        for (by, value) in narrowed {
            if let Some(value) = value {
                id.push_str(&format!("/{by}={value}"));
            }
        }
        if let Some(least) = self.rating {
            id.push_str(&format!("/rating={least}"));
        }
        id
    }

    /// Its name for a person: "Shows", "French Noir Shows", "MAPPA Anime
    /// Shows", "Movies, Before 1980".
    pub fn name(&self) -> String {
        let genre = self.genre().map(|genre| match genre.world {
            World::Anime | World::Cartoons => genre.title(),
            World::Series | World::Films => genre.heading().to_string(),
        });
        let words = [
            self.language().map(|language| language.name.to_string()),
            self.studio().map(|studio| studio.name.to_string()),
            genre,
            Some(self.of.name().to_string()),
        ];
        let of = words.into_iter().flatten().collect::<Vec<_>>().join(" ");
        let era = self.era().map(Era::name);
        let rating = self.rating.map(|least| format!("Rated {least}+"));
        let parts = [Some(of), era, rating].into_iter().flatten();
        parts.collect::<Vec<_>>().join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_genre_has_one_id_for_each_page() {
        for of in Type::ALL {
            let ids = of.genre_ids();
            let mut once = ids.clone();
            once.sort();
            once.dedup();
            assert_eq!(once.len(), ids.len(), "{ids:?}");
            for id in ["noir", "sci-fi-fantasy", "action-adventure", "history"] {
                assert!(ids.iter().any(|known| known == id), "{id}");
            }
            for id in [
                "anime",
                "adventure-anime",
                "isekai-anime",
                "comedy-cartoons",
            ] {
                assert!(ids.iter().any(|known| known == id), "{id}");
            }
            for id in ["isekai", "isekai-cartoons", "series", "noir-shows"] {
                assert!(Topic::of(of).in_genre(id).is_none(), "{id}");
            }
        }
    }

    #[test]
    fn the_choices_are_by_name_and_all_have_titles() {
        let names = |of: Type| -> Vec<&str> {
            let choices = of.choices();
            choices.iter().map(|genre| genre.heading()).collect()
        };
        let shows = names(Type::Shows);
        assert_eq!(shows[..3], ["Action & Adventure", "Anime", "Cartoons"]);
        assert!(shows.contains(&"Reality") && !shows.contains(&"Music"));
        let movies = names(Type::Movies);
        assert!(movies.contains(&"Music") && !movies.contains(&"Reality"));
    }

    #[test]
    fn a_topic_has_a_name_and_an_id() {
        let noir = Topic::of(Type::Shows).in_genre("noir").expect("noir");
        let french = noir.clone().in_language("fr").expect("French");
        assert_eq!(french.name(), "French Noir Shows");
        assert_eq!(french.id(), "shows/genre=noir/language=fr");
        let anime = Topic::of(Type::Movies).in_genre("adventure-anime");
        let anime = anime.expect("anime");
        assert_eq!(anime.name(), "Adventure Anime Movies");
        assert!(anime.languages().is_empty());
        let old = Topic::of(Type::Movies).in_era("before-1980").expect("old");
        assert_eq!(old.name(), "Movies, Before 1980");
        let good = old.in_rating("8").expect("rated");
        assert_eq!(good.name(), "Movies, Before 1980, Rated 8+");
        assert_eq!(good.id(), "movies/era=before-1980/rating=8");
        assert!(good.in_rating("5").is_none());
    }

    #[test]
    fn a_studio_belongs_to_the_genres_that_it_makes() {
        let of = |of: Type, genre: &str| Topic::of(of).in_genre(genre).expect("genre");
        let anime = of(Type::Shows, "anime");
        let mappa = anime.clone().in_studio("mappa").expect("MAPPA");
        assert_eq!(mappa.id(), "shows/genre=anime/studio=mappa");
        assert_eq!(mappa.name(), "MAPPA Anime Shows");
        assert!(anime.parts().is_some() && mappa.parts().is_none());
        assert!(of(Type::Shows, "isekai-anime").in_studio("mappa").is_some());
        let horror = of(Type::Movies, "horror").in_language("fr").expect("fr");
        let horror = horror.in_studio("a24").expect("A24");
        assert_eq!(horror.name(), "French A24 Horror Movies");
        // Films only, another world, and no genre.
        assert!(anime.in_studio("studio-ghibli").is_none());
        assert!(of(Type::Shows, "crime").in_studio("mappa").is_none());
        assert!(Topic::of(Type::Movies).in_studio("a24").is_none());
        // Another genre is of every studio.
        let other = mappa.in_genre("noir").expect("noir");
        assert_eq!(other.id(), "shows/genre=noir");
    }

    #[test]
    fn the_eras_begin_with_the_next_season() {
        let ids = |today: &str| -> Vec<String> {
            let choices = Era::choices(today).into_iter();
            choices.map(|era| era.id).collect()
        };
        let new_year = ids("2027-01-02");
        let seasons = [
            "latest spring-2027 winter-2027",
            "fall-2026 summer-2026 spring-2026 winter-2026",
            "fall-2025 summer-2025 spring-2025 winter-2025",
        ];
        let years = "2024 2023 2022 2021 2020 2019 2018 2017 2016 2015 2014 2013 2012 2011 2010";
        let decades = "2000s 1990s 1980s before-1980";
        let all = [seasons.join(" ").as_str(), years, decades].join(" ");
        assert_eq!(new_year.join(" "), all);
        // The years end where a decade does, in every year, so none is there twice.
        for year in 2026..2060 {
            let ids = ids(&format!("{year}-11-01"));
            assert!(ids.contains(&format!("winter-{}", year - 2)), "{year}");
            let single = |id: &&String| id.parse::<i64>().is_ok();
            let single: Vec<i64> = ids
                .iter()
                .filter(single)
                .flat_map(|id| id.parse())
                .collect();
            assert_eq!(single[0], year - 3);
            let last = single.last().expect("a year");
            assert!(last % 10 == 0 && (10..20).contains(&single.len()), "{year}");
            assert!(ids.contains(&format!("{}s", last - 10)), "{year}");
            assert!(!ids.contains(&format!("{last}s")), "{year}");
        }
        // The last days of December are of the winter, and so on.
        for (day, next) in [
            ("2026-12-21", "winter-2027"),
            ("2026-12-22", "spring-2027"),
            ("2027-03-22", "summer-2027"),
            ("2027-09-20", "fall-2027"),
        ] {
            assert_eq!(ids(day)[1], next, "{day}");
        }
        for era in Era::choices("2027-01-02") {
            let known = Era::by_id(&era.id).expect("an era");
            assert_eq!((known.id(), known.name()), (era.id, era.name));
        }
        // A pin of what has left the choices.
        for (id, years) in [("2020s", (2020, 2029)), ("2026", (2026, 2026))] {
            assert_eq!(Era::by_id(id).and_then(Era::years), Some(years), "{id}");
        }
        for bad in [
            "fall",
            "fall-26",
            "fall-+202",
            "autumn-2026",
            "fall-1800",
            "1970s",
            "2015s",
            "1870",
            "26",
        ] {
            assert!(Era::by_id(bad).is_none(), "{bad}");
        }
        let days = Era::by_id("2019-03-01..2020-02-29").expect("days");
        assert_eq!(days.id(), "2019-03-01..2020-02-29");
        assert_eq!(days.name(), "2019-03-01 to 2020-02-29");
        for bad in [
            "2019-03-01",
            "2019-03-01..",
            "2019-03-02..2019-03-01",
            "2019-02-30..2019-03-01",
            "2019-3-1..2019-03-02",
            "1890-01-01..1900-01-01",
        ] {
            assert!(Era::by_id(bad).is_none(), "{bad}");
        }
        let (from, until) = Season::Winter.days(2027);
        assert_eq!((&from[..], &until[..]), ("2026-12-22", "2027-03-21"));
        let fall = Topic::of(Type::Shows).in_genre("anime").expect("anime");
        let fall = fall.in_era("fall-2026").expect("fall");
        assert_eq!(fall.id(), "shows/genre=anime/era=fall-2026");
        assert_eq!(fall.name(), "Anime Shows, Fall 2026");
        assert!(fall.parts().is_none(), "one list, not a row for each genre");
    }

    /// Anime has no row on the page of French shows, and the rest has one.
    #[test]
    fn a_language_has_only_the_genres_that_speak_it() {
        let worlds = |code: &str| {
            let topic = Topic::of(Type::Shows).in_language(code).expect(code);
            let parts = topic.parts().expect("parts");
            [World::Anime, World::Cartoons]
                .map(|world| parts.iter().any(|part| part.world == world))
        };
        assert_eq!(worlds("fr"), [false, true]);
        assert_eq!(worlds("ja"), [true, false]);
    }
}
