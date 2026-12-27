//! The reads a room suggestion needs: the latest titles added, titles by
//! genre, and a pick by position. They list owners that still have a live
//! file; the caller checks access and progress.

use super::*;

/// A movie or a series that carries a genre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenreTitle {
    /// [`OWNER_MOVIE`] or [`OWNER_SERIES`].
    pub kind: String,
    /// The title's id.
    pub id: String,
    /// When the title was added.
    pub added_at: i64,
}

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(", ")
}

impl Store {
    /// Up to `limit` movies and episodes (of `owner_kind`, or both when it is
    /// empty) with a live file in one of `library_ids`, the latest added file
    /// first. Each owner appears once.
    pub async fn latest_added_owners(
        &self,
        library_ids: &[String],
        owner_kind: &str,
        limit: i64,
    ) -> Result<Vec<(String, String)>> {
        if library_ids.is_empty() || limit <= 0 {
            return Ok(Vec::new());
        }
        let mut sql = format!(
            "SELECT owner_kind, owner_id, MAX(added_at) AS added FROM owned_files \
             WHERE removed_at IS NULL AND library_id IN ({})",
            placeholders(library_ids.len())
        );
        if !owner_kind.is_empty() {
            sql.push_str(" AND owner_kind = ?");
        }
        sql.push_str(" GROUP BY owner_kind, owner_id ORDER BY added DESC, owner_id LIMIT ?");
        let mut query = self.db.query(&sql);
        for id in library_ids {
            query = query.bind(id.clone());
        }
        if !owner_kind.is_empty() {
            query = query.bind(owner_kind.to_string());
        }
        let rows = query.bind(limit).fetch_all(&self.db).await?;
        rows.iter()
            .map(|row| Ok((row.get("owner_kind")?, row.get("owner_id")?)))
            .collect()
    }

    /// Up to `limit` movies and series in `library_ids` that have `genre` and a
    /// live file, the latest added first.
    pub async fn titles_with_genre(
        &self,
        library_ids: &[String],
        genre: &str,
        limit: i64,
    ) -> Result<Vec<GenreTitle>> {
        if library_ids.is_empty() || limit <= 0 {
            return Ok(Vec::new());
        }
        // genres is a JSON array; the quoted name matches one element.
        let raw = serde_json::to_string(genre).map_err(|e| Error::Message(e.to_string()))?;
        let pattern = format!(
            "%{}%",
            raw.replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let marks = placeholders(library_ids.len());
        let mut out = Vec::new();
        for (kind, table, live) in [
            (
                OWNER_MOVIE,
                "movies",
                super::has_live_file_sql("'movie'", "movies.id"),
            ),
            (
                OWNER_SERIES,
                "series",
                super::series_has_live_file_sql("series.id"),
            ),
        ] {
            let sql = format!(
                "SELECT id, added_at FROM {table} WHERE library_id IN ({marks}) \
                 AND genres LIKE ? ESCAPE '\\' AND {live} ORDER BY added_at DESC, id LIMIT ?"
            );
            let mut query = self.db.query(&sql);
            for id in library_ids {
                query = query.bind(id.clone());
            }
            let rows = query
                .bind(pattern.clone())
                .bind(limit)
                .fetch_all(&self.db)
                .await?;
            for row in &rows {
                out.push(GenreTitle {
                    kind: kind.to_string(),
                    id: row.get("id")?,
                    added_at: row.get("added_at")?,
                });
            }
        }
        Ok(out)
    }

    /// How many movies and episodes with a live file `library_ids` hold.
    pub async fn count_owners(&self, library_ids: &[String]) -> Result<i64> {
        if library_ids.is_empty() {
            return Ok(0);
        }
        let sql = format!(
            "SELECT COUNT(*) AS n FROM (SELECT DISTINCT owner_kind, owner_id FROM owned_files \
             WHERE removed_at IS NULL AND library_id IN ({})) AS owners",
            placeholders(library_ids.len())
        );
        let mut query = self.db.query(&sql);
        for id in library_ids {
            query = query.bind(id.clone());
        }
        let row = query.fetch_one(&self.db).await?;
        Ok(row.get("n")?)
    }

    /// The owner at `offset` of the movies and episodes with a live file in
    /// `library_ids`, in id order.
    pub async fn owner_at(
        &self,
        library_ids: &[String],
        offset: i64,
    ) -> Result<Option<(String, String)>> {
        if library_ids.is_empty() {
            return Ok(None);
        }
        let sql = format!(
            "SELECT DISTINCT owner_kind, owner_id FROM owned_files \
             WHERE removed_at IS NULL AND library_id IN ({}) \
             ORDER BY owner_id, owner_kind LIMIT 1 OFFSET ?",
            placeholders(library_ids.len())
        );
        let mut query = self.db.query(&sql);
        for id in library_ids {
            query = query.bind(id.clone());
        }
        let row = query.bind(offset).fetch_optional(&self.db).await?;
        row.map(|row| Ok((row.get("owner_kind")?, row.get("owner_id")?)))
            .transpose()
    }
}
