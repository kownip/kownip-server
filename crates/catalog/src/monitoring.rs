//! The monitored flags the catalog sets on its own: a new season follows its
//! series' `monitor_new_seasons`, a new episode follows its season, and an
//! open request monitors what it asks for once the rows it names exist.
//!
//! A request may carry options (`requests.options`, see
//! `acquisition::requests::TitleOptions`). Its title settings (tags, series
//! type, new-season monitoring, minimum availability) are written once, when
//! the title row is first found, and the request is marked `applied`. Its
//! quality profile (`requests.profile_id`) is written then too, onto a title
//! that has no profile of its own: the title is then searched and upgraded in
//! the profile it was asked for. A title's own profile is an administrator's
//! choice, which a request does not change. Its
//! `monitor` value picks the episodes inside the request's season with the
//! rule of the series preset of the same name (`first` is `first_season`,
//! `latest` is `last_season`): the request's season limits what the preset
//! monitors.

use super::tables::TitleTable;
use super::*;
use moss_platform::db::Tx;

/// The request states whose title should be monitored: approved and not
/// closed. `available` is in because the import that makes a request
/// available is what brings its rows, by a scan that runs after it. The
/// values are `acquisition::requests::state`.
pub const OPEN_REQUEST_STATES: &[&str] = &["wanted", "grabbed", "available"];

/// What one request asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    /// `movie` or `episode` (the request kinds).
    pub kind: String,
    /// The season, for episodes.
    pub season: Option<i64>,
    /// The episode numbers; empty is the whole season.
    pub episodes: Vec<i64>,
    /// The request id; empty for a request that is not stored.
    pub request_id: String,
    /// The request's quality profile; empty for none.
    pub profile_id: String,
    /// The options the request carries.
    pub settings: RequestSettings,
}

/// The part of a request's options the catalog applies to the title. Read
/// from the `requests.options` JSON; other keys are ignored.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct RequestSettings {
    /// Tags added to the title's tags.
    pub tags: Vec<String>,
    /// `all`, `future`, `missing`, `existing`, `first`, `latest` or `none`;
    /// `None` monitors what the request asks for (as `all`).
    pub monitor: Option<String>,
    /// The series' `monitor_new_seasons`, when the request names one.
    pub monitor_new_seasons: Option<String>,
    /// The `monitor_new_seasons` of a series the request adds, when it names
    /// none: `all` for every season, `none` for some.
    pub new_seasons_default: Option<String>,
    /// For a request of some seasons of a series that was in no library:
    /// the seasons the guide listed then. One it does not ask for was not
    /// picked, so it is not a new season.
    pub listed_seasons: Vec<i64>,
    /// The series' `series_type`.
    pub series_type: Option<String>,
    /// The film's `minimum_availability`.
    pub minimum_availability: Option<String>,
    /// Whether the title settings were written already.
    pub applied: bool,
}

impl RequestSettings {
    /// The settings in a stored options value (`None` or bad JSON: none).
    pub fn parse(options: Option<&str>) -> RequestSettings {
        options
            .filter(|o| !o.is_empty())
            .and_then(|o| serde_json::from_str(o).ok())
            .unwrap_or_default()
    }

    /// Whether there are title settings to write.
    fn has_title_settings(&self) -> bool {
        !self.tags.is_empty()
            || self.monitor_new_seasons.is_some()
            || self.new_seasons_default.is_some()
            || self.series_type.is_some()
            || self.minimum_availability.is_some()
    }
}

/// Today in UTC as `YYYY-MM-DD`.
pub(crate) fn today() -> String {
    Timestamp::now().rfc3339().chars().take(10).collect()
}

/// Whether the `monitor` value of a request monitors a new episode of season
/// `season` airing on `air_date` (it has no file yet), where `last` is the
/// series' highest season number.
fn preset_takes(monitor: Option<&str>, season: i64, air_date: &str, last: i64) -> bool {
    match monitor.unwrap_or("all") {
        "all" | "missing" => true,
        "future" => air_date.is_empty() || air_date > today().as_str(),
        "first" => season == 1,
        "latest" => season == last,
        _ => false, // existing, none
    }
}

impl Store {
    /// Monitors what a request for `metadata_id` in `library_id` asks for,
    /// when its rows are in that library: the film, or the series, the season
    /// and the asked episodes (all of them when none is named). Only turns
    /// flags on. Returns whether a title row was found.
    pub async fn monitor_wanted(
        &self,
        metadata_id: &str,
        library_id: &str,
        wanted: &Wanted,
    ) -> Result<bool> {
        let mut tx = self.db.begin().await?;
        let found = monitor_wanted_tx(&mut tx, metadata_id, library_id, wanted).await?;
        if found {
            // A library's list also holds its monitored titles.
            self.touch_library(&mut tx, library_id).await?;
        }
        tx.commit().await?;
        Ok(found)
    }

    /// The flag a new season row gets. Specials (season 0) are never
    /// monitored on their own, and no season of an unmonitored series is.
    /// An open request that asks for the whole season monitors it. One that
    /// listed it and did not ask for it holds it back
    /// ([`RequestSettings::listed_seasons`]). Otherwise it is monitored when
    /// its series monitors new seasons (`monitor_new_seasons = all`) and the
    /// season is new: it has no air date or airs on or after the day the
    /// series was added. So the first guide fill of a series, which adds
    /// seasons that aired before, does not monitor them.
    pub(crate) async fn new_season_flag(&self, season: &Season) -> Result<bool> {
        if season.number == 0 {
            return Ok(false);
        }
        let row = self
            .db
            .query(
                "SELECT monitored, monitor_new_seasons, added_at, metadata_id, library_id \
                 FROM series WHERE id = ?",
            )
            .bind(season.series_id.clone())
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let monitored: bool = row.get("monitored")?;
        if !monitored {
            return Ok(false);
        }
        let metadata_id: Option<String> = row.get("metadata_id")?;
        if let Some(metadata_id) = metadata_id.filter(|m| !m.is_empty()) {
            let library_id: String = row.get("library_id")?;
            let mut tx = self.db.begin().await?;
            let requests = open_requests_tx(&mut tx, &metadata_id, &library_id).await?;
            tx.commit().await?;
            let asks = |w: &Wanted| {
                w.kind != "movie"
                    && w.season == Some(season.number)
                    && w.episodes.is_empty()
                    && matches!(w.settings.monitor.as_deref(), None | Some("all"))
            };
            if requests.iter().any(asks) {
                return Ok(true);
            }
            if requests
                .iter()
                .any(|w| w.settings.listed_seasons.contains(&season.number))
            {
                return Ok(false);
            }
        }
        let new_seasons: String = row.get("monitor_new_seasons")?;
        if new_seasons != "all" {
            return Ok(false);
        }
        let added = Timestamp(row.get::<i64>("added_at")?).rfc3339();
        let added_day = added.get(..10).unwrap_or_default();
        Ok(season.air_date.is_empty() || season.air_date.as_str() >= added_day)
    }
}

/// The flag a new episode of `season_id` numbered `number`, airing on
/// `air_date`, gets. An open request for the series that asks for the whole
/// season or lists the episode monitors it, with the series and the season.
/// An open request that lists other episodes of the season holds back an
/// unlisted episode that aired before the series was added (the first guide
/// fill, as in [`Store::new_season_flag`]). Otherwise the episode takes its
/// season's flag, so a stale request never overrides an administrator for
/// new airings.
pub(crate) async fn new_episode_flag_tx(
    tx: &mut Tx,
    season_id: &str,
    number: i64,
    air_date: &str,
) -> Result<bool> {
    let row = tx
        .query(
            "SELECT se.monitored, se.number, s.id AS series_id, s.metadata_id, s.library_id, \
             s.added_at \
             FROM seasons se JOIN series s ON s.id = se.series_id WHERE se.id = ?",
        )
        .bind(season_id.to_string())
        .fetch_optional_tx(tx)
        .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let inherited: bool = row.get("monitored")?;
    let season_number: i64 = row.get("number")?;
    let metadata_id: Option<String> = row.get("metadata_id")?;
    let Some(metadata_id) = metadata_id.filter(|m| !m.is_empty()) else {
        return Ok(inherited);
    };
    let library_id: String = row.get("library_id")?;
    let asked: Vec<Wanted> = open_requests_tx(tx, &metadata_id, &library_id)
        .await?
        .into_iter()
        .filter(|w| w.kind != "movie" && w.season == Some(season_number))
        .collect();
    if asked.is_empty() {
        return Ok(inherited);
    }
    let last = if asked
        .iter()
        .any(|w| w.settings.monitor.as_deref() == Some("latest"))
    {
        let series_id: String = row.get("series_id")?;
        max_season_tx(tx, &series_id).await?.max(season_number)
    } else {
        season_number
    };
    // An episode the request names (or the whole season) that its monitor
    // value takes; a request whose value takes nothing in the season holds
    // the episode back like an unlisted one.
    let on = asked.iter().any(|w| {
        (w.episodes.is_empty() || w.episodes.contains(&number))
            && preset_takes(w.settings.monitor.as_deref(), season_number, air_date, last)
    });
    let refused = asked.iter().all(|w| {
        (w.episodes.is_empty() || w.episodes.contains(&number))
            && !preset_takes(w.settings.monitor.as_deref(), season_number, air_date, last)
    });
    if refused {
        return Ok(false);
    }
    if !on {
        let added = Timestamp(row.get::<i64>("added_at")?).rfc3339();
        let added_day = added.get(..10).unwrap_or_default();
        let old = !air_date.is_empty() && air_date < added_day;
        return Ok(inherited && !old);
    }
    let series_id: String = row.get("series_id")?;
    tx.query("UPDATE series SET monitored = TRUE WHERE id = ?")
        .bind(series_id)
        .execute_tx(tx)
        .await?;
    tx.query("UPDATE seasons SET monitored = TRUE WHERE id = ?")
        .bind(season_id.to_string())
        .execute_tx(tx)
        .await?;
    Ok(true)
}

/// Applies every open request for the title row `id` of `table` (`movies`
/// or `series`), once it is linked to its provider row.
pub(crate) async fn monitor_requested_tx(tx: &mut Tx, table: TitleTable, id: &str) -> Result<()> {
    let row = tx
        .query(&format!(
            "SELECT metadata_id, library_id FROM {} WHERE id = ?",
            table.as_sql()
        ))
        .bind(id.to_string())
        .fetch_optional_tx(tx)
        .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let metadata_id: Option<String> = row.get("metadata_id")?;
    let Some(metadata_id) = metadata_id.filter(|m| !m.is_empty()) else {
        return Ok(());
    };
    let library_id: String = row.get("library_id")?;
    let movie = table == TitleTable::Movies;
    for wanted in open_requests_tx(tx, &metadata_id, &library_id).await? {
        if (wanted.kind == "movie") == movie {
            monitor_wanted_tx(tx, &metadata_id, &library_id, &wanted).await?;
        }
    }
    Ok(())
}

/// The open requests for `metadata_id` in `library_id`.
async fn open_requests_tx(tx: &mut Tx, metadata_id: &str, library_id: &str) -> Result<Vec<Wanted>> {
    let states = vec!["?"; OPEN_REQUEST_STATES.len()].join(", ");
    let mut query = tx
        .query(&format!(
            "SELECT id, kind, season, episodes, options, profile_id FROM requests \
             WHERE metadata_id = ? AND library_id = ? AND state IN ({states})"
        ))
        .bind(metadata_id.to_string())
        .bind(library_id.to_string());
    for state in OPEN_REQUEST_STATES {
        query = query.bind(*state);
    }
    let rows = query.fetch_all_tx(tx).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let episodes: Option<String> = row.get("episodes")?;
        let options: Option<String> = row.get("options")?;
        out.push(Wanted {
            kind: row.get("kind")?,
            season: row.get("season")?,
            episodes: episodes
                .filter(|e| !e.is_empty())
                .and_then(|e| serde_json::from_str(&e).ok())
                .unwrap_or_default(),
            request_id: row.get("id")?,
            profile_id: row.get("profile_id")?,
            settings: RequestSettings::parse(options.as_deref()),
        });
    }
    Ok(out)
}

/// The highest season number of series `series_id` (0 when it has none).
async fn max_season_tx(tx: &mut Tx, series_id: &str) -> Result<i64> {
    let row = tx
        .query("SELECT MAX(number) AS n FROM seasons WHERE series_id = ?")
        .bind(series_id.to_string())
        .fetch_optional_tx(tx)
        .await?;
    Ok(match row {
        Some(row) => row.get::<Option<i64>>("n")?.unwrap_or(0),
        None => 0,
    })
}

/// Adds `tags` to the title row `id` of `title_kind` (`movie` or
/// `series`); tags it has keep their `added_at`.
async fn add_tags_tx(tx: &mut Tx, title_kind: &str, id: &str, tags: &[String]) -> Result<()> {
    let now = Timestamp::now().0;
    for tag in tags {
        let have = tx
            .query("SELECT tag FROM title_tags WHERE title_kind = ? AND title_id = ? AND tag = ?")
            .bind(title_kind)
            .bind(id.to_string())
            .bind(tag.clone())
            .fetch_optional_tx(tx)
            .await?;
        if have.is_none() {
            tx.query(
                "INSERT INTO title_tags (title_kind, title_id, tag, added_at) VALUES (?, ?, ?, ?)",
            )
            .bind(title_kind)
            .bind(id.to_string())
            .bind(tag.clone())
            .bind(now)
            .execute_tx(tx)
            .await?;
        }
    }
    Ok(())
}

/// Gives the title row `id` of `table` the quality profile `profile_id`
/// when it has none of its own (an empty `profile_id` writes nothing).
async fn set_profile_tx(tx: &mut Tx, table: TitleTable, id: &str, profile_id: &str) -> Result<()> {
    if profile_id.is_empty() {
        return Ok(());
    }
    tx.query(&format!(
        "UPDATE {} SET profile_id = ? WHERE id = ? AND (profile_id IS NULL OR profile_id = '')",
        table.as_sql()
    ))
    .bind(profile_id.to_string())
    .bind(id.to_string())
    .execute_tx(tx)
    .await?;
    Ok(())
}

/// Marks the options of request `id` applied, so its title settings are
/// written once.
async fn mark_applied_tx(tx: &mut Tx, id: &str) -> Result<()> {
    if id.is_empty() {
        return Ok(());
    }
    let row = tx
        .query("SELECT options FROM requests WHERE id = ?")
        .bind(id.to_string())
        .fetch_optional_tx(tx)
        .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let options: Option<String> = row.get("options")?;
    let mut value: serde_json::Value = options
        .as_deref()
        .and_then(|o| serde_json::from_str(o).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(map) = value.as_object_mut() {
        map.insert("applied".into(), serde_json::Value::Bool(true));
    }
    let owner = tx
        .query("UPDATE requests SET options = ? WHERE id = ? RETURNING user_id")
        .bind(value.to_string())
        .bind(id.to_string())
        .fetch_optional_tx(tx)
        .await?;
    if let Some(owner) = owner {
        let user_id: String = owner.get("user_id")?;
        tx.announce(moss_platform::changes::Change::request(id, user_id));
    }
    Ok(())
}

async fn monitor_wanted_tx(
    tx: &mut Tx,
    metadata_id: &str,
    library_id: &str,
    wanted: &Wanted,
) -> Result<bool> {
    let settings = &wanted.settings;
    let write_settings =
        !settings.applied && (settings.has_title_settings() || !wanted.profile_id.is_empty());
    if wanted.kind == "movie" {
        let n = tx
            .query("UPDATE movies SET monitored = TRUE WHERE metadata_id = ? AND library_id = ?")
            .bind(metadata_id.to_string())
            .bind(library_id.to_string())
            .execute_tx(tx)
            .await?;
        if n > 0 && write_settings {
            let rows = tx
                .query("SELECT id FROM movies WHERE metadata_id = ? AND library_id = ?")
                .bind(metadata_id.to_string())
                .bind(library_id.to_string())
                .fetch_all_tx(tx)
                .await?;
            for row in &rows {
                let id: String = row.get("id")?;
                if let Some(min) = &settings.minimum_availability {
                    tx.query("UPDATE movies SET minimum_availability = ? WHERE id = ?")
                        .bind(min.clone())
                        .bind(id.clone())
                        .execute_tx(tx)
                        .await?;
                }
                add_tags_tx(tx, TITLE_MOVIE, &id, &settings.tags).await?;
                set_profile_tx(tx, TitleTable::Movies, &id, &wanted.profile_id).await?;
            }
            mark_applied_tx(tx, &wanted.request_id).await?;
        }
        return Ok(n > 0);
    }
    let rows = tx
        .query("SELECT id FROM series WHERE metadata_id = ? AND library_id = ?")
        .bind(metadata_id.to_string())
        .bind(library_id.to_string())
        .fetch_all_tx(tx)
        .await?;
    if !rows.is_empty() && write_settings {
        for row in &rows {
            let series_id: String = row.get("id")?;
            // The default is for a series the request just added: nothing
            // monitored it yet and it has no season. It never changes one
            // that a library had.
            let fresh = tx
                .query(
                    "SELECT id FROM series s WHERE s.id = ? AND s.monitored = FALSE AND NOT EXISTS \
                     (SELECT 1 FROM seasons n WHERE n.series_id = s.id)",
                )
                .bind(series_id.clone())
                .fetch_optional_tx(tx)
                .await?
                .is_some();
            if let Some(kind) = &settings.series_type {
                tx.query("UPDATE series SET series_type = ? WHERE id = ?")
                    .bind(kind.clone())
                    .bind(series_id.clone())
                    .execute_tx(tx)
                    .await?;
            }
            let default = settings.new_seasons_default.as_ref().filter(|_| fresh);
            if let Some(new_seasons) = settings.monitor_new_seasons.as_ref().or(default) {
                tx.query("UPDATE series SET monitor_new_seasons = ? WHERE id = ?")
                    .bind(new_seasons.clone())
                    .bind(series_id.clone())
                    .execute_tx(tx)
                    .await?;
            }
            add_tags_tx(tx, TITLE_SERIES, &series_id, &settings.tags).await?;
            set_profile_tx(tx, TitleTable::Series, &series_id, &wanted.profile_id).await?;
        }
        mark_applied_tx(tx, &wanted.request_id).await?;
    }
    let Some(season) = wanted.season else {
        return Ok(false);
    };
    let monitor = settings.monitor.as_deref().unwrap_or("all");
    if monitor == "none" {
        return Ok(!rows.is_empty());
    }
    let today = today();
    for row in &rows {
        let series_id: String = row.get("id")?;
        // The preset's rule inside the request's season: a season rule that
        // leaves the season out monitors nothing in it.
        let (cond, value): (&str, Option<String>) = match monitor {
            "future" => (
                " AND (air_date IS NULL OR air_date = '' OR air_date > ?)",
                Some(today.clone()),
            ),
            "missing" => (" AND has_file = FALSE", None),
            "existing" => (" AND has_file = TRUE", None),
            "first" if season != 1 => continue,
            "latest" if season != max_season_tx(tx, &series_id).await? => continue,
            _ => ("", None), // all, first, latest
        };
        tx.query("UPDATE series SET monitored = TRUE WHERE id = ?")
            .bind(series_id.clone())
            .execute_tx(tx)
            .await?;
        tx.query("UPDATE seasons SET monitored = TRUE WHERE series_id = ? AND number = ?")
            .bind(series_id.clone())
            .bind(season)
            .execute_tx(tx)
            .await?;
        let numbers = if wanted.episodes.is_empty() {
            String::new()
        } else {
            format!(
                " AND number IN ({})",
                vec!["?"; wanted.episodes.len()].join(", ")
            )
        };
        let mut query = tx
            .query(&format!(
                "UPDATE episodes SET monitored = TRUE WHERE season_id IN \
                 (SELECT id FROM seasons WHERE series_id = ? AND number = ?){numbers}{cond}"
            ))
            .bind(series_id)
            .bind(season);
        for n in &wanted.episodes {
            query = query.bind(*n);
        }
        if let Some(value) = value {
            query = query.bind(value);
        }
        query.execute_tx(tx).await?;
    }
    Ok(!rows.is_empty())
}
