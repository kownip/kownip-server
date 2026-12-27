//! The quality, languages and release group of a video file, and where they
//! came from (`video_files.quality_source`):
//!
//! - `release`: the grabbed release name. An import leaves an import mark
//!   (library, path, release name, grab, target) for each file it writes; when the
//!   scan adds the file it takes the values from the mark, deletes it and
//!   writes the `imported` history row (and `upgraded` when the item already
//!   had a live file). The release name stays on the file
//!   (`video_files.release_title`): the upgrade rules score the held file by
//!   it, as a renamed file or a stream marker lost the group and tags. A
//!   mark for a file the scan finds unchanged (a re-import of the same file
//!   or marker) is taken at the end of the scan ([`Store::fill_file_quality`]),
//!   so every import writes its `imported` row. An upgrade deletes the file it replaced (not on a
//!   read-only library, and never the same path); see `delete_replaced`.
//! - `name`: the file name, parsed as a release name (the parent folder's
//!   name when the file name gives no quality). Refreshed whenever the scan
//!   saves the file or a rename moves it.
//! - `manual`: set by an administrator. Never overwritten.
//!
//! None of this fails the scan: an error is logged.

use super::history::{self, FileFacts};
use super::tables::TitleTable;
use super::*;
use moss_platform::db::Db;
use moss_release::Quality;

/// How long an import mark waits for the scan before it is dropped.
const MARK_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The values of `video_files.quality_source`.
pub mod source {
    /// From the grabbed release name.
    pub const RELEASE: &str = "release";
    /// From the file name.
    pub const NAME: &str = "name";
    /// Set by an administrator.
    pub const MANUAL: &str = "manual";
}

/// A file's quality fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileQuality {
    /// A quality key ([`Quality::key`]).
    pub quality: String,
    /// Language names ([`moss_release::LANGUAGES`]).
    pub languages: Vec<String>,
    /// The release group.
    pub release_group: Option<String>,
}

impl FileQuality {
    /// The values a release name gives.
    pub fn of_release(name: &str) -> FileQuality {
        let parsed = moss_release::parse(name);
        FileQuality {
            quality: parsed.quality.key().to_string(),
            languages: parsed.languages.iter().map(|l| l.to_string()).collect(),
            release_group: parsed.group.filter(|g| !g.is_empty()),
        }
    }

    /// The values a file path gives: its file name, else (when that gives no
    /// quality) its parent folder's name.
    pub fn of_path(rel_path: &str) -> FileQuality {
        let mut parts = rel_path.rsplit('/');
        let name = parts.next().unwrap_or(rel_path);
        let from_name = FileQuality::of_release(name);
        if from_name.quality != Quality::Unknown.key() {
            return from_name;
        }
        match parts.next().filter(|p| !p.is_empty()) {
            Some(folder) => {
                let from_folder = FileQuality::of_release(folder);
                if from_folder.quality != Quality::Unknown.key() {
                    from_folder
                } else {
                    from_name
                }
            }
            None => from_name,
        }
    }

    /// The languages as stored: a JSON array.
    pub fn languages_json(&self) -> String {
        serde_json::to_string(&self.languages).unwrap_or_else(|_| "[]".into())
    }
}

/// Leaves an import mark for the file an import wrote at `rel_path` in
/// `library_id`, replacing an older one. `target` is the import's target as
/// JSON (see [`Store::marked_title`]).
pub async fn put_import_mark(
    db: &Db,
    library_id: &str,
    rel_path: &str,
    release_title: &str,
    grab_id: Option<&str>,
    target: Option<&str>,
) -> std::result::Result<(), db::Error> {
    put_mark(
        db,
        library_id,
        rel_path,
        release_title,
        grab_id,
        target,
        None,
    )
    .await
}

/// An on-demand file an import added: nothing is on disk at its path. The
/// scan adds it from its mark ([`Store::stream_marks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamMark<'a> {
    /// Its stream as JSON (`moss_vodengine::storage::stream::OnDemand`).
    pub stream: &'a str,
    /// The file id it is added under (a Usenet blob is named by it).
    pub file_id: &'a str,
}

/// [`put_import_mark`] for the on-demand file `stream`.
pub async fn put_stream_mark(
    db: &Db,
    library_id: &str,
    rel_path: &str,
    release_title: &str,
    grab_id: Option<&str>,
    target: Option<&str>,
    stream: StreamMark<'_>,
) -> std::result::Result<(), db::Error> {
    put_mark(
        db,
        library_id,
        rel_path,
        release_title,
        grab_id,
        target,
        Some(stream),
    )
    .await
}

async fn put_mark(
    db: &Db,
    library_id: &str,
    rel_path: &str,
    release_title: &str,
    grab_id: Option<&str>,
    target: Option<&str>,
    stream: Option<StreamMark<'_>>,
) -> std::result::Result<(), db::Error> {
    let mut tx = db.begin().await?;
    tx.execute(
        tx.query("DELETE FROM import_marks WHERE library_id = ? AND rel_path = ?")
            .bind(library_id)
            .bind(rel_path),
    )
    .await?;
    tx.execute(
        tx.query(
            "INSERT INTO import_marks \
             (library_id, rel_path, release_title, grab_id, target, stream, file_id, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(library_id)
        .bind(rel_path)
        .bind(release_title)
        .bind(grab_id)
        .bind(target)
        .bind(stream.map(|s| s.stream))
        .bind(stream.map(|s| s.file_id))
        .bind(Timestamp::now().0),
    )
    .await?;
    tx.commit().await
}

/// An on-demand file waiting in an import mark: what the scan adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingStream {
    /// Its path under the library root.
    pub rel_path: String,
    /// Its stream as JSON.
    pub stream: String,
    /// The id to add it under.
    pub file_id: String,
    /// When the import left the mark (Unix ms).
    pub created_at: i64,
}

impl Store {
    /// The on-demand files imports left in `library_id` that the scan has not
    /// added yet, by path.
    pub async fn stream_marks(&self, library_id: &str) -> Result<Vec<PendingStream>> {
        let rows = self
            .db
            .query(
                "SELECT rel_path, stream, file_id, created_at FROM import_marks \
                 WHERE library_id = ? AND stream IS NOT NULL AND file_id IS NOT NULL \
                 ORDER BY rel_path",
            )
            .bind(library_id)
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|row| {
                Ok(PendingStream {
                    rel_path: row.get("rel_path")?,
                    stream: row.get("stream")?,
                    file_id: row.get("file_id")?,
                    created_at: row.get("created_at")?,
                })
            })
            .collect()
    }

    /// The title the import mark of the file at `rel_path` in `library_id`
    /// names: of the movies or series in this library that its target names
    /// (by [`crate::history::targets`]), the oldest. `None` with no
    /// mark, a mark without a target, or a target naming no title here.
    pub async fn marked_title(&self, library_id: &str, rel_path: &str) -> Result<Option<String>> {
        let row = self
            .db
            .query("SELECT target FROM import_marks WHERE library_id = ? AND rel_path = ?")
            .bind(library_id)
            .bind(rel_path)
            .fetch_optional(&self.db)
            .await?;
        let Some(text) = row
            .map(|r| r.get::<Option<String>>("target"))
            .transpose()?
            .flatten()
        else {
            return Ok(None);
        };
        let Ok(target) = serde_json::from_str::<serde_json::Value>(&text) else {
            return Ok(None);
        };
        let table = match target.get("kind").and_then(serde_json::Value::as_str) {
            Some("movie") => TitleTable::Movies,
            Some("episode") => TitleTable::Series,
            _ => return Ok(None),
        };
        let mut ids: Vec<String> = crate::history::targets(&self.db, &target)
            .await?
            .into_iter()
            .map(|t| t.id)
            .collect();
        ids.sort();
        ids.dedup();
        if ids.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT id FROM {} WHERE library_id = ? AND id IN ({}) ORDER BY added_at, id LIMIT 1",
            table.as_sql(),
            vec!["?"; ids.len()].join(", ")
        );
        let mut q = self.db.query(&sql).bind(library_id);
        for id in ids {
            q = q.bind(id);
        }
        let row = q.fetch_optional(&self.db).await?;
        Ok(row.map(|r| r.get::<String>("id")).transpose()?)
    }

    /// Sets the quality fields of file `id` and marks them `manual`. Only
    /// the fields given change. `NotFound` when there is no live file `id`.
    pub async fn set_file_quality(
        &self,
        id: &str,
        quality: Option<&str>,
        languages: Option<&[String]>,
        release_group: Option<Option<&str>>,
    ) -> Result<()> {
        let mut sets = vec!["quality_source = ?".to_string()];
        let mut values: Vec<db::Value> = vec![source::MANUAL.into()];
        if let Some(q) = quality {
            sets.push("quality = ?".into());
            values.push(q.into());
        }
        if let Some(l) = languages {
            sets.push("languages = ?".into());
            values.push(
                serde_json::to_string(l)
                    .unwrap_or_else(|_| "[]".into())
                    .into(),
            );
        }
        if let Some(g) = release_group {
            sets.push("release_group = ?".into());
            values.push(g.map(str::to_string).into());
        }
        let sql = format!(
            "UPDATE video_files SET {} WHERE id = ? AND removed_at IS NULL",
            sets.join(", ")
        );
        let mut query = self.db.query(&sql);
        for v in values {
            query = query.bind(v);
        }
        if query.bind(id).execute(&self.db).await? == 0 {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    /// Fills the quality fields of `file` after the scan saved it or a
    /// rename moved it: from its import mark when there is one, else from its
    /// name (unless they came from a release or an administrator). Logs and
    /// goes on when it fails.
    pub async fn apply_file_quality(&self, file_id: &str, library_id: &str, rel_path: &str) {
        if let Err(e) = self
            .apply_file_quality_inner(file_id, library_id, rel_path)
            .await
        {
            tracing::warn!(file = file_id, error = %e, "catalog: cannot set the file's quality");
        }
    }

    async fn apply_file_quality_inner(
        &self,
        file_id: &str,
        library_id: &str,
        rel_path: &str,
    ) -> Result<()> {
        let mark = self
            .db
            .query("SELECT release_title, grab_id FROM import_marks WHERE library_id = ? AND rel_path = ?")
            .bind(library_id)
            .bind(rel_path)
            .fetch_optional(&self.db)
            .await?;
        let Some(mark) = mark else {
            let q = FileQuality::of_path(rel_path);
            self.db
                .query(
                    "UPDATE video_files SET quality = ?, languages = ?, release_group = ?, quality_source = ? \
                     WHERE id = ? AND (quality_source IS NULL OR quality_source = ?)",
                )
                .bind(q.quality.clone())
                .bind(q.languages_json())
                .bind(q.release_group.clone())
                .bind(source::NAME)
                .bind(file_id)
                .bind(source::NAME)
                .execute(&self.db)
                .await?;
            return Ok(());
        };
        let release_title: String = mark.get("release_title")?;
        let grab_id: Option<String> = mark.get("grab_id")?;
        // The item's other live files, before this one takes over.
        let before = history::file_facts(&self.db, file_id).await?;
        let mut others: Vec<(FileFacts, String)> = Vec::new();
        if let Some(file) = &before {
            let rows = self
                .db
                .query(
                    "SELECT o.id, o.library_id FROM video_files o WHERE o.id IN ( \
                     SELECT w.id FROM owned_files w WHERE w.owner_id IN ( \
                     SELECT owner_id FROM owned_files WHERE id = ?)) \
                     AND o.removed_at IS NULL AND o.id <> ? ORDER BY o.added_at, o.id",
                )
                .bind(file.id.clone())
                .bind(file.id.clone())
                .fetch_all(&self.db)
                .await?;
            let own = self.file_episodes(&file.id).await?;
            for row in rows {
                let id: String = row.get("id")?;
                let library: String = row.get("library_id")?;
                // The old file has an episode that the new one does not: it stays.
                let held = self.file_episodes(&id).await?;
                if held.iter().any(|episode| !own.contains(episode)) {
                    continue;
                }
                if let Some(other) = history::file_facts(&self.db, &id).await? {
                    others.push((other, library));
                }
            }
        }
        // The file's earlier release, when the row held a known file: an
        // import over that path replaced it (the scan keeps the row).
        let prior = self
            .db
            .query("SELECT release_title, quality_source FROM video_files WHERE id = ?")
            .bind(file_id)
            .fetch_optional(&self.db)
            .await?;
        let replaced = match &prior {
            Some(row) => {
                let old_title: Option<String> = row.get("release_title")?;
                let old_source: Option<String> = row.get("quality_source")?;
                (old_title.is_some() || old_source.is_some())
                    && old_title.as_deref() != Some(release_title.as_str())
            }
            None => false,
        };
        let q = FileQuality::of_release(&release_title);
        self.db
            .query(
                "UPDATE video_files SET quality = ?, languages = ?, release_group = ?, quality_source = ? \
                 WHERE id = ? AND (quality_source IS NULL OR quality_source <> ?)",
            )
            .bind(q.quality.clone())
            .bind(q.languages_json())
            .bind(q.release_group.clone())
            .bind(source::RELEASE)
            .bind(file_id)
            .bind(source::MANUAL)
            .execute(&self.db)
            .await?;
        // Kept also under manual values: it names what the file is. The
        // badges of the title read it, so the cached lists are old.
        let mut tx = self.db.begin().await?;
        tx.execute(
            tx.query("UPDATE video_files SET release_title = ? WHERE id = ?")
                .bind(release_title.clone())
                .bind(file_id),
        )
        .await?;
        self.touch_library(&mut tx, library_id).await?;
        tx.commit().await?;
        self.db
            .query("DELETE FROM import_marks WHERE library_id = ? AND rel_path = ?")
            .bind(library_id)
            .bind(rel_path)
            .execute(&self.db)
            .await?;
        if let Some(file) = history::file_facts(&self.db, file_id).await? {
            history::imported(&self.db, &file, &release_title, grab_id.as_deref()).await;
            if replaced {
                if let Some(old) = &before {
                    // The same path: the old file is already gone, and the
                    // file just written must stay.
                    history::upgraded(&self.db, &file, old, grab_id.as_deref(), false).await;
                }
            }
            for (old, old_library) in &others {
                // The new file replaces the old one: delete it, unless it is
                // the same path (an import over the old file).
                let same = old_library == library_id && old.rel_path == rel_path;
                let deleted = !same && self.delete_replaced(old_library, old).await;
                history::upgraded(&self.db, &file, old, grab_id.as_deref(), deleted).await;
            }
        }
        Ok(())
    }

    /// Deletes `old`, a live file of `library_id` an upgrade replaced, and
    /// marks it removed (also when it is already gone from disk). A
    /// read-only library or a delete that fails keeps the file and logs a
    /// warning; the import goes on either way. Empty folders stay.
    async fn delete_replaced(&self, library_id: &str, old: &FileFacts) -> bool {
        let root = match self.get_library(library_id).await {
            Ok(library) => library.root_path,
            Err(e) => {
                tracing::warn!(file = %old.id, error = %e, "catalog: cannot delete the replaced file: no library");
                return false;
            }
        };
        if !libraries::can_delete_files(&root) {
            tracing::warn!(file = %old.id, path = %old.rel_path, "catalog: the library is read-only; the replaced file stays");
            return false;
        }
        let rel = old.rel_path.clone();
        let removed = tokio::task::spawn_blocking(move || libraries::remove_file(&root, &rel))
            .await
            .unwrap_or_else(|e| libraries::Removed::Failed(e.to_string()));
        match removed {
            libraries::Removed::Deleted | libraries::Removed::Missing => {
                if let Err(e) = self.mark_file_removed(&old.id, Timestamp::now()).await {
                    tracing::warn!(file = %old.id, error = %e, "catalog: cannot mark the replaced file removed");
                }
                true
            }
            libraries::Removed::Failed(reason) => {
                tracing::warn!(file = %old.id, path = %old.rel_path, error = %reason, "catalog: cannot delete the replaced file; it stays");
                false
            }
        }
    }

    /// Fills the quality fields of the live files of `library_id` that have
    /// none (files from before quality was kept, or whose fill failed) or
    /// that have an import mark (a file the scan found unchanged, so it did
    /// not save it: an import of the same file again), and drops stale
    /// import marks. Logs and goes on when it fails.
    pub async fn fill_file_quality(&self, library_id: &str) {
        let cutoff = self.now() - MARK_TTL_MS;
        if let Err(e) = self
            .db
            .query("DELETE FROM import_marks WHERE library_id = ? AND created_at < ?")
            .bind(library_id)
            .bind(cutoff)
            .execute(&self.db)
            .await
        {
            tracing::warn!(library = library_id, error = %e, "catalog: cannot drop old import marks");
        }
        let rows = match self
            .db
            .query(
                "SELECT f.id, f.rel_path FROM video_files f \
                 WHERE f.library_id = ? AND f.removed_at IS NULL AND (f.quality_source IS NULL \
                 OR EXISTS (SELECT 1 FROM import_marks m \
                 WHERE m.library_id = f.library_id AND m.rel_path = f.rel_path)) ORDER BY f.id",
            )
            .bind(library_id)
            .fetch_all(&self.db)
            .await
        {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(library = library_id, error = %e, "catalog: cannot list files without a quality");
                return;
            }
        };
        for row in rows {
            let (Ok(id), Ok(rel)) = (row.get::<String>("id"), row.get::<String>("rel_path")) else {
                continue;
            };
            self.apply_file_quality(&id, library_id, &rel).await;
        }
    }
}
