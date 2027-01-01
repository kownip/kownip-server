//! Deleting one movie or series with everything under it, and the scan
//! exclusions such a delete can leave behind.

use super::tables::{OwnedTable, TitleRowTable, TitleTable};
use super::*;
use moss_platform::db;

/// What [`Store::delete_series`] or [`Store::delete_movie`] removed.
#[derive(Debug, Clone, Default)]
pub struct DeletedTitle {
    /// The ids of the file rows that went (all of them were marked removed),
    /// for Watch Party.
    pub file_ids: Vec<String>,
    /// The image files of the deleted rows, relative to the data directory.
    /// The files stay until the caller removes them.
    pub image_paths: Vec<String>,
}

/// A title that an administrator disabled: it left the library and its files
/// stayed, so the scan skips them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DisabledTitle {
    /// Its name when it was disabled.
    pub title: String,
    /// What the scan skips: its folder, or each file when it has no folder of
    /// its own. Relative to the library root, sorted.
    pub paths: Vec<String>,
    /// When it was disabled.
    pub disabled_at: Timestamp,
}

impl Store {
    /// Deletes series `id` with its seasons, episodes, credits, external ids,
    /// images, watch progress, file rows (live or removed), tags, history and
    /// search entries. Its provider row goes too when no other library item
    /// links to it and no request wants it. Files on disk are not touched.
    /// Each of `exclude` (paths relative to the library root) becomes a scan
    /// exclusion of the series' library, in the same transaction. The delete
    /// hook is told that administrator `by` deleted the show, in the same
    /// transaction too.
    pub async fn delete_series(
        &self,
        id: &str,
        exclude: &[String],
        by: &str,
    ) -> Result<DeletedTitle> {
        let mut tx = self.db.begin().await?;
        let row = tx
            .query(&self.q("SELECT library_id, metadata_id, title FROM series WHERE id = ?"))
            .bind(id.to_string())
            .fetch_optional_tx(&mut tx)
            .await?
            .ok_or(Error::NotFound)?;
        let library_id: String = row.get("library_id")?;
        let metadata_id: Option<String> = row.get("metadata_id")?;
        let title: String = row.get("title")?;
        let episodes = "SELECT id FROM episodes WHERE series_id = ?";
        let seasons = "SELECT id FROM seasons WHERE series_id = ?";
        let mut out = DeletedTitle::default();
        self.delete_title_files(&mut tx, OWNER_EPISODE, episodes, id, &mut out)
            .await?;
        for (kind, owners, watch) in [
            (OWNER_EPISODE, episodes, true),
            (OWNER_SEASON, seasons, false),
            (OWNER_SERIES, "SELECT id FROM series WHERE id = ?", false),
        ] {
            self.delete_title_refs(&mut tx, kind, owners, id, watch, &mut out)
                .await?;
        }
        for table in [TitleTable::Episodes, TitleTable::Seasons] {
            tx.query(&self.q(&format!(
                "DELETE FROM {} WHERE series_id = ?",
                table.as_sql()
            )))
            .bind(id.to_string())
            .execute_tx(&mut tx)
            .await?;
        }
        self.add_exclusions(&mut tx, &library_id, exclude, &title)
            .await?;
        self.finish_delete(&mut tx, TitleTable::Series, TITLE_SERIES, id, &library_id)
            .await?;
        if let Some(metadata_id) = metadata_id.clone().filter(|m| !m.is_empty()) {
            let deleted = Deleted::Show { metadata_id };
            self.tell_title_deleted(&mut tx, library_id, deleted, by)
                .await?;
        }
        tx.commit().await?;
        self.tree_changed();
        self.drop_title_row(metadata_id, &mut out).await?;
        Ok(out)
    }

    /// Deletes movie `id` with its credits, external ids, images, watch
    /// progress, file rows, tags, history and search entry, its provider row
    /// and the scan exclusions in `exclude`, and tells the delete hook, as
    /// [`Store::delete_series`] does.
    pub async fn delete_movie(
        &self,
        id: &str,
        exclude: &[String],
        by: &str,
    ) -> Result<DeletedTitle> {
        let mut tx = self.db.begin().await?;
        let row = tx
            .query(&self.q("SELECT library_id, metadata_id, title FROM movies WHERE id = ?"))
            .bind(id.to_string())
            .fetch_optional_tx(&mut tx)
            .await?
            .ok_or(Error::NotFound)?;
        let library_id: String = row.get("library_id")?;
        let metadata_id: Option<String> = row.get("metadata_id")?;
        let title: String = row.get("title")?;
        let movie = "SELECT id FROM movies WHERE id = ?";
        let mut out = DeletedTitle::default();
        self.delete_title_files(&mut tx, OWNER_MOVIE, movie, id, &mut out)
            .await?;
        self.delete_title_refs(&mut tx, OWNER_MOVIE, movie, id, true, &mut out)
            .await?;
        self.add_exclusions(&mut tx, &library_id, exclude, &title)
            .await?;
        self.finish_delete(&mut tx, TitleTable::Movies, TITLE_MOVIE, id, &library_id)
            .await?;
        if let Some(metadata_id) = metadata_id.clone().filter(|m| !m.is_empty()) {
            let deleted = Deleted::Film { metadata_id };
            self.tell_title_deleted(&mut tx, library_id, deleted, by)
                .await?;
        }
        tx.commit().await?;
        self.tree_changed();
        self.drop_title_row(metadata_id, &mut out).await?;
        Ok(out)
    }

    /// Tells the delete hook that administrator `by` deleted `deleted` from
    /// `library_id`, in `tx`.
    async fn tell_title_deleted(
        &self,
        tx: &mut db::Tx,
        library_id: String,
        deleted: Deleted,
        by: &str,
    ) -> Result<()> {
        let deletion = Deletion {
            library_id,
            deleted,
            by: self.deleted_by(by),
        };
        self.tell_deleted(tx, deletion).await
    }

    /// Deletes the file rows of the owners, live or removed, and adds their
    /// ids. `owners` selects the owner ids and takes `id` as its one value.
    async fn delete_title_files(
        &self,
        tx: &mut db::Tx,
        kind: &str,
        owners: &str,
        id: &str,
        out: &mut DeletedTitle,
    ) -> Result<()> {
        let rows = tx
            .query(&self.q(&format!(
                "SELECT id FROM video_files WHERE owner_kind = ? AND owner_id IN ({owners})"
            )))
            .bind(kind)
            .bind(id.to_string())
            .fetch_all_tx(tx)
            .await?;
        for row in &rows {
            out.file_ids.push(row.get("id")?);
        }
        tx.query(&self.q(&format!(
            "DELETE FROM video_files WHERE owner_kind = ? AND owner_id IN ({owners})"
        )))
        .bind(kind)
        .bind(id.to_string())
        .execute_tx(tx)
        .await?;
        Ok(())
    }

    /// Deletes the credits, external ids, images and (when `watch`) watch
    /// progress of the owners that `owners` selects. Adds the image paths.
    async fn delete_title_refs(
        &self,
        tx: &mut db::Tx,
        kind: &str,
        owners: &str,
        id: &str,
        watch: bool,
        out: &mut DeletedTitle,
    ) -> Result<()> {
        let rows = tx
            .query(&self.q(&format!(
                "SELECT file_path FROM images WHERE owner_kind = ? AND owner_id IN ({owners})"
            )))
            .bind(kind)
            .bind(id.to_string())
            .fetch_all_tx(tx)
            .await?;
        for row in &rows {
            let path: String = row.get("file_path")?;
            if !path.is_empty() {
                out.image_paths.push(path);
            }
        }
        let mut tables = vec![
            OwnedTable::Credits,
            OwnedTable::ExternalIds,
            OwnedTable::Images,
        ];
        if watch {
            tables.push(OwnedTable::WatchProgress);
        }
        for table in tables {
            tx.query(&self.q(&format!(
                "DELETE FROM {} WHERE owner_kind = ? AND owner_id IN ({owners})",
                table.as_sql()
            )))
            .bind(kind)
            .bind(id.to_string())
            .execute_tx(tx)
            .await?;
        }
        Ok(())
    }

    /// Deletes the title row, its tags, its history and its search entries.
    async fn finish_delete(
        &self,
        tx: &mut db::Tx,
        table: TitleTable,
        title_kind: &str,
        id: &str,
        library_id: &str,
    ) -> Result<()> {
        for owned in [TitleRowTable::TitleTags, TitleRowTable::TitleHistory] {
            tx.query(&self.q(&format!(
                "DELETE FROM {} WHERE title_kind = ? AND title_id = ?",
                owned.as_sql()
            )))
            .bind(title_kind)
            .bind(id.to_string())
            .execute_tx(tx)
            .await?;
        }
        tx.query(&self.q(&format!("DELETE FROM {} WHERE id = ?", table.as_sql())))
            .bind(id.to_string())
            .execute_tx(tx)
            .await?;
        if let Some(index) = &self.index {
            index.prune_library(tx, library_id).await?;
        }
        self.touch_library(tx, library_id).await
    }

    /// Deletes the provider row the title linked to, unless a library item
    /// or a request still holds it.
    async fn drop_title_row(
        &self,
        metadata_id: Option<String>,
        out: &mut DeletedTitle,
    ) -> Result<()> {
        if let Some(metadata_id) = metadata_id {
            let swept = self.delete_title_metadata(&[metadata_id]).await?;
            out.image_paths.extend(swept.image_paths);
        }
        Ok(())
    }

    /// Adds each of `paths` as a scan exclusion of `library_id`, named
    /// `title`. An exclusion that is already there gets the new name and time.
    async fn add_exclusions(
        &self,
        tx: &mut db::Tx,
        library_id: &str,
        paths: &[String],
        title: &str,
    ) -> Result<()> {
        let now = self.now();
        for path in paths {
            if path.is_empty() {
                // The library root is never excluded.
                continue;
            }
            tx.query(
                "INSERT INTO scan_exclusions (library_id, rel_path, title, created_at) \
                 VALUES (?, ?, ?, ?) ON CONFLICT (library_id, rel_path) \
                 DO UPDATE SET title = excluded.title, created_at = excluded.created_at",
            )
            .bind(library_id.to_string())
            .bind(path.clone())
            .bind(title.to_string())
            .bind(now)
            .execute_tx(tx)
            .await?;
        }
        Ok(())
    }

    /// The scan exclusions of `library_id`: paths relative to the library
    /// root, folders or single files, sorted.
    pub async fn scan_exclusions(&self, library_id: &str) -> Result<Vec<String>> {
        let rows = self
            .db
            .query("SELECT rel_path FROM scan_exclusions WHERE library_id = ? ORDER BY rel_path")
            .bind(library_id.to_string())
            .fetch_all(&self.db)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let path: String = row.get("rel_path")?;
            if !path.is_empty() {
                out.push(path);
            }
        }
        Ok(out)
    }

    /// The disabled titles of `library_id`, the newest first. The paths of one
    /// delete have the same name and time, and are one title.
    pub async fn disabled_titles(&self, library_id: &str) -> Result<Vec<DisabledTitle>> {
        let rows = self
            .db
            .query(
                "SELECT title, rel_path, created_at FROM scan_exclusions WHERE library_id = ? \
                 ORDER BY created_at DESC, title, rel_path",
            )
            .bind(library_id.to_string())
            .fetch_all(&self.db)
            .await?;
        let mut out: Vec<DisabledTitle> = Vec::new();
        for row in &rows {
            let title: String = row.get("title")?;
            let path: String = row.get("rel_path")?;
            let disabled_at = Timestamp(row.get("created_at")?);
            match out.last_mut() {
                Some(last) if last.title == title && last.disabled_at == disabled_at => {
                    last.paths.push(path);
                }
                _ => out.push(DisabledTitle {
                    title,
                    paths: vec![path],
                    disabled_at,
                }),
            }
        }
        Ok(out)
    }

    /// Lets the scan of `library_id` see `paths` again. A path that is not
    /// excluded changes nothing.
    pub async fn remove_exclusions(&self, library_id: &str, paths: &[String]) -> Result<()> {
        let mut tx = self.db.begin().await?;
        for path in paths {
            tx.query("DELETE FROM scan_exclusions WHERE library_id = ? AND rel_path = ?")
                .bind(library_id.to_string())
                .bind(path.clone())
                .execute_tx(&mut tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The library, name and live files of a series (`series` true) or movie.
    pub async fn title_live_files(&self, series: bool, id: &str) -> Result<TitleFiles> {
        let (table, owner_kind, owners) = if series {
            (
                TitleTable::Series,
                OWNER_EPISODE,
                "SELECT id FROM episodes WHERE series_id = ?",
            )
        } else {
            (
                TitleTable::Movies,
                OWNER_MOVIE,
                "SELECT id FROM movies WHERE id = ?",
            )
        };
        let row = self
            .db
            .query(&format!(
                "SELECT library_id, title FROM {} WHERE id = ?",
                table.as_sql()
            ))
            .bind(id.to_string())
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        let rows = self
            .db
            .query(&format!(
                "SELECT id, rel_path FROM video_files WHERE owner_kind = ? \
                 AND owner_id IN ({owners}) AND removed_at IS NULL ORDER BY rel_path"
            ))
            .bind(owner_kind)
            .bind(id.to_string())
            .fetch_all(&self.db)
            .await?;
        let mut files = Vec::with_capacity(rows.len());
        for file in &rows {
            files.push(TitleFile {
                id: file.get("id")?,
                rel_path: file.get("rel_path")?,
            });
        }
        Ok(TitleFiles {
            library_id: row.get("library_id")?,
            title: row.get("title")?,
            files,
        })
    }

    /// The ids of the live files of `library_id` at or below `folder` (a path
    /// relative to the library root, on path-component boundaries), whoever
    /// owns them.
    pub async fn live_files_under(&self, library_id: &str, folder: &str) -> Result<Vec<String>> {
        let escaped: String = folder
            .chars()
            .flat_map(|c| match c {
                '\\' | '%' | '_' => vec!['\\', c],
                c => vec![c],
            })
            .collect();
        // SQLite's LIKE ignores ASCII case, so it may return more rows than
        // match; the exact test below drops them.
        let rows = self
            .db
            .query(
                "SELECT id, rel_path FROM video_files WHERE library_id = ? \
                 AND removed_at IS NULL AND (rel_path = ? OR rel_path LIKE ? ESCAPE '\\')",
            )
            .bind(library_id.to_string())
            .bind(folder.to_string())
            .bind(format!("{escaped}/%"))
            .fetch_all(&self.db)
            .await?;
        let prefix = format!("{folder}/");
        let mut out = Vec::new();
        for row in &rows {
            let rel: String = row.get("rel_path")?;
            if rel == folder || rel.starts_with(&prefix) {
                out.push(row.get("id")?);
            }
        }
        Ok(out)
    }
}

/// What [`Store::title_live_files`] found.
#[derive(Debug, Clone, Default)]
pub struct TitleFiles {
    /// The title's library.
    pub library_id: String,
    /// The title's name.
    pub title: String,
    /// Its live files, by path.
    pub files: Vec<TitleFile>,
}

/// One live file of a title.
#[derive(Debug, Clone, Default)]
pub struct TitleFile {
    /// The file row id.
    pub id: String,
    /// The path relative to the library root.
    pub rel_path: String,
}
