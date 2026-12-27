//! The SQL behind title management: per-title settings and the monitored
//! flags of films, series, seasons and episodes.

use thiserror::Error;

pub use moss_catalog::title_remove::title_folder;
use moss_catalog::{OWNER_EPISODE, OWNER_MOVIE, TITLE_MOVIE, TITLE_SERIES};
use moss_platform::db::{self, Db};

/// A store error.
#[derive(Debug, Error)]
pub enum Error {
    /// No such title, season or episode.
    #[error("titles: not found")]
    NotFound,
    /// Episode ids that name no episode.
    #[error("titles: unknown episodes {0:?}")]
    UnknownEpisodes(Vec<String>),
    /// The database failed.
    #[error("titles: {0}")]
    Db(#[from] db::Error),
}

type Result<T> = std::result::Result<T, Error>;

/// A film or a series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A row of `series`.
    Series,
    /// A row of `movies`.
    Movie,
}

impl Kind {
    fn table(self) -> &'static str {
        match self {
            Kind::Series => "series",
            Kind::Movie => "movies",
        }
    }

    /// The columns of the kind's own settings.
    fn settings_columns(self) -> &'static str {
        match self {
            Kind::Series => "series_type, monitor_new_seasons, episode_order",
            Kind::Movie => "minimum_availability",
        }
    }

    /// The `title_kind` of `title_tags` and `title_history`.
    fn title_kind(self) -> &'static str {
        match self {
            Kind::Series => TITLE_SERIES,
            Kind::Movie => TITLE_MOVIE,
        }
    }

    /// The resource name in a 404.
    pub fn resource(self) -> &'static str {
        match self {
            Kind::Series => "series",
            Kind::Movie => "movie",
        }
    }
}

/// A live file of a title.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRow {
    /// The file id.
    pub id: String,
    /// The library.
    pub library_id: String,
    /// The path relative to the library root.
    pub rel_path: String,
    /// The size in bytes.
    pub size: i64,
    /// A quality key.
    pub quality: Option<String>,
    /// Language names.
    pub languages: Vec<String>,
    /// The release group.
    pub release_group: Option<String>,
    /// `release`, `name` or `manual`.
    pub quality_source: Option<String>,
    /// The episodes it holds, for a series file: id, season and number.
    pub episodes: Vec<(String, i64, i64)>,
}

const FILE_ROW_COLS: &str =
    "f.id, f.library_id, f.rel_path, f.size, f.quality, f.languages, f.release_group, f.quality_source";

fn file_row(row: &db::Row) -> Result<FileRow> {
    let languages: Option<String> = row.get("languages")?;
    let episode_id: Option<String> = row.get("episode_id")?;
    let season: Option<i64> = row.get("season_number")?;
    let number: Option<i64> = row.get("episode_number")?;
    Ok(FileRow {
        id: row.get("id")?,
        library_id: row.get("library_id")?,
        rel_path: row.get("rel_path")?,
        size: row.get("size")?,
        quality: row.get("quality")?,
        languages: languages
            .and_then(|l| serde_json::from_str(&l).ok())
            .unwrap_or_default(),
        release_group: row.get("release_group")?,
        quality_source: row.get("quality_source")?,
        episodes: match (episode_id, season, number) {
            (Some(id), Some(s), Some(n)) => vec![(id, s, n)],
            _ => Vec::new(),
        },
    })
}

/// The values of `series.episode_order`.
pub const EPISODE_ORDERS: &[&str] = &["seasons", "absolute"];

/// A title's settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The title id.
    pub id: String,
    /// The library it is in.
    pub library_id: String,
    /// Whether it is monitored.
    pub monitored: bool,
    /// Its quality profile; `None` uses the library default.
    pub profile_id: Option<String>,
    /// Its tags, sorted.
    pub tags: Vec<String>,
    /// The title folder relative to the library root, from its live files;
    /// `None` when it has none, `""` when they sit in the root.
    pub path: Option<String>,
    /// Series only.
    pub series_type: Option<String>,
    /// Series only.
    pub monitor_new_seasons: Option<String>,
    /// Series only: one of [`EPISODE_ORDERS`].
    pub episode_order: Option<String>,
    /// Films only.
    pub minimum_availability: Option<String>,
}

/// A change to a title's settings; `None` leaves a field alone.
#[derive(Debug, Clone, Default)]
pub struct Change {
    /// The monitored flag.
    pub monitored: Option<bool>,
    /// The profile; `Some(None)` returns to the library default.
    pub profile_id: Option<Option<String>>,
    /// Series only.
    pub series_type: Option<String>,
    /// Series only.
    pub monitor_new_seasons: Option<String>,
    /// Series only: one of [`EPISODE_ORDERS`]. The caller regroups the
    /// episodes after a change.
    pub episode_order: Option<String>,
    /// Films only.
    pub minimum_availability: Option<String>,
    /// The new tag list, checked and normalized; it replaces the old one.
    pub tags: Option<Vec<String>>,
}

/// A monitoring preset for a series (design section 2). As in Sonarr,
/// specials (season 0) are left out of every preset but the two specials
/// ones: their flags stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// Every episode.
    All,
    /// Episodes not aired yet.
    Future,
    /// Episodes with no file, aired or not (Sonarr's meaning).
    Missing,
    /// Episodes with a file.
    Existing,
    /// Aired in the last 90 days, or not aired.
    Recent,
    /// S01E01 only.
    Pilot,
    /// Season 1 only.
    FirstSeason,
    /// The highest season only.
    LastSeason,
    /// Season 0 on; other episodes unchanged.
    MonitorSpecials,
    /// Season 0 off; other episodes unchanged.
    UnmonitorSpecials,
    /// No episodes.
    None,
}

/// The preset names, in the order the spec lists them.
pub const PRESETS: &[&str] = &[
    "all",
    "future",
    "missing",
    "existing",
    "recent",
    "pilot",
    "first_season",
    "last_season",
    "monitor_specials",
    "unmonitor_specials",
    "none",
];

impl Preset {
    /// The preset named `name`.
    pub fn parse(name: &str) -> Option<Preset> {
        Some(match name {
            "all" => Preset::All,
            "future" => Preset::Future,
            "missing" => Preset::Missing,
            "existing" => Preset::Existing,
            "recent" => Preset::Recent,
            "pilot" => Preset::Pilot,
            "first_season" => Preset::FirstSeason,
            "last_season" => Preset::LastSeason,
            "monitor_specials" => Preset::MonitorSpecials,
            "unmonitor_specials" => Preset::UnmonitorSpecials,
            "none" => Preset::None,
            _ => return None,
        })
    }

    fn specials_only(self) -> bool {
        matches!(self, Preset::MonitorSpecials | Preset::UnmonitorSpecials)
    }
}

/// The dates a preset compares air dates with (ISO `YYYY-MM-DD`, UTC).
#[derive(Debug, Clone)]
pub struct Dates {
    /// Today. An episode aired when its air date is set and not after today.
    pub today: String,
    /// The first day `recent` counts as recent (today - 90 days).
    pub recent_from: String,
}

/// A season's flag.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SeasonFlag {
    /// The season id.
    pub id: String,
    /// The series id.
    pub series_id: String,
    /// The season number (0 is specials).
    pub number: i64,
    /// Whether it is monitored.
    pub monitored: bool,
}

/// An episode's flag.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct EpisodeFlag {
    /// The episode id.
    pub id: String,
    /// The series id.
    pub series_id: String,
    /// The season id.
    pub season_id: String,
    /// The season number.
    pub season: i64,
    /// The episode number.
    pub number: i64,
    /// Whether it is monitored.
    pub monitored: bool,
}

/// A series' flags.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SeriesFlags {
    /// The series id.
    pub id: String,
    /// The series flag.
    pub monitored: bool,
    /// Every season, by number.
    pub seasons: Vec<SeasonFlag>,
    /// Every episode, by season and number.
    pub episodes: Vec<EpisodeFlag>,
}

const EPISODE_FLAG_SELECT: &str = "SELECT e.id, e.series_id, e.season_id, s.number AS season, \
     e.number, e.monitored FROM episodes e JOIN seasons s ON s.id = e.season_id";

fn scan_episode(row: &db::Row) -> Result<EpisodeFlag> {
    Ok(EpisodeFlag {
        id: row.get("id")?,
        series_id: row.get("series_id")?,
        season_id: row.get("season_id")?,
        season: row.get("season")?,
        number: row.get("number")?,
        monitored: row.get("monitored")?,
    })
}

fn scan_season(row: &db::Row) -> Result<SeasonFlag> {
    Ok(SeasonFlag {
        id: row.get("id")?,
        series_id: row.get("series_id")?,
        number: row.get("number")?,
        monitored: row.get("monitored")?,
    })
}

/// What judges the files of a title.
#[derive(Debug, Clone)]
pub struct TitleProfile {
    /// Its library.
    pub library_id: String,
    /// Its own quality profile. `None`: the default one.
    pub profile_id: Option<String>,
    /// Its original language, as the metadata provider says it.
    pub original_language: Option<String>,
}

/// Title management's store.
#[derive(Clone)]
pub struct Store {
    db: Db,
}

impl Store {
    /// A store over `db`.
    pub fn new(db: Db) -> Store {
        Store { db }
    }

    /// The database.
    pub fn db(&self) -> &Db {
        &self.db
    }

    // --- files ---------------------------------------------------------

    /// What judges the files of title `id`.
    pub async fn title_profile(&self, kind: Kind, id: &str) -> Result<TitleProfile> {
        let row = self
            .db
            .query(&format!(
                "SELECT library_id, profile_id, original_language FROM {} WHERE id = ?",
                kind.table()
            ))
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        Ok(TitleProfile {
            library_id: row.get("library_id")?,
            profile_id: row.get("profile_id")?,
            original_language: row.get("original_language")?,
        })
    }

    /// The live files of title `id`, by season, episode and path. Empty
    /// when the title has none (the caller checks that the title exists).
    pub async fn files(&self, kind: Kind, id: &str) -> Result<Vec<FileRow>> {
        let sql = match kind {
            Kind::Movie => format!(
                "SELECT {FILE_ROW_COLS}, NULL AS episode_id, NULL AS season_number, NULL AS episode_number \
                 FROM video_files f WHERE f.owner_kind = ? AND f.owner_id = ? AND f.removed_at IS NULL \
                 ORDER BY f.rel_path, f.id"
            ),
            Kind::Series => format!(
                "SELECT {FILE_ROW_COLS}, e.id AS episode_id, se.number AS season_number, e.number AS episode_number \
                 FROM owned_files f JOIN episodes e ON e.id = f.owner_id \
                 JOIN seasons se ON se.id = e.season_id \
                 WHERE f.owner_kind = ? AND f.owner_id IN (SELECT id FROM episodes WHERE series_id = ?) \
                 AND f.removed_at IS NULL \
                 ORDER BY se.number, e.number, f.rel_path, f.id"
            ),
        };
        let owner = match kind {
            Kind::Movie => OWNER_MOVIE,
            Kind::Series => OWNER_EPISODE,
        };
        let rows = self
            .db
            .query(&sql)
            .bind(owner)
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        let mut files: Vec<FileRow> = Vec::with_capacity(rows.len());
        for row in &rows {
            let file = file_row(row)?;
            match files.iter_mut().find(|f| f.id == file.id) {
                Some(known) => known.episodes.extend(file.episodes),
                None => files.push(file),
            }
        }
        Ok(files)
    }

    /// The film or series of the live file `id`.
    pub async fn file_title(&self, id: &str) -> Result<(Kind, String)> {
        let row = self
            .db
            .query(
                "SELECT f.owner_kind, f.owner_id, e.series_id FROM video_files f \
                 LEFT JOIN episodes e ON f.owner_kind = ? AND e.id = f.owner_id \
                 WHERE f.id = ? AND f.removed_at IS NULL",
            )
            .bind(OWNER_EPISODE)
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        let owner_kind: String = row.get("owner_kind")?;
        let owner_id: String = row.get("owner_id")?;
        let series_id: Option<String> = row.get("series_id")?;
        match (owner_kind.as_str(), series_id) {
            (OWNER_MOVIE, _) => Ok((Kind::Movie, owner_id)),
            (OWNER_EPISODE, Some(series)) => Ok((Kind::Series, series)),
            _ => Err(Error::NotFound),
        }
    }

    /// Title `id` in words, as its jobs name it: a film with its year
    /// ("Dune (2021)"), a series by name. The guide's title and year stand
    /// in when the row has none.
    pub async fn subject(&self, kind: Kind, id: &str) -> Result<String> {
        let row = self
            .db
            .query(&format!(
                "SELECT t.title, t.year, m.title AS guide_title, m.year AS guide_year \
                 FROM {} t LEFT JOIN titles_metadata m ON m.id = t.metadata_id WHERE t.id = ?",
                kind.table()
            ))
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        let title: Option<String> = row.get("title")?;
        let year: Option<i64> = row.get("year")?;
        let guide_title: Option<String> = row.get("guide_title")?;
        let guide_year: Option<i64> = row.get("guide_year")?;
        let title = title
            .filter(|t| !t.trim().is_empty())
            .or(guide_title)
            .unwrap_or_default();
        let year = year.filter(|y| *y > 0).or(guide_year);
        Ok(moss_acquisition::titles::title_subject(
            &title,
            year,
            kind == Kind::Movie,
        ))
    }

    // --- settings ------------------------------------------------------

    /// The settings of title `id`.
    pub async fn settings(&self, kind: Kind, id: &str) -> Result<Settings> {
        let row = self
            .db
            .query(&format!(
                "SELECT id, library_id, monitored, profile_id, {} FROM {} WHERE id = ?",
                kind.settings_columns(),
                kind.table()
            ))
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        let library_id: String = row.get("library_id")?;
        let mut settings = Settings {
            id: row.get("id")?,
            monitored: row.get("monitored")?,
            profile_id: row.get("profile_id")?,
            tags: Vec::new(),
            path: None,
            series_type: None,
            monitor_new_seasons: None,
            episode_order: None,
            minimum_availability: None,
            library_id: library_id.clone(),
        };
        match kind {
            Kind::Series => {
                settings.series_type = Some(row.get("series_type")?);
                settings.monitor_new_seasons = Some(row.get("monitor_new_seasons")?);
                settings.episode_order = Some(row.get("episode_order")?);
            }
            Kind::Movie => {
                settings.minimum_availability = Some(row.get("minimum_availability")?);
            }
        }
        let tags = self
            .db
            .query("SELECT tag FROM title_tags WHERE title_kind = ? AND title_id = ? ORDER BY tag")
            .bind(kind.title_kind())
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        for row in &tags {
            settings.tags.push(row.get("tag")?);
        }
        let owners = match kind {
            Kind::Series => {
                "f.owner_kind = ? AND f.owner_id IN \
                 (SELECT e.id FROM episodes e WHERE e.series_id = ?)"
            }
            Kind::Movie => "f.owner_kind = ? AND f.owner_id = ?",
        };
        let files = self
            .db
            .query(&format!(
                "SELECT f.rel_path FROM video_files f WHERE {owners} \
                 AND f.library_id = ? AND f.removed_at IS NULL"
            ))
            .bind(match kind {
                Kind::Series => OWNER_EPISODE,
                Kind::Movie => OWNER_MOVIE,
            })
            .bind(id)
            .bind(library_id)
            .fetch_all(&self.db)
            .await?;
        let mut paths = Vec::with_capacity(files.len());
        for row in &files {
            paths.push(row.get::<String>("rel_path")?);
        }
        settings.path = title_folder(&paths, kind == Kind::Series);
        Ok(settings)
    }

    /// Whether quality profile `id` exists.
    pub async fn profile_exists(&self, id: &str) -> Result<bool> {
        Ok(self
            .db
            .query("SELECT id FROM quality_profiles WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .is_some())
    }

    /// Applies `change` to title `id`.
    pub async fn update(&self, kind: Kind, id: &str, change: &Change) -> Result<()> {
        let mut sets: Vec<&str> = Vec::new();
        let mut values: Vec<db::Value> = Vec::new();
        if let Some(monitored) = change.monitored {
            sets.push("monitored = ?");
            values.push(monitored.into());
        }
        if let Some(profile) = &change.profile_id {
            sets.push("profile_id = ?");
            values.push(match profile {
                Some(p) => p.clone().into(),
                None => db::Value::NullText,
            });
        }
        let texts: &[(&str, &Option<String>)] = match kind {
            Kind::Series => &[
                ("series_type = ?", &change.series_type),
                ("monitor_new_seasons = ?", &change.monitor_new_seasons),
                ("episode_order = ?", &change.episode_order),
            ],
            Kind::Movie => &[("minimum_availability = ?", &change.minimum_availability)],
        };
        for (set, value) in texts {
            if let Some(value) = value {
                sets.push(set);
                values.push(value.clone().into());
            }
        }
        let sql = if sets.is_empty() {
            format!("UPDATE {} SET id = id WHERE id = ?", kind.table())
        } else {
            format!(
                "UPDATE {} SET {} WHERE id = ?",
                kind.table(),
                sets.join(", ")
            )
        };
        let mut tx = self.db.begin().await?;
        let mut query = tx.query(&sql);
        for value in values {
            query = query.bind(value);
        }
        if query.bind(id).execute_tx(&mut tx).await? == 0 {
            return Err(Error::NotFound);
        }
        if let Some(tags) = &change.tags {
            let current: Vec<String> = tx
                .query("SELECT tag FROM title_tags WHERE title_kind = ? AND title_id = ?")
                .bind(kind.title_kind())
                .bind(id)
                .fetch_all_tx(&mut tx)
                .await?
                .iter()
                .map(|r| r.get("tag"))
                .collect::<std::result::Result<_, _>>()?;
            // Kept tags keep their `added_at`.
            for tag in current.iter().filter(|t| !tags.contains(t)) {
                tx.query(
                    "DELETE FROM title_tags WHERE title_kind = ? AND title_id = ? AND tag = ?",
                )
                .bind(kind.title_kind())
                .bind(id)
                .bind(tag.as_str())
                .execute_tx(&mut tx)
                .await?;
            }
            let now = moss_platform::timestamp::Timestamp::now().0;
            for tag in tags.iter().filter(|t| !current.contains(t)) {
                tx.query(
                    "INSERT INTO title_tags (title_kind, title_id, tag, added_at) VALUES (?, ?, ?, ?)",
                )
                .bind(kind.title_kind())
                .bind(id)
                .bind(tag.as_str())
                .bind(now)
                .execute_tx(&mut tx)
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    // --- flags -----------------------------------------------------------

    /// The flags of series `id`.
    pub async fn flags(&self, id: &str) -> Result<SeriesFlags> {
        let row = self
            .db
            .query("SELECT monitored FROM series WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        let seasons = self
            .db
            .query(
                "SELECT id, series_id, number, monitored FROM seasons \
                 WHERE series_id = ? ORDER BY number",
            )
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        let episodes = self
            .db
            .query(&format!(
                "{EPISODE_FLAG_SELECT} WHERE e.series_id = ? ORDER BY s.number, e.number"
            ))
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        Ok(SeriesFlags {
            id: id.to_string(),
            monitored: row.get("monitored")?,
            seasons: seasons.iter().map(scan_season).collect::<Result<_>>()?,
            episodes: episodes.iter().map(scan_episode).collect::<Result<_>>()?,
        })
    }

    /// Applies `preset` to series `id` in one transaction (design section 2):
    /// every preset but the two specials ones clears every episode outside
    /// season 0 first, then sets its own outside season 0; the specials
    /// presets touch season 0 only. Season flags follow their episodes in
    /// the seasons the preset touched; the series flag turns on for every
    /// preset but `none`.
    pub async fn apply_preset(&self, id: &str, preset: Preset, dates: &Dates) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let found = tx
            .query("SELECT id FROM series WHERE id = ?")
            .bind(id)
            .fetch_optional_tx(&mut tx)
            .await?;
        if found.is_none() {
            return Err(Error::NotFound);
        }
        // Specials (season 0) are only touched by the two specials presets;
        // every other preset leaves their flags as they are.
        const NOT_SPECIALS: &str =
            "season_id IN (SELECT n.id FROM seasons n WHERE n.series_id = ? AND n.number <> 0)";
        if !preset.specials_only() {
            tx.query(&format!(
                "UPDATE episodes SET monitored = FALSE WHERE series_id = ? AND {NOT_SPECIALS}"
            ))
            .bind(id)
            .bind(id)
            .execute_tx(&mut tx)
            .await?;
        }
        let in_season = |cond: &str| {
            format!("season_id IN (SELECT s.id FROM seasons s WHERE s.series_id = ? AND {cond})")
        };
        // (episode condition, its values after the series id, and the value
        // to set).
        let (cond, values, on): (String, Vec<db::Value>, bool) = match preset {
            Preset::All => ("1 = 1".into(), Vec::new(), true),
            Preset::Future => (
                "(air_date IS NULL OR air_date = '' OR air_date > ?)".into(),
                vec![dates.today.clone().into()],
                true,
            ),
            Preset::Missing => ("has_file = FALSE".into(), Vec::new(), true),
            Preset::Existing => ("has_file = TRUE".into(), Vec::new(), true),
            Preset::Recent => (
                "(air_date IS NULL OR air_date = '' OR air_date >= ?)".into(),
                vec![dates.recent_from.clone().into()],
                true,
            ),
            Preset::Pilot => (
                format!("number = 1 AND {}", in_season("s.number = 1")),
                vec![id.into()],
                true,
            ),
            Preset::FirstSeason => (in_season("s.number = 1"), vec![id.into()], true),
            Preset::LastSeason => (
                in_season(
                    "s.number = (SELECT MAX(m.number) FROM seasons m WHERE m.series_id = s.series_id)",
                ),
                vec![id.into()],
                true,
            ),
            Preset::MonitorSpecials => (in_season("s.number = 0"), vec![id.into()], true),
            Preset::UnmonitorSpecials => (in_season("s.number = 0"), vec![id.into()], false),
            Preset::None => (String::new(), Vec::new(), false),
        };
        if !cond.is_empty() {
            let skip_specials = !preset.specials_only();
            let not_specials = if skip_specials {
                format!(" AND {NOT_SPECIALS}")
            } else {
                String::new()
            };
            let mut query = tx
                .query(&format!(
                    "UPDATE episodes SET monitored = ? WHERE series_id = ? AND {cond}{not_specials}"
                ))
                .bind(on)
                .bind(id);
            for value in values {
                query = query.bind(value);
            }
            if skip_specials {
                query = query.bind(id);
            }
            query.execute_tx(&mut tx).await?;
        }
        // Season flags follow their episodes, for the seasons the preset
        // touched: season 0 for the specials presets, the others otherwise.
        let only_specials = if preset.specials_only() {
            " AND number = 0"
        } else {
            " AND number <> 0"
        };
        tx.query(&format!(
            "UPDATE seasons SET monitored = EXISTS (SELECT 1 FROM episodes e \
             WHERE e.season_id = seasons.id AND e.monitored) WHERE series_id = ?{only_specials}"
        ))
        .bind(id)
        .execute_tx(&mut tx)
        .await?;
        if preset != Preset::None {
            tx.query("UPDATE series SET monitored = TRUE WHERE id = ?")
                .bind(id)
                .execute_tx(&mut tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Sets the flag of season `id` only; its episodes keep theirs.
    pub async fn set_season(&self, id: &str, monitored: bool) -> Result<SeasonFlag> {
        let n = self
            .db
            .query("UPDATE seasons SET monitored = ? WHERE id = ?")
            .bind(monitored)
            .bind(id)
            .execute(&self.db)
            .await?;
        if n == 0 {
            return Err(Error::NotFound);
        }
        let row = self
            .db
            .query("SELECT id, series_id, number, monitored FROM seasons WHERE id = ?")
            .bind(id)
            .fetch_one(&self.db)
            .await?;
        scan_season(&row)
    }

    /// Sets the flag of each of the episodes `ids` (and nothing else) in one
    /// transaction. Fails with [`Error::UnknownEpisodes`], changing nothing,
    /// when an id names no episode.
    pub async fn set_episodes(&self, ids: &[String], monitored: bool) -> Result<Vec<EpisodeFlag>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; ids.len()].join(", ");
        let mut tx = self.db.begin().await?;
        let mut query = tx.query(&format!(
            "{EPISODE_FLAG_SELECT} WHERE e.id IN ({marks}) ORDER BY e.series_id, s.number, e.number"
        ));
        for id in ids {
            query = query.bind(id.as_str());
        }
        let rows = query.fetch_all_tx(&mut tx).await?;
        let mut found = rows.iter().map(scan_episode).collect::<Result<Vec<_>>>()?;
        if found.len() != ids.len() {
            let known: std::collections::HashSet<&str> =
                found.iter().map(|e| e.id.as_str()).collect();
            let unknown = ids
                .iter()
                .filter(|id| !known.contains(id.as_str()))
                .cloned()
                .collect();
            return Err(Error::UnknownEpisodes(unknown));
        }
        let mut query = tx
            .query(&format!(
                "UPDATE episodes SET monitored = ? WHERE id IN ({marks})"
            ))
            .bind(monitored);
        for id in ids {
            query = query.bind(id.as_str());
        }
        query.execute_tx(&mut tx).await?;
        tx.commit().await?;
        for episode in &mut found {
            episode.monitored = monitored;
        }
        Ok(found)
    }
}
