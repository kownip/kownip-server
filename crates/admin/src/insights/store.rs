//! The reads behind the insights: the playback history and daily record, and
//! the catalog, users, libraries and issues they name. Portable SQL; lists of
//! ids are read in batches.

use std::collections::HashMap;

use moss_platform::db::{Db, Error, Value};
use moss_platform::timestamp::Timestamp;
use moss_playback::history::refusals::{self, Refusal};
use moss_playback::history::reports::{self, Report};
use moss_playback::history::{self, Row};

use crate::metricshistory::daily::{self, DayRecord};

/// The most ids one `IN` list carries.
const BATCH: usize = 500;

/// A movie or a show as the lists name it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Title {
    /// `movie` or `series`.
    pub kind: &'static str,
    /// The id.
    pub id: String,
    /// The library that holds it now.
    pub library_id: String,
    /// The title.
    pub title: String,
    /// The year; 0 when unknown.
    pub year: i64,
    /// The genres.
    pub genres: Vec<String>,
    /// The content rating (`PG-13`); empty when unknown.
    pub content_rating: String,
}

/// An episode as the failed starts name it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Episode {
    /// The show's title.
    pub series_title: String,
    /// The season number.
    pub season: i64,
    /// The episode number.
    pub number: i64,
    /// The episode's own title.
    pub title: String,
}

/// What was added in a range.
#[derive(Debug, Clone, Default)]
pub struct Added {
    /// Movies, with when each was added.
    pub movies: Vec<(String, Timestamp)>,
    /// Shows, with when each was added.
    pub series: Vec<(String, Timestamp)>,
    /// When each episode was added.
    pub episodes: Vec<Timestamp>,
    /// When each video file was added, and its size.
    pub files: Vec<(Timestamp, i64)>,
}

/// One reported issue.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Issue {
    /// The id.
    pub id: String,
    /// When it was sent.
    pub created_at: Timestamp,
    /// The error code.
    pub code: String,
    /// The title the server made.
    pub title: String,
    /// The sender's name when it was sent.
    pub reporter: String,
    /// `open` or `resolved`.
    pub status: String,
}

/// The insights' reads.
#[derive(Clone)]
pub struct Store {
    db: Db,
    history: history::Store,
    refusals: refusals::Store,
    reports: reports::Store,
}

impl Store {
    /// A store over the main database.
    pub fn new(db: Db) -> Store {
        Store {
            history: history::Store::new(db.clone()),
            refusals: refusals::Store::new(db.clone()),
            reports: reports::Store::new(db.clone()),
            db,
        }
    }

    /// The history rows for `[from, to)` (see [`history::Store::range`]).
    pub async fn history(
        &self,
        from: Timestamp,
        to: Timestamp,
        user_id: Option<&str>,
    ) -> Result<Vec<Row>, Error> {
        self.history.range(from, to, user_id).await
    }

    /// The refused starts in `[from, to)`, oldest first.
    pub async fn refusals(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Refusal>, Error> {
        self.refusals.range(from, to).await
    }

    /// The player reports that arrived in `[from, to)`, oldest first.
    pub async fn reports(&self, from: Timestamp, to: Timestamp) -> Result<Vec<Report>, Error> {
        self.reports.range(from, to).await
    }

    /// The start of the oldest history row.
    pub async fn history_since(&self) -> Result<Option<Timestamp>, Error> {
        self.history.since().await
    }

    /// The daily record from UTC day `first` through `last`.
    pub async fn days(&self, first: &str, last: &str) -> Result<Vec<DayRecord>, Error> {
        daily::read_days(&self.db, first, last).await
    }

    /// Every user's display name by id.
    pub async fn user_names(&self) -> Result<HashMap<String, String>, Error> {
        let rows = self
            .db
            .query("SELECT id, display_name FROM users")
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|row| Ok((row.get_index(0)?, row.get_index(1)?)))
            .collect()
    }

    /// Whether a user with this id exists.
    pub async fn user_exists(&self, id: &str) -> Result<bool, Error> {
        let rows = self
            .db
            .query("SELECT 1 FROM users WHERE id = ?")
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        Ok(!rows.is_empty())
    }

    /// Every library's id and name, by name.
    pub async fn libraries(&self) -> Result<Vec<(String, String)>, Error> {
        let rows = self
            .db
            .query("SELECT id, name FROM libraries ORDER BY name, id")
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|row| Ok((row.get_index(0)?, row.get_index(1)?)))
            .collect()
    }

    /// The movies of `ids` that exist, by id.
    pub async fn movies(&self, ids: &[String]) -> Result<HashMap<String, Title>, Error> {
        self.titles("movie", "movies", ids).await
    }

    /// The shows of `ids` that exist, by id.
    pub async fn series(&self, ids: &[String]) -> Result<HashMap<String, Title>, Error> {
        self.titles("series", "series", ids).await
    }

    async fn titles(
        &self,
        kind: &'static str,
        table: &str,
        ids: &[String],
    ) -> Result<HashMap<String, Title>, Error> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(BATCH) {
            let sql = format!(
                "SELECT id, title, year, genres, content_rating, library_id FROM {table} WHERE id IN ({})",
                placeholders(chunk.len())
            );
            let rows = bind_all(self.db.query(&sql), chunk)
                .fetch_all(&self.db)
                .await?;
            for row in &rows {
                let genres: Option<String> = row.get_index(3)?;
                let title = Title {
                    kind,
                    id: row.get_index(0)?,
                    title: row.get_index(1)?,
                    year: row.get_index::<Option<i64>>(2)?.unwrap_or(0),
                    genres: genres
                        .and_then(|text| serde_json::from_str(&text).ok())
                        .unwrap_or_default(),
                    content_rating: row.get_index::<Option<String>>(4)?.unwrap_or_default(),
                    library_id: row.get_index(5)?,
                };
                out.insert(title.id.clone(), title);
            }
        }
        Ok(out)
    }

    /// The episodes of `ids` that exist, by id.
    pub async fn episodes(&self, ids: &[String]) -> Result<HashMap<String, Episode>, Error> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(BATCH) {
            let sql = format!(
                "SELECT e.id, sr.title, s.number, e.number, e.title FROM episodes e \
                 JOIN seasons s ON s.id = e.season_id \
                 JOIN series sr ON sr.id = e.series_id \
                 WHERE e.id IN ({})",
                placeholders(chunk.len())
            );
            let rows = bind_all(self.db.query(&sql), chunk)
                .fetch_all(&self.db)
                .await?;
            for row in &rows {
                out.insert(
                    row.get_index(0)?,
                    Episode {
                        series_title: row.get_index(1)?,
                        season: row.get_index(2)?,
                        number: row.get_index(3)?,
                        title: row.get_index(4)?,
                    },
                );
            }
        }
        Ok(out)
    }

    /// The movies, shows, episodes and files added in `[from, to)`, in
    /// `library_id` when given.
    pub async fn added(
        &self,
        from: Timestamp,
        to: Timestamp,
        library_id: Option<&str>,
    ) -> Result<Added, Error> {
        let library = |column: &str| match library_id {
            Some(_) => format!(" AND {column} = ?"),
            None => String::new(),
        };
        let read = |sql: String| {
            let mut query = self.db.query(&sql).bind(from.0).bind(to.0);
            if let Some(id) = library_id {
                query = query.bind(id);
            }
            query
        };
        let titles =
            |rows: Vec<moss_platform::db::Row>| -> Result<Vec<(String, Timestamp)>, Error> {
                rows.iter()
                    .map(|row| Ok((row.get_index(0)?, Timestamp(row.get_index(1)?))))
                    .collect()
            };
        let movies = read(format!(
            "SELECT id, added_at FROM movies WHERE added_at >= ? AND added_at < ?{}",
            library("library_id")
        ))
        .fetch_all(&self.db)
        .await?;
        let series = read(format!(
            "SELECT id, added_at FROM series WHERE added_at >= ? AND added_at < ?{}",
            library("library_id")
        ))
        .fetch_all(&self.db)
        .await?;
        let episodes = read(format!(
            "SELECT e.added_at FROM episodes e JOIN series s ON s.id = e.series_id \
             WHERE e.added_at >= ? AND e.added_at < ?{}",
            library("s.library_id")
        ))
        .fetch_all(&self.db)
        .await?;
        let files = read(format!(
            "SELECT added_at, size FROM video_files WHERE added_at >= ? AND added_at < ?{}",
            library("library_id")
        ))
        .fetch_all(&self.db)
        .await?;
        Ok(Added {
            movies: titles(movies)?,
            series: titles(series)?,
            episodes: episodes
                .iter()
                .map(|row| Ok(Timestamp(row.get_index(0)?)))
                .collect::<Result<_, Error>>()?,
            files: files
                .iter()
                .map(|row| Ok((Timestamp(row.get_index(0)?), row.get_index(1)?)))
                .collect::<Result<_, Error>>()?,
        })
    }

    /// How many movies and shows each library holds.
    pub async fn title_counts(&self) -> Result<HashMap<String, i64>, Error> {
        let mut out: HashMap<String, i64> = HashMap::new();
        for table in ["movies", "series"] {
            let rows = self
                .db
                .query(&format!(
                    "SELECT library_id, COUNT(*) FROM {table} GROUP BY library_id"
                ))
                .fetch_all(&self.db)
                .await?;
            for row in &rows {
                *out.entry(row.get_index(0)?).or_default() += row.get_index::<i64>(1)?;
            }
        }
        Ok(out)
    }

    /// How many movies and shows (in `library_id` when given) have no history
    /// row (of `user_id` when given).
    pub async fn never_started(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
    ) -> Result<i64, Error> {
        let mut total = 0;
        for (table, link) in NOT_STARTED {
            let sql = format!(
                "SELECT COUNT(*) FROM {table} t WHERE {}",
                not_started_where(link, library_id, user_id)
            );
            let row = bind_filters(self.db.query(&sql), library_id, user_id)
                .fetch_one(&self.db)
                .await?;
            total += row.get_index::<i64>(0)?;
        }
        Ok(total)
    }

    /// The `limit` newest movies and shows (in `library_id` when given) with
    /// no history row (of `user_id` when given), newest first, with when each
    /// was added.
    pub async fn unplayed(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<(Title, Timestamp)>, Error> {
        let mut out = Vec::new();
        for ((table, link), kind) in NOT_STARTED.iter().zip(["movie", "series"]) {
            let sql = format!(
                "SELECT t.id, t.title, t.year, t.added_at, t.library_id FROM {table} t WHERE {} \
                 ORDER BY t.added_at DESC, t.id LIMIT ?",
                not_started_where(link, library_id, user_id)
            );
            let rows = bind_filters(self.db.query(&sql), library_id, user_id)
                .bind(limit)
                .fetch_all(&self.db)
                .await?;
            for row in &rows {
                out.push((
                    Title {
                        kind,
                        id: row.get_index(0)?,
                        title: row.get_index(1)?,
                        year: row.get_index::<Option<i64>>(2)?.unwrap_or(0),
                        genres: Vec::new(),
                        content_rating: String::new(),
                        library_id: row.get_index(4)?,
                    },
                    Timestamp(row.get_index(3)?),
                ));
            }
        }
        out.sort_by(|(a, at), (b, bt)| bt.cmp(at).then_with(|| a.id.cmp(&b.id)));
        out.truncate(usize::try_from(limit).unwrap_or(0));
        Ok(out)
    }

    /// The issues reported in `[from, to)` (by `user_id` when given), newest
    /// first.
    pub async fn issues(
        &self,
        from: Timestamp,
        to: Timestamp,
        user_id: Option<&str>,
    ) -> Result<Vec<Issue>, Error> {
        let mut sql = "SELECT id, created_at, code, title, reporter_name, status FROM issues \
                       WHERE created_at >= ? AND created_at < ?"
            .to_string();
        if user_id.is_some() {
            sql.push_str(" AND reporter_id = ?");
        }
        sql.push_str(" ORDER BY created_at DESC, id DESC");
        let mut query = self.db.query(&sql).bind(from.0).bind(to.0);
        if let Some(id) = user_id {
            query = query.bind(id);
        }
        let rows = query.fetch_all(&self.db).await?;
        rows.iter()
            .map(|row| {
                Ok(Issue {
                    id: row.get_index(0)?,
                    created_at: Timestamp(row.get_index(1)?),
                    code: row.get_index(2)?,
                    title: row.get_index(3)?,
                    reporter: row.get_index(4)?,
                    status: row.get_index(5)?,
                })
            })
            .collect()
    }
}

/// The title tables and how a history row points at their rows.
const NOT_STARTED: [(&str, &str); 2] = [
    ("movies", "h.owner_kind = 'movie' AND h.owner_id = t.id"),
    ("series", "h.series_id = t.id"),
];

/// The `WHERE` of a title with no history row; binds the library, then the
/// user (see [`bind_filters`]).
fn not_started_where(link: &str, library_id: Option<&str>, user_id: Option<&str>) -> String {
    let mut sql = String::new();
    if library_id.is_some() {
        sql.push_str("t.library_id = ? AND ");
    }
    sql.push_str(&format!(
        "NOT EXISTS (SELECT 1 FROM playback_history h WHERE {link}"
    ));
    if user_id.is_some() {
        sql.push_str(" AND h.user_id = ?");
    }
    sql.push(')');
    sql
}

fn bind_filters(
    mut query: moss_platform::db::Query,
    library_id: Option<&str>,
    user_id: Option<&str>,
) -> moss_platform::db::Query {
    if let Some(id) = library_id {
        query = query.bind(id);
    }
    if let Some(id) = user_id {
        query = query.bind(id);
    }
    query
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

fn bind_all(mut query: moss_platform::db::Query, ids: &[String]) -> moss_platform::db::Query {
    for id in ids {
        query = query.bind(Value::Text(id.clone()));
    }
    query
}
