//! What a Discover page is of when it is not of everything: shows or movies,
//! and of these only those of one genre, by one studio, in one language or from
//! one time, such as noir shows, or French movies of the 1980s.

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

/// A time in which films and series came out.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Era {
    /// Its name in the API.
    pub id: &'static str,
    /// Its name for a person.
    pub name: &'static str,
    /// The first year, and the last.
    #[serde(skip)]
    years: (i64, i64),
}

/// The newest is first. Before 1980 there is too little for a decade each.
pub const ERAS: &[Era] = &[
    era("2020s", "2020s", (2020, 2029)),
    era("2010s", "2010s", (2010, 2019)),
    era("2000s", "2000s", (2000, 2009)),
    era("1990s", "1990s", (1990, 1999)),
    era("1980s", "1980s", (1980, 1989)),
    era("before-1980", "Before 1980", (1870, 1979)),
];

const fn era(id: &'static str, name: &'static str, years: (i64, i64)) -> Era {
    Era { id, name, years }
}

impl Era {
    /// Whether `year` is in it.
    pub fn has(&self, year: i64) -> bool {
        (self.years.0..=self.years.1).contains(&year)
    }

    /// Its first and its last day, ISO.
    pub fn days(&self) -> (String, String) {
        let (first, last) = self.years;
        (format!("{first}-01-01"), format!("{last}-12-31"))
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
    /// The id of one of [`ERAS`]. None: every year.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    era: Option<String>,
}

impl Topic {
    /// All of a type.
    pub fn of(of: Type) -> Topic {
        Topic {
            of,
            genre: None,
            studio: None,
            language: None,
            era: None,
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
        let era = Some(ERAS.iter().find(|era| era.id == id)?.id.to_string());
        Some(Topic { era, ..self })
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
    /// in it, or only one studio of it is asked for, and the page is of that one.
    pub fn parts(&self) -> Option<Vec<Taste>> {
        if self.studio.is_some() {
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
    pub fn era(&self) -> Option<&'static Era> {
        let id = self.era.as_deref()?;
        ERAS.iter().find(|era| era.id == id)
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
        match self.era() {
            None => of,
            Some(era) => format!("{of}, {}", era.name),
        }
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
