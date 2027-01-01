//! What a Discover page is of when it is not of everything: anime, cartoons,
//! series or films, and of these only those in one language or from one time,
//! such as French series or films of the 1980s. Each genre has a row on it, so
//! every mix of the four can be looked at, and nobody has to list them.

use serde::{Deserialize, Serialize};

use super::taste::World;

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

/// The languages a page of `world` can be of. Anime is Japanese, and Japanese
/// animation is anime.
pub fn languages(world: World) -> Vec<&'static Language> {
    let has = |language: &&Language| match world {
        World::Anime => false,
        World::Cartoons => language.code != "ja",
        World::Series | World::Films => true,
    };
    LANGUAGES.iter().filter(has).collect()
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
    /// Anime, cartoons, series or films.
    pub world: World,
    /// A code of [`languages`]. None: every language.
    language: Option<String>,
    /// The id of one of [`ERAS`]. None: every year.
    era: Option<String>,
}

impl Topic {
    /// All of `world`.
    pub fn of(world: World) -> Topic {
        Topic {
            world,
            language: None,
            era: None,
        }
    }

    /// Only the titles in a language, when its world has that.
    pub fn in_language(self, code: &str) -> Option<Topic> {
        let found = languages(self.world).into_iter().find(|l| l.code == code)?;
        let language = Some(found.code.to_string());
        Some(Topic { language, ..self })
    }

    /// Only the titles of an era, when there is one with this id.
    pub fn in_era(self, id: &str) -> Option<Topic> {
        let era = Some(ERAS.iter().find(|era| era.id == id)?.id.to_string());
        Some(Topic { era, ..self })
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

    /// Its name in the database: `anime`, `series/fr`, `films/fr/1980s`.
    pub fn id(&self) -> String {
        let parts = [self.language.as_deref(), self.era.as_deref()];
        let parts = parts.into_iter().flatten();
        std::iter::once(self.world.id())
            .chain(parts)
            .collect::<Vec<_>>()
            .join("/")
    }

    /// Its name for a person: "Anime", "French Series", "Films, Before 1980".
    pub fn name(&self) -> String {
        let of = match self.language() {
            None => self.world.noun().to_string(),
            Some(language) => format!("{} {}", language.name, self.world.noun()),
        };
        match self.era() {
            None => of,
            Some(era) => format!("{of}, {}", era.name),
        }
    }
}
