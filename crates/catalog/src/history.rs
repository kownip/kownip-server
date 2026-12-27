//! Title history: what happened to a film or a series (design:
//! docs/title-management.md, section 1). One function writes each event.
//!
//! A write never fails the action it records: an error is logged and the
//! action goes on. The writers run outside any transaction (on Postgres a
//! failed statement would abort it).
//!
//! A grab names its title by provider ids in its target JSON (see
//! `acquisition::import::Target`); [`targets`] finds the library rows. A grab
//! whose title is not in its library writes no history.

use serde_json::{json, Value as Json};

use super::tables::TitleTable;
use super::{new_id, OWNER_EPISODE, OWNER_MOVIE, TITLE_MOVIE, TITLE_SERIES};
use moss_platform::db::{self, Db, Row};
use moss_platform::timestamp::Timestamp;

/// The `title_history.event` values written so far.
pub mod event {
    /// A release was sent to a download client.
    pub const GRABBED: &str = "grabbed";
    /// A downloaded file was added to the library.
    pub const IMPORTED: &str = "imported";
    /// A finished download could not be imported.
    pub const IMPORT_FAILED: &str = "import_failed";
    /// A download failed, or an administrator marked it failed.
    pub const DOWNLOAD_FAILED: &str = "download_failed";
    /// An administrator deleted a file.
    pub const FILE_DELETED: &str = "file_deleted";
    /// The naming apply renamed a file.
    pub const FILE_RENAMED: &str = "file_renamed";
    /// A title move put a file in another folder or library.
    pub const FILE_MOVED: &str = "file_moved";
    /// An import added a file for an item that already had one.
    pub const UPGRADED: &str = "upgraded";
    /// The Usenet health check found a file's articles gone (twice).
    pub const HEALTH_CHECK_FAILED: &str = "health_check_failed";
    /// The Usenet health check rebuilt a file's gone articles from PAR2.
    pub const HEALTH_CHECK_REPAIRED: &str = "health_check_repaired";
    /// A file was removed because the download client it streamed from was
    /// deleted (or changed so its source went away) with `dependents=redownload`.
    pub const SOURCE_REMOVED: &str = "source_removed";
}

/// One history row to write.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub title: TitleRef,
    pub event: &'static str,
    pub source_title: Option<String>,
    pub quality: Option<String>,
    pub grab_id: Option<String>,
    pub data: Json,
}

/// The film or series a row belongs to, and the episode when it is about one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleRef {
    /// `movie` or `series`.
    pub kind: String,
    /// The row of `movies` or `series`.
    pub id: String,
    /// The episode, for a series row about one episode.
    pub episode_id: Option<String>,
}

/// A stored history row, with the episode's numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// The row id.
    pub id: String,
    /// `movie` or `series`.
    pub title_kind: String,
    /// The film or series.
    pub title_id: String,
    /// One of [`event`].
    pub event: String,
    /// The episode, when the row is about one.
    pub episode: Option<EpisodeRef>,
    /// The release or file name.
    pub source_title: Option<String>,
    /// A quality key.
    pub quality: Option<String>,
    /// The grab the row belongs to.
    pub grab_id: Option<String>,
    /// The event's details; an empty object when there are none.
    pub data: Json,
    /// When it happened, in milliseconds.
    pub created_at: i64,
}

/// An episode as a history row names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeRef {
    /// The episode id.
    pub id: String,
    /// The season number; `None` when the episode is gone.
    pub season: Option<i64>,
    /// The episode number; `None` when the episode is gone.
    pub number: Option<i64>,
}

async fn insert(db: &Db, entry: &Entry) -> Result<(), db::Error> {
    db.query(
        "INSERT INTO title_history \
         (id, title_kind, title_id, episode_id, event, source_title, quality, grab_id, data, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(new_id())
    .bind(entry.title.kind.clone())
    .bind(entry.title.id.clone())
    .bind(entry.title.episode_id.clone())
    .bind(entry.event)
    .bind(entry.source_title.clone())
    .bind(entry.quality.clone())
    .bind(entry.grab_id.clone())
    .bind(entry.data.to_string())
    .bind(Timestamp::now().0)
    .execute(db)
    .await?;
    Ok(())
}

/// Writes `entries`, logging a failure.
pub async fn write(db: &Db, entries: &[Entry]) {
    for entry in entries {
        if let Err(e) = insert(db, entry).await {
            tracing::warn!(event = entry.event, title = %entry.title.id, error = %e, "history: cannot write a row");
        }
    }
}

/// The library rows a grab target names: the film, or the series with one
/// row per listed episode found (one row without an episode for a whole
/// season, or when none of the listed episodes is in the library yet).
/// The row the target's `title_id` names wins when it is of the target's
/// kind and in its library; else the provider ids find the title (a title
/// not in the library when the grab started). Empty when the title is not
/// in the target's library.
pub async fn targets(db: &Db, target: &Json) -> Result<Vec<TitleRef>, db::Error> {
    let (Some(kind), Some(library_id)) = (
        target.get("kind").and_then(Json::as_str),
        target.get("library_id").and_then(Json::as_str),
    ) else {
        return Ok(Vec::new());
    };
    let (table, title_kind) = match kind {
        "movie" => (TitleTable::Movies, TITLE_MOVIE),
        "episode" => (TitleTable::Series, TITLE_SERIES),
        _ => return Ok(Vec::new()),
    };
    let text = |key: &str| match target.get(key) {
        Some(Json::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Json::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    let mut ids = Vec::new();
    if let Some(id) = text("title_id") {
        let row = db
            .query(&format!(
                "SELECT id FROM {} WHERE id = ? AND library_id = ?",
                table.as_sql()
            ))
            .bind(id)
            .bind(library_id)
            .fetch_optional(db)
            .await?;
        if let Some(row) = row {
            ids.push(row.get::<String>("id")?);
        }
    }
    for provider in ["tmdb", "tvdb", "imdb"] {
        if !ids.is_empty() {
            break;
        }
        let Some(value) = text(&format!("{provider}_id")) else {
            continue;
        };
        let rows = db
            .query(&format!(
                "SELECT t.id FROM {} t WHERE t.library_id = ? AND (\
                 t.metadata_id IN (SELECT id FROM titles_metadata WHERE kind = ? AND provider = ? AND provider_id = ?) \
                 OR t.metadata_id IN (SELECT owner_id FROM external_ids WHERE owner_kind = ? AND provider = ? AND external_id = ?) \
                 OR t.id IN (SELECT owner_id FROM external_ids WHERE owner_kind = ? AND provider = ? AND external_id = ?)) \
                 ORDER BY t.id",
                table.as_sql()
            ))
            .bind(library_id)
            .bind(title_kind)
            .bind(provider)
            .bind(value.clone())
            .bind(title_kind)
            .bind(provider)
            .bind(value.clone())
            .bind(title_kind)
            .bind(provider)
            .bind(value)
            .fetch_all(db)
            .await?;
        for row in &rows {
            ids.push(row.get::<String>("id")?);
        }
    }
    if title_kind == TITLE_MOVIE {
        return Ok(ids
            .into_iter()
            .map(|id| TitleRef {
                kind: TITLE_MOVIE.into(),
                id,
                episode_id: None,
            })
            .collect());
    }
    let season = target.get("season").and_then(Json::as_i64);
    // (season, number) of each listed episode; one a regroup moved to
    // another season names it.
    let places: Vec<(i64, i64)> = match season {
        Some(season) => target
            .get("episodes")
            .and_then(Json::as_array)
            .map(|eps| {
                eps.iter()
                    .filter_map(|e| {
                        let number = e.get("number").and_then(Json::as_i64)?;
                        let s = e.get("season").and_then(Json::as_i64).unwrap_or(season);
                        Some((s, number))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let mut out = Vec::new();
    for series_id in ids {
        let mut found = Vec::new();
        if !places.is_empty() {
            let marks = vec!["(s.number = ? AND e.number = ?)"; places.len()].join(" OR ");
            let mut query = db
                .query(&format!(
                    "SELECT e.id FROM episodes e JOIN seasons s ON s.id = e.season_id \
                     WHERE e.series_id = ? AND ({marks}) ORDER BY s.number, e.number, e.id"
                ))
                .bind(series_id.clone());
            for (s, n) in &places {
                query = query.bind(*s).bind(*n);
            }
            for row in query.fetch_all(db).await? {
                found.push(row.get::<String>("id")?);
            }
        }
        if found.is_empty() {
            out.push(TitleRef {
                kind: TITLE_SERIES.into(),
                id: series_id,
                episode_id: None,
            });
        } else {
            out.extend(found.into_iter().map(|episode| TitleRef {
                kind: TITLE_SERIES.into(),
                id: series_id.clone(),
                episode_id: Some(episode),
            }));
        }
    }
    Ok(out)
}

/// A file row as history needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFacts {
    /// The file id.
    pub id: String,
    /// The title row it belongs to.
    pub title: TitleRef,
    /// The episodes it holds besides the one in `title`.
    pub later: Vec<String>,
    /// The path relative to the library root.
    pub rel_path: String,
    /// Its quality key.
    pub quality: Option<String>,
}

/// The facts of file `id`, removed or not; `None` when there is no such row
/// or its owner is not a film or an episode.
pub async fn file_facts(db: &Db, id: &str) -> Result<Option<FileFacts>, db::Error> {
    let row = db
        .query(
            "SELECT f.id, f.owner_kind, f.owner_id, f.rel_path, f.quality, e.series_id \
             FROM video_files f LEFT JOIN episodes e ON f.owner_kind = ? AND e.id = f.owner_id \
             WHERE f.id = ?",
        )
        .bind(OWNER_EPISODE)
        .bind(id)
        .fetch_optional(db)
        .await?;
    let Some(mut facts) = row.as_ref().map(facts_of).transpose()?.flatten() else {
        return Ok(None);
    };
    let later = db
        .query("SELECT episode_id FROM video_file_episodes WHERE file_id = ? ORDER BY episode_id")
        .bind(id)
        .fetch_all(db)
        .await?;
    for row in &later {
        facts.later.push(row.get("episode_id")?);
    }
    Ok(Some(facts))
}

fn facts_of(row: &Row) -> Result<Option<FileFacts>, db::Error> {
    let owner_kind: String = row.get("owner_kind")?;
    let owner_id: String = row.get("owner_id")?;
    let series_id: Option<String> = row.get("series_id")?;
    let title = match (owner_kind.as_str(), series_id) {
        (OWNER_MOVIE, _) => TitleRef {
            kind: TITLE_MOVIE.into(),
            id: owner_id,
            episode_id: None,
        },
        (OWNER_EPISODE, Some(series_id)) => TitleRef {
            kind: TITLE_SERIES.into(),
            id: series_id,
            episode_id: Some(owner_id),
        },
        _ => return Ok(None),
    };
    Ok(Some(FileFacts {
        id: row.get("id")?,
        title,
        later: Vec::new(),
        rel_path: row.get("rel_path")?,
        quality: row.get("quality")?,
    }))
}

/// `entry` for each episode of `file`: a file with two is in the history of both.
fn per_episode(file: &FileFacts, entry: Entry) -> Vec<Entry> {
    let mut out = Vec::with_capacity(1 + file.later.len());
    for episode in &file.later {
        let mut other = entry.clone();
        other.title.episode_id = Some(episode.clone());
        out.push(other);
    }
    out.insert(0, entry);
    out
}

fn file_entry(file: &FileFacts, event: &'static str, data: Json) -> Entry {
    Entry {
        title: file.title.clone(),
        event,
        source_title: Some(file_name(&file.rel_path).to_string()),
        quality: file.quality.clone(),
        grab_id: None,
        data,
    }
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// `imported`: an import brought `file` from the release `release_title`.
pub async fn imported(db: &Db, file: &FileFacts, release_title: &str, grab_id: Option<&str>) {
    let mut entry = file_entry(
        file,
        event::IMPORTED,
        json!({ "path": file.rel_path, "file_id": file.id }),
    );
    entry.source_title = Some(release_title.to_string());
    entry.grab_id = grab_id.map(str::to_string);
    write(db, &per_episode(file, entry)).await;
}

/// `upgraded`: an import added `file` while `old` was the item's file. The
/// data holds the old file's quality, path and id, and `old_deleted`:
/// whether the import deleted the old file (it stays on a read-only library
/// or when the delete fails).
pub async fn upgraded(
    db: &Db,
    file: &FileFacts,
    old: &FileFacts,
    grab_id: Option<&str>,
    old_deleted: bool,
) {
    let mut entry = file_entry(
        file,
        event::UPGRADED,
        json!({
            "old_quality": old.quality,
            "old_path": old.rel_path,
            "old_file_id": old.id,
            "path": file.rel_path,
            "old_deleted": old_deleted,
        }),
    );
    entry.grab_id = grab_id.map(str::to_string);
    write(db, &per_episode(file, entry)).await;
}

/// `file_deleted`: an administrator deleted `file`.
pub async fn file_deleted(db: &Db, file: &FileFacts) {
    let entry = file_entry(
        file,
        event::FILE_DELETED,
        json!({ "path": file.rel_path, "file_id": file.id }),
    );
    write(db, &per_episode(file, entry)).await;
}

/// `health_check_failed`: the Usenet health check found `missing` articles
/// of `file` gone twice in a row, and did `action` (`research`, `remove` or
/// `nothing`). `removed` tells whether the file was removed.
pub async fn health_check_failed(
    db: &Db,
    file: &FileFacts,
    release_title: Option<&str>,
    grab_id: Option<&str>,
    missing: i64,
    action: &str,
    removed: bool,
) {
    let mut entry = file_entry(
        file,
        event::HEALTH_CHECK_FAILED,
        json!({
            "reason": "Health check: articles are missing",
            "missing": missing,
            "action": action,
            "removed": removed,
            "path": file.rel_path,
            "file_id": file.id,
        }),
    );
    if let Some(title) = release_title {
        entry.source_title = Some(title.to_string());
    }
    entry.grab_id = grab_id.map(str::to_string);
    write(db, &per_episode(file, entry)).await;
}

/// `source_removed`: the download client `file` streamed from was deleted
/// or changed so its source went away, and the file was removed so its title is
/// downloaded again. `removed` tells whether the file was removed (a delete
/// can fail; the file then stays).
pub async fn source_removed(db: &Db, file: &FileFacts, removed: bool) {
    let entry = file_entry(
        file,
        event::SOURCE_REMOVED,
        json!({
            "reason": "The download client this file streamed from was removed",
            "removed": removed,
            "path": file.rel_path,
            "file_id": file.id,
        }),
    );
    write(db, &per_episode(file, entry)).await;
}

/// `health_check_repaired`: the PAR2 repair rebuilt `segments` gone
/// articles of `file`.
pub async fn health_check_repaired(
    db: &Db,
    file: &FileFacts,
    release_title: Option<&str>,
    grab_id: Option<&str>,
    segments: i64,
) {
    let mut entry = file_entry(
        file,
        event::HEALTH_CHECK_REPAIRED,
        json!({
            "reason": format!("Repaired from PAR2, {segments} segments"),
            "segments": segments,
            "path": file.rel_path,
            "file_id": file.id,
        }),
    );
    if let Some(title) = release_title {
        entry.source_title = Some(title.to_string());
    }
    entry.grab_id = grab_id.map(str::to_string);
    write(db, &per_episode(file, entry)).await;
}

/// `file_renamed`: the naming apply moved `file` from `old_path` to
/// `new_path` (both relative to the library root).
pub async fn file_renamed(db: &Db, file: &FileFacts, old_path: &str, new_path: &str) {
    let mut entry = file_entry(
        file,
        event::FILE_RENAMED,
        json!({ "old_path": old_path, "new_path": new_path, "file_id": file.id }),
    );
    entry.source_title = Some(file_name(new_path).to_string());
    write(db, &per_episode(file, entry)).await;
}

/// Where a file was or is: its library and its path relative to the root.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    /// The library id.
    pub library_id: &'a str,
    /// The path relative to the library root.
    pub path: &'a str,
}

/// `file_moved`: a title move put file `id` at `new` (another folder,
/// perhaps another library). Looks the file up; logs when it cannot.
pub async fn file_moved(db: &Db, id: &str, old: Place<'_>, new: Place<'_>) {
    let file = match file_facts(db, id).await {
        Ok(Some(file)) => file,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(file = id, error = %e, "history: cannot read the moved file");
            return;
        }
    };
    let mut entry = file_entry(
        &file,
        event::FILE_MOVED,
        json!({
            "old_path": old.path,
            "new_path": new.path,
            "old_library_id": old.library_id,
            "new_library_id": new.library_id,
            "file_id": file.id,
        }),
    );
    entry.source_title = Some(file_name(new.path).to_string());
    write(db, &per_episode(&file, entry)).await;
}

/// Looks up file `id` and writes `file_renamed` for it; logs when it cannot.
pub async fn file_renamed_by_id(db: &Db, id: &str, old_path: &str, new_path: &str) {
    match file_facts(db, id).await {
        Ok(Some(file)) => file_renamed(db, &file, old_path, new_path).await,
        Ok(None) => {}
        Err(e) => tracing::warn!(file = id, error = %e, "history: cannot read the renamed file"),
    }
}

const RECORD_COLS: &str = "h.id, h.title_kind, h.title_id, h.event, h.episode_id, \
     se.number AS season_number, e.number AS episode_number, h.source_title, h.quality, \
     h.grab_id, h.data, h.created_at";

const RECORD_FROM: &str = "title_history h LEFT JOIN episodes e ON e.id = h.episode_id \
     LEFT JOIN seasons se ON se.id = e.season_id";

fn record_of(row: &Row) -> Result<Record, db::Error> {
    let episode_id: Option<String> = row.get("episode_id")?;
    let data: Option<String> = row.get("data")?;
    let data = data
        .and_then(|d| serde_json::from_str::<Json>(&d).ok())
        .filter(Json::is_object)
        .unwrap_or_else(|| json!({}));
    Ok(Record {
        id: row.get("id")?,
        title_kind: row.get("title_kind")?,
        title_id: row.get("title_id")?,
        event: row.get("event")?,
        episode: match episode_id {
            Some(id) => Some(EpisodeRef {
                id,
                season: row.get("season_number")?,
                number: row.get("episode_number")?,
            }),
            None => None,
        },
        source_title: row.get("source_title")?,
        quality: row.get("quality")?,
        grab_id: row.get("grab_id")?,
        data,
        created_at: row.get("created_at")?,
    })
}

/// A page of a title's history, newest first (ties by id, descending).
/// `after` is the `(created_at, id)` of the last row of the page before.
pub async fn page(
    db: &Db,
    title_kind: &str,
    title_id: &str,
    episode_id: Option<&str>,
    after: Option<(i64, &str)>,
    limit: i64,
) -> Result<Vec<Record>, db::Error> {
    let mut sql = format!(
        "SELECT {RECORD_COLS} FROM {RECORD_FROM} WHERE h.title_kind = ? AND h.title_id = ?"
    );
    if episode_id.is_some() {
        sql.push_str(" AND h.episode_id = ?");
    }
    if after.is_some() {
        sql.push_str(" AND (h.created_at < ? OR (h.created_at = ? AND h.id < ?))");
    }
    sql.push_str(" ORDER BY h.created_at DESC, h.id DESC LIMIT ?");
    let mut query = db.query(&sql).bind(title_kind).bind(title_id);
    if let Some(episode) = episode_id {
        query = query.bind(episode);
    }
    if let Some((at, id)) = after {
        query = query.bind(at).bind(at).bind(id);
    }
    let rows = query.bind(limit).fetch_all(db).await?;
    rows.iter().map(record_of).collect()
}

/// The history row `id`.
pub async fn get(db: &Db, id: &str) -> Result<Option<Record>, db::Error> {
    let row = db
        .query(&format!(
            "SELECT {RECORD_COLS} FROM {RECORD_FROM} WHERE h.id = ?"
        ))
        .bind(id)
        .fetch_optional(db)
        .await?;
    row.as_ref().map(record_of).transpose()
}
