//! What a task or a job works on, in words: the queue names a task by its
//! kind and a key that holds ids, and the Activity page shows the title, the
//! season, the file or the library behind it.

use std::collections::{BTreeMap, BTreeSet};

use moss_acquisition::titles::title_subject;
use moss_metadata::segments::{community, tasks as segments};
use moss_platform::db::{Db, Error, Row};

use super::JobFuture;

/// The row a task's key names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum SubjectRef {
    /// A library.
    Library(String),
    /// A movie.
    Movie(String),
    /// A series.
    Series(String),
    /// A season of a series.
    Season(String),
    /// A video file.
    File(String),
    /// A title's stored provider record.
    Title(String),
}

impl SubjectRef {
    /// What the task of `kind` with `key` works on; `None` when the key names
    /// no row (upkeep, a search: its job has the subject).
    pub fn of_task(kind: &str, key: &str) -> Option<SubjectRef> {
        let before = |mark: char| key.split(mark).next().unwrap_or(key).to_string();
        let after = |mark: char| key.split_once(mark).map(|(_, id)| id.to_string());
        match kind {
            moss_scan::KIND_WALK | segments::KIND_PLAN => {
                Some(SubjectRef::Library(key.to_string()))
            }
            moss_scan::KIND_PROBE | moss_scan::KIND_REREAD => Some(SubjectRef::File(before('@'))),
            moss_metadata::KIND_MOVIE | moss_metadata::KIND_MOVIE_DETAILS => {
                Some(SubjectRef::Movie(key.to_string()))
            }
            moss_metadata::KIND_SERIES | moss_metadata::KIND_SERIES_DETAILS => {
                Some(SubjectRef::Series(key.to_string()))
            }
            moss_metadata::KIND_TITLE_ART => Some(SubjectRef::Title(key.to_string())),
            segments::KIND_EXTRACT | segments::KIND_EXTRACT_NOW => {
                Some(SubjectRef::File(before(':')))
            }
            segments::KIND_COMPARE => Some(SubjectRef::Season(key.to_string())),
            segments::KIND_COMPARE_MOVIE | moss_acquisition::usenet_health::KIND_CHECK => {
                Some(SubjectRef::File(key.to_string()))
            }
            segments::KIND_PLAN_NOW => target(key),
            community::KIND_LOOKUP => after(':').map(SubjectRef::File),
            _ => None,
        }
    }

    /// What the job of `kind` with `key` runs on, when its key names a row.
    pub fn of_job(kind: &str, key: &str) -> Option<SubjectRef> {
        match kind {
            moss_scan::JOB_KIND | segments::JOB_KIND => Some(SubjectRef::Library(key.to_string())),
            // A check for changes at a provider is keyed `changes:<provider>`.
            moss_metadata::JOB_KIND if !key.contains(':') => {
                Some(SubjectRef::Library(key.to_string()))
            }
            segments::JOB_KIND_NOW => target(key),
            _ => None,
        }
    }
}

/// The target of a "detect now" key (`series:<id>`, `season:<id>`, …).
fn target(key: &str) -> Option<SubjectRef> {
    let (kind, id) = key.split_once(':')?;
    let id = id.to_string();
    match kind {
        "series" => Some(SubjectRef::Series(id)),
        "season" => Some(SubjectRef::Season(id)),
        "movie" => Some(SubjectRef::Movie(id)),
        "file" => Some(SubjectRef::File(id)),
        _ => None,
    }
}

/// Names the rows that tasks and jobs work on.
pub trait Subjects: Send + Sync {
    /// The words for each ref whose row still exists.
    fn names<'a>(
        &'a self,
        refs: &'a BTreeSet<SubjectRef>,
    ) -> JobFuture<'a, Result<BTreeMap<SubjectRef, String>, Error>>;
}

/// [`Subjects`] from the catalog's tables. One query for each kind of row: the
/// queue asks for the running tasks and the next few, so the lists are short.
pub struct CatalogSubjects {
    db: Db,
}

impl CatalogSubjects {
    /// A reader over `db`.
    pub fn new(db: Db) -> CatalogSubjects {
        CatalogSubjects { db }
    }

    /// The rows of `sql` with `ids` in place of `{ids}`; none for no ids.
    async fn rows(&self, sql: &str, ids: Vec<&str>) -> Result<Vec<Row>, Error> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let list = vec!["?"; ids.len()].join(", ");
        let mut query = self.db.query(&sql.replace("{ids}", &list));
        for id in ids {
            query = query.bind(id);
        }
        query.fetch_all(&self.db).await
    }

    async fn read(
        &self,
        refs: &BTreeSet<SubjectRef>,
    ) -> Result<BTreeMap<SubjectRef, String>, Error> {
        let ids = |pick: fn(&SubjectRef) -> Option<&String>| -> Vec<&str> {
            refs.iter().filter_map(pick).map(String::as_str).collect()
        };
        let mut out = BTreeMap::new();

        let libraries = ids(|r| match r {
            SubjectRef::Library(id) => Some(id),
            _ => None,
        });
        let sql = "SELECT id, name FROM libraries WHERE id IN ({ids})";
        for row in self.rows(sql, libraries).await? {
            out.insert(SubjectRef::Library(row.get_index(0)?), row.get_index(1)?);
        }

        let movies = ids(|r| match r {
            SubjectRef::Movie(id) => Some(id),
            _ => None,
        });
        let sql = "SELECT id, title, year FROM movies WHERE id IN ({ids})";
        for row in self.rows(sql, movies).await? {
            let name = title_subject(&row.get_index::<String>(1)?, row.get_index(2)?, true);
            out.insert(SubjectRef::Movie(row.get_index(0)?), name);
        }

        let series = ids(|r| match r {
            SubjectRef::Series(id) => Some(id),
            _ => None,
        });
        let sql = "SELECT id, title FROM series WHERE id IN ({ids})";
        for row in self.rows(sql, series).await? {
            out.insert(SubjectRef::Series(row.get_index(0)?), row.get_index(1)?);
        }

        let seasons = ids(|r| match r {
            SubjectRef::Season(id) => Some(id),
            _ => None,
        });
        let sql = "SELECT se.id, s.title, se.number FROM seasons se \
                   JOIN series s ON s.id = se.series_id WHERE se.id IN ({ids})";
        for row in self.rows(sql, seasons).await? {
            let series: String = row.get_index(1)?;
            let name = match row.get_index::<i64>(2)? {
                0 => format!("{series} · Specials"),
                number => format!("{series} · Season {number}"),
            };
            out.insert(SubjectRef::Season(row.get_index(0)?), name);
        }

        let titles = ids(|r| match r {
            SubjectRef::Title(id) => Some(id),
            _ => None,
        });
        let sql = "SELECT id, title, year, kind FROM titles_metadata WHERE id IN ({ids})";
        for row in self.rows(sql, titles).await? {
            let film = row.get_index::<String>(3)? == moss_catalog::TITLE_MOVIE;
            let name = title_subject(&row.get_index::<String>(1)?, row.get_index(2)?, film);
            out.insert(SubjectRef::Title(row.get_index(0)?), name);
        }

        let files = ids(|r| match r {
            SubjectRef::File(id) => Some(id),
            _ => None,
        });
        let sql = "SELECT f.id, f.rel_path, m.title, m.year, s.title, se.number, e.number \
                   FROM video_files f \
                   LEFT JOIN movies m ON f.owner_kind = 'movie' AND m.id = f.owner_id \
                   LEFT JOIN episodes e ON f.owner_kind = 'episode' AND e.id = f.owner_id \
                   LEFT JOIN seasons se ON se.id = e.season_id \
                   LEFT JOIN series s ON s.id = e.series_id \
                   WHERE f.id IN ({ids})";
        for row in self.rows(sql, files).await? {
            let movie: Option<String> = row.get_index(2)?;
            let series: Option<String> = row.get_index(4)?;
            let name = match (movie, series) {
                (Some(movie), _) => title_subject(&movie, row.get_index(3)?, true),
                (None, Some(series)) => format!(
                    "{series} · S{:02}E{:02}",
                    row.get_index::<i64>(5)?,
                    row.get_index::<i64>(6)?
                ),
                // A file whose title is gone keeps its own name.
                (None, None) => {
                    let path: String = row.get_index(1)?;
                    path.rsplit('/').next().unwrap_or(&path).to_string()
                }
            };
            out.insert(SubjectRef::File(row.get_index(0)?), name);
        }
        Ok(out)
    }
}

impl Subjects for CatalogSubjects {
    fn names<'a>(
        &'a self,
        refs: &'a BTreeSet<SubjectRef>,
    ) -> JobFuture<'a, Result<BTreeMap<SubjectRef, String>, Error>> {
        Box::pin(self.read(refs))
    }
}
