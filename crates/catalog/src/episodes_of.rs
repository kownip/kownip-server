//! The episodes of a file. A file has one owner (`video_files.owner_id`), which
//! for `S01E01E02` is the first episode; the later ones are in
//! `video_file_episodes`.
//!
//! What it means to a person: a file that holds two episodes is one thing to
//! watch. Episodes that have the same files are [`Store::twins`]: they share one
//! place and one watched mark, and none of them is "next" after another.

use std::collections::{BTreeMap, BTreeSet};

use moss_platform::db::{self, DbRef, Query, Tx};

use super::store::sync_has_file;
use super::{IndexRef, Result, Store, OWNER_EPISODE};

/// SQL for the files of one episode, removed ones too, to select from: the rows
/// of `video_files`. `episode` is an SQL expression for the episode's id. For a
/// correlated subquery; a query that names its episodes reads `owned_files`.
pub fn episode_files_sql(episode: &str) -> String {
    format!(
        "(SELECT o.* FROM video_files o WHERE o.owner_kind = '{OWNER_EPISODE}' AND o.owner_id = {episode} \
         UNION ALL SELECT o.* FROM video_file_episodes x JOIN video_files o ON o.id = x.file_id \
         WHERE x.episode_id = {episode})"
    )
}

/// The episodes of file `id` after its first one, in no order.
pub(crate) async fn later_episodes(tx: &mut Tx, id: &str) -> Result<Vec<String>> {
    let rows = tx
        .fetch_all(
            tx.query("SELECT episode_id FROM video_file_episodes WHERE file_id = ?")
                .bind(id.to_string()),
        )
        .await?;
    rows.iter().map(|r| Ok(r.get("episode_id")?)).collect()
}

/// Makes `later` the episodes of file `id` after its first one, `first`.
/// Returns the episodes it had or has now: their `has_file` is not in step yet.
pub(crate) async fn set_later_episodes(
    tx: &mut Tx,
    id: &str,
    first: &str,
    later: &[String],
) -> Result<Vec<String>> {
    let mut touched = later_episodes(tx, id).await?;
    tx.execute(
        tx.query("DELETE FROM video_file_episodes WHERE file_id = ?")
            .bind(id.to_string()),
    )
    .await?;
    for episode in later.iter().filter(|episode| *episode != first) {
        tx.execute(
            tx.query(
                "INSERT INTO video_file_episodes (file_id, episode_id) VALUES (?, ?) \
                 ON CONFLICT (file_id, episode_id) DO NOTHING",
            )
            .bind(id.to_string())
            .bind(episode.clone()),
        )
        .await?;
        if !touched.contains(episode) {
            touched.push(episode.clone());
        }
    }
    Ok(touched)
}

/// The search rows of `episodes`.
pub(crate) fn episode_refs(episodes: &[String]) -> impl Iterator<Item = IndexRef> + '_ {
    episodes.iter().map(|id| IndexRef {
        kind: OWNER_EPISODE.to_string(),
        id: id.clone(),
        tree: false,
    })
}

impl Store {
    /// The episodes that file `id` holds, by season and number; empty for the
    /// file of a film.
    pub async fn file_episodes(&self, id: &str) -> Result<Vec<String>> {
        let rows = self
            .db
            .query(
                "SELECT e.id FROM episodes e JOIN seasons s ON s.id = e.season_id \
                 WHERE e.id IN (SELECT owner_id FROM owned_files WHERE id = ? AND owner_kind = ?) \
                 ORDER BY s.number, e.number",
            )
            .bind(id.to_string())
            .bind(OWNER_EPISODE)
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(|r| Ok(r.get("id")?)).collect()
    }

    /// The other episodes that have exactly the files of episode `id`: they are
    /// in one file with it, and neither has a file of its own.
    pub async fn twins(&self, id: &str) -> Result<Vec<String>> {
        Ok(twins_on(&mut DbRef::Db(&self.db), id).await?)
    }

    /// The files scanned before [`crate::VideoFile::later`] was stored: their id
    /// and first episode, its series, and the path.
    pub async fn files_with_unread_episodes(&self) -> Result<Vec<UnreadFile>> {
        let rows = self
            .db
            .query(
                "SELECT f.id, f.owner_id, f.library_id, f.rel_path, e.series_id \
                 FROM video_file_episodes_unread u JOIN video_files f ON f.id = u.file_id \
                 JOIN episodes e ON e.id = f.owner_id ORDER BY f.library_id, f.rel_path",
            )
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|r| {
                Ok(UnreadFile {
                    id: r.get("id")?,
                    first: r.get("owner_id")?,
                    library_id: r.get("library_id")?,
                    rel_path: r.get("rel_path")?,
                    series_id: r.get("series_id")?,
                })
            })
            .collect()
    }

    /// Stores the later episodes of the files whose names were read now, and
    /// takes them off the list. What a person watched of the first episode is
    /// then also the state of a twin of it that has none.
    pub async fn read_episodes(&self, files: &[(UnreadFile, Vec<String>)]) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let mut refs = Vec::new();
        for (file, later) in files {
            let touched = set_later_episodes(&mut tx, &file.id, &file.first, later).await?;
            for episode in &touched {
                sync_has_file(&mut tx, episode).await?;
            }
            if !touched.is_empty() {
                self.touch_library(&mut tx, &file.library_id).await?;
            }
            refs.extend(episode_refs(&touched));
        }
        for (file, _) in files.iter().filter(|(_, later)| !later.is_empty()) {
            for twin in twins_in(&mut tx, &file.first).await? {
                let copied = tx
                    .fetch_all(
                        tx.query(
                            "INSERT INTO watch_progress (user_id, owner_kind, owner_id, video_file_id, \
                             position_ms, duration_ms, watched, replay, updated_at) \
                             SELECT user_id, owner_kind, ?, video_file_id, position_ms, duration_ms, \
                             watched, replay, updated_at FROM watch_progress \
                             WHERE owner_kind = ? AND owner_id = ? \
                             ON CONFLICT (user_id, owner_kind, owner_id) DO NOTHING RETURNING user_id",
                        )
                        .bind(twin)
                        .bind(OWNER_EPISODE)
                        .bind(file.first.clone()),
                    )
                    .await?;
                for row in &copied {
                    tx.execute(
                        tx.query("UPDATE progress_revisions SET revision = revision + 1 WHERE user_id = ?")
                            .bind(row.get::<String>("user_id")?),
                    )
                    .await?;
                }
            }
        }
        for (file, _) in files {
            tx.execute(
                tx.query("DELETE FROM video_file_episodes_unread WHERE file_id = ?")
                    .bind(file.id.clone()),
            )
            .await?;
        }
        self.reindex(&mut tx, &refs).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// A file of an episode whose name was not read for more episodes yet.
#[derive(Debug, Clone)]
pub struct UnreadFile {
    /// The file id.
    pub id: String,
    /// Its first episode.
    pub first: String,
    /// Its library.
    pub library_id: String,
    /// The path relative to the library root.
    pub rel_path: String,
    /// The series of its first episode.
    pub series_id: String,
}

/// Every episode with one of the files of the episode bound to it, a row for
/// each of its files.
const TWINS_SQL: &str = "SELECT o.owner_id AS episode, o.id AS file FROM owned_files o \
     WHERE o.removed_at IS NULL AND o.owner_kind = 'episode' AND o.owner_id IN ( \
         SELECT owner_id FROM video_files WHERE id IN ( \
             SELECT id FROM video_files WHERE owner_kind = 'episode' AND owner_id = ? \
             UNION SELECT file_id FROM video_file_episodes WHERE episode_id = ?) \
         UNION SELECT episode_id FROM video_file_episodes WHERE file_id IN ( \
             SELECT id FROM video_files WHERE owner_kind = 'episode' AND owner_id = ? \
             UNION SELECT file_id FROM video_file_episodes WHERE episode_id = ?))";

fn twins_query(query: Query, id: &str) -> Query {
    (0..4).fold(query, |query, _| query.bind(id.to_string()))
}

/// As [`Store::twins`], on one held connection.
pub async fn twins_on(db: &mut DbRef<'_>, id: &str) -> std::result::Result<Vec<String>, db::Error> {
    let rows = twins_query(db.query(TWINS_SQL), id)
        .fetch_all_on(db)
        .await?;
    twins_among(&rows, id)
}

/// As [`Store::twins`], in a transaction.
pub async fn twins_in(tx: &mut Tx, id: &str) -> std::result::Result<Vec<String>, db::Error> {
    let rows = twins_query(tx.query(TWINS_SQL), id)
        .fetch_all_tx(tx)
        .await?;
    twins_among(&rows, id)
}

/// The episodes in `rows` with exactly the files of `id`.
fn twins_among(rows: &[db::Row], id: &str) -> std::result::Result<Vec<String>, db::Error> {
    let mut files: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for row in rows {
        files
            .entry(row.get("episode")?)
            .or_default()
            .insert(row.get("file")?);
    }
    let Some(own) = files.remove(id) else {
        return Ok(Vec::new());
    };
    Ok(files
        .into_iter()
        .filter(|(_, held)| *held == own)
        .map(|(episode, _)| episode)
        .collect())
}
