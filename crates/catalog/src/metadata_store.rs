//! The catalog writes a metadata refresh and a scan perform: provider-derived
//! columns, external ids, provider payloads, images, credits, provider sync
//! marks, purging, and the file lookups the walk needs. Port of the write half
//! of `internal/catalog/metadata.go`, `credits.go` and the scan helpers of
//! `internal/catalog/videofiles.go`.

use std::collections::{BTreeMap, BTreeSet};

use super::monitoring::today;
use super::store::{
    int_or_null, list_json, new_id, placeholders, rating_score, scan_file, str_or_null, FILE_BATCH,
    FILE_COLS,
};
use super::tables::{OwnedTable, TitleTable};
use super::*;
use moss_platform::db;
use moss_platform::db::DbRef;
use moss_platform::timestamp::Timestamp;

/// One provider-derived column written by [`Store::apply_movie_metadata`].
type UpdateColumn<T> = (&'static str, fn(&T) -> db::Value);

fn movie_update_columns() -> Vec<UpdateColumn<MovieUpdate>> {
    vec![
        ("title", |u: &MovieUpdate| u.title.clone().into()),
        ("sort_title", |u: &MovieUpdate| u.sort_title.clone().into()),
        ("original_title", |u: &MovieUpdate| {
            str_or_null(&u.original_title)
        }),
        ("original_language", |u: &MovieUpdate| {
            str_or_null(&u.original_language)
        }),
        ("year", |u: &MovieUpdate| int_or_null(u.year)),
        ("release_date", |u: &MovieUpdate| {
            str_or_null(&u.release_date)
        }),
        ("in_cinemas_date", |u: &MovieUpdate| {
            str_or_null(&u.in_cinemas_date)
        }),
        ("digital_release_date", |u: &MovieUpdate| {
            str_or_null(&u.digital_release_date)
        }),
        ("physical_release_date", |u: &MovieUpdate| {
            str_or_null(&u.physical_release_date)
        }),
        ("runtime_s", |u: &MovieUpdate| int_or_null(u.runtime_s)),
        ("status", |u: &MovieUpdate| str_or_null(&u.status)),
        ("overview", |u: &MovieUpdate| str_or_null(&u.overview)),
        ("tagline", |u: &MovieUpdate| str_or_null(&u.tagline)),
        ("homepage", |u: &MovieUpdate| str_or_null(&u.homepage)),
        ("content_rating", |u: &MovieUpdate| {
            str_or_null(&u.content_rating)
        }),
        ("adult", |u: &MovieUpdate| u.adult.into()),
        ("ratings", |u: &MovieUpdate| str_or_null(&u.ratings)),
        ("genres", |u: &MovieUpdate| list_json(&u.genres)),
        ("keywords", |u: &MovieUpdate| list_json(&u.keywords)),
        ("production_companies", |u: &MovieUpdate| {
            list_json(&u.production_companies)
        }),
        ("production_countries", |u: &MovieUpdate| {
            list_json(&u.production_countries)
        }),
        ("spoken_languages", |u: &MovieUpdate| {
            list_json(&u.spoken_languages)
        }),
        ("collection_name", |u: &MovieUpdate| {
            str_or_null(&u.collection_name)
        }),
    ]
}

fn series_update_columns() -> Vec<UpdateColumn<SeriesUpdate>> {
    vec![
        ("title", |u: &SeriesUpdate| u.title.clone().into()),
        ("sort_title", |u: &SeriesUpdate| u.sort_title.clone().into()),
        ("original_title", |u: &SeriesUpdate| {
            str_or_null(&u.original_title)
        }),
        ("original_language", |u: &SeriesUpdate| {
            str_or_null(&u.original_language)
        }),
        ("year", |u: &SeriesUpdate| int_or_null(u.year)),
        ("first_air_date", |u: &SeriesUpdate| {
            str_or_null(&u.first_air_date)
        }),
        ("status", |u: &SeriesUpdate| str_or_null(&u.status)),
        ("overview", |u: &SeriesUpdate| str_or_null(&u.overview)),
        ("tagline", |u: &SeriesUpdate| str_or_null(&u.tagline)),
        ("homepage", |u: &SeriesUpdate| str_or_null(&u.homepage)),
        ("content_rating", |u: &SeriesUpdate| {
            str_or_null(&u.content_rating)
        }),
        ("adult", |u: &SeriesUpdate| u.adult.into()),
        ("ratings", |u: &SeriesUpdate| str_or_null(&u.ratings)),
        ("genres", |u: &SeriesUpdate| list_json(&u.genres)),
        ("keywords", |u: &SeriesUpdate| list_json(&u.keywords)),
        ("production_companies", |u: &SeriesUpdate| {
            list_json(&u.production_companies)
        }),
        ("production_countries", |u: &SeriesUpdate| {
            list_json(&u.production_countries)
        }),
        ("spoken_languages", |u: &SeriesUpdate| {
            list_json(&u.spoken_languages)
        }),
        ("networks", |u: &SeriesUpdate| list_json(&u.networks)),
    ]
}

fn episode_update_columns() -> Vec<UpdateColumn<EpisodeUpdate>> {
    vec![
        ("absolute_number", |u: &EpisodeUpdate| {
            int_or_null(u.absolute_number)
        }),
        ("title", |u: &EpisodeUpdate| u.title.clone().into()),
        ("overview", |u: &EpisodeUpdate| str_or_null(&u.overview)),
        ("air_date", |u: &EpisodeUpdate| str_or_null(&u.air_date)),
        ("runtime_s", |u: &EpisodeUpdate| int_or_null(u.runtime_s)),
    ]
}

fn valid_match_status(status: &str) -> bool {
    status == MATCH_UNMATCHED || status == MATCH_MATCHED || status == MATCH_MANUAL
}

/// The three writes of a metadata refresh share one shape: read the row's
/// locked fields, build the SET list, write it, reindex and (for titles that
/// live in a library) move the library stamp.
#[allow(clippy::too_many_arguments)]
async fn apply_update(
    store: &Store,
    table: TitleTable,
    id: &str,
    what: &str,
    status: &str,
    columns: Vec<(&'static str, db::Value)>,
    tail: Vec<(String, db::Value)>,
    refs: Vec<IndexRef>,
    touch: bool,
) -> Result<()> {
    if !valid_match_status(status) {
        return Err(Error::Message(format!(
            "catalog: {what}: invalid match status {status:?}"
        )));
    }
    let mut tx = store.db().begin().await?;
    let locked = match store.locked_fields(&mut tx, table, id, what).await? {
        Some(locked) => locked,
        None => return Err(Error::NotFound),
    };
    let now = store.now();
    let mut sets = vec![
        "match_status = ?".to_string(),
        "metadata_updated_at = ?".to_string(),
        "updated_at = ?".to_string(),
    ];
    let mut args = vec![
        db::Value::Text(status.to_string()),
        db::Value::I64(now),
        db::Value::I64(now),
    ];
    for (name, value) in columns {
        if locked.iter().any(|f| f == name) {
            continue;
        }
        sets.push(format!("{name} = ?"));
        args.push(value);
    }
    for (set, value) in tail {
        sets.push(set);
        args.push(value);
    }
    args.push(db::Value::Text(id.to_string()));
    let query = store.q(&format!(
        "UPDATE {} SET {} WHERE id = ?",
        table.as_sql(),
        sets.join(", ")
    ));
    let mut statement = tx.query(&query);
    for arg in args {
        statement = statement.bind(arg);
    }
    let affected = tx.execute(statement).await?;
    if affected == 0 {
        return Err(Error::NotFound);
    }
    store.reindex(&mut tx, &refs).await?;
    if touch {
        store.touch_row_library(&mut tx, table.into(), id).await?;
    }
    tx.commit().await?;
    Ok(())
}

impl Store {
    // --- movie metadata -------------------------------------------------

    /// Writes `u` over the movie's provider-derived columns except those named
    /// in its `locked_fields`, and stamps `metadata_updated_at`, `updated_at`
    /// and `match_status`.
    pub async fn apply_movie_metadata(&self, movie_id: &str, u: &MovieUpdate) -> Result<()> {
        let status = if u.match_status.is_empty() {
            MATCH_MATCHED
        } else {
            u.match_status.as_str()
        };
        if !valid_match_status(status) {
            return Err(Error::Message(format!(
                "catalog: apply movie metadata: invalid match status {status:?}"
            )));
        }
        let now = self.now();
        let mut tx = self.db.begin().await?;
        let row = tx
            .query(&self.q("SELECT locked_fields FROM movies WHERE id = ?"))
            .bind(movie_id)
            .fetch_optional_tx(&mut tx)
            .await?;
        let Some(row) = row else {
            return Err(Error::NotFound);
        };
        let locked: Vec<String> = match row.get::<Option<String>>("locked_fields")? {
            Some(raw) if !raw.is_empty() => serde_json::from_str(&raw).map_err(|e| {
                Error::Message(format!("catalog: apply movie metadata: locked fields: {e}"))
            })?,
            _ => Vec::new(),
        };
        let locked_has = |name: &str| locked.iter().any(|f| f == name);

        let mut sets = vec![
            "match_status = ?".to_string(),
            "metadata_updated_at = ?".to_string(),
            "updated_at = ?".to_string(),
        ];
        let mut args = vec![
            db::Value::Text(status.to_string()),
            db::Value::I64(now),
            db::Value::I64(now),
        ];
        for (name, value) in movie_update_columns() {
            if locked_has(name) {
                continue;
            }
            sets.push(format!("{name} = ?"));
            args.push(value(u));
        }
        if !locked_has("ratings") {
            sets.push("rating = ?".to_string());
            args.push(rating_score(&u.ratings));
        }
        if !locked_has("collection_name") {
            let collection_id =
                upsert_collection(&mut tx, self, movie_id, u.collection.as_ref(), now).await?;
            sets.push("collection_id = ?".to_string());
            args.push(collection_id);
        }
        args.push(db::Value::Text(movie_id.to_string()));
        let query = self.q(&format!(
            "UPDATE movies SET {} WHERE id = ?",
            sets.join(", ")
        ));
        let mut statement = tx.query(&query);
        for arg in args {
            statement = statement.bind(arg);
        }
        tx.execute(statement).await?;
        self.reindex(
            &mut tx,
            &[IndexRef {
                kind: OWNER_MOVIE.to_string(),
                id: movie_id.to_string(),
                tree: false,
            }],
        )
        .await?;
        self.touch_row_library(&mut tx, TitleTable::Movies.into(), movie_id)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Replaces the movie's locked field names.
    pub async fn set_locked_fields(&self, movie_id: &str, fields: &[String]) -> Result<()> {
        let affected = self
            .db
            .query(&self.q("UPDATE movies SET locked_fields = ?, updated_at = ? WHERE id = ?"))
            .bind(list_json(fields))
            .bind(self.now())
            .bind(movie_id.to_string())
            .execute(&self.db)
            .await?;
        expect_one(affected, "set locked fields")
    }

    /// Sets the movie's match status.
    pub async fn set_match_status(&self, movie_id: &str, status: &str) -> Result<()> {
        if !valid_match_status(status) {
            return Err(Error::Message(format!(
                "catalog: set match status: invalid status {status:?}"
            )));
        }
        self.set_match_status_row(
            TitleTable::Movies,
            OWNER_MOVIE,
            movie_id,
            status,
            "set match status",
        )
        .await
    }

    /// Records that a metadata lookup of the movie (`owner_kind`
    /// [`OWNER_MOVIE`]) or series ([`OWNER_SERIES`]) `id` ended without a
    /// match. Only the first time counts; it moves the library's stamp, so
    /// Home, which waits for this on an unmatched title, lists it at once.
    /// A title that is gone is no error.
    pub async fn mark_match_tried(&self, owner_kind: &str, id: &str) -> Result<()> {
        let table = match owner_kind {
            OWNER_MOVIE => TitleTable::Movies,
            OWNER_SERIES => TitleTable::Series,
            other => {
                return Err(Error::Message(format!(
                    "catalog: mark match tried: unknown kind {other:?}"
                )))
            }
        };
        let mut tx = self.db.begin().await?;
        let affected = tx
            .query(&self.q(&format!(
                "UPDATE {} SET match_tried_at = ? WHERE id = ? AND match_tried_at IS NULL",
                table.as_sql()
            )))
            .bind(self.now())
            .bind(id.to_string())
            .execute_tx(&mut tx)
            .await?;
        if affected > 0 {
            self.touch_row_library(&mut tx, table.into(), id).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn set_match_status_row(
        &self,
        table: TitleTable,
        owner_kind: &str,
        id: &str,
        status: &str,
        what: &str,
    ) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let affected = tx
            .query(&self.q(&format!(
                "UPDATE {} SET match_status = ?, updated_at = ? WHERE id = ?",
                table.as_sql()
            )))
            .bind(status)
            .bind(self.now())
            .bind(id.to_string())
            .execute_tx(&mut tx)
            .await?;
        expect_one(affected, what)?;
        self.reindex(
            &mut tx,
            &[IndexRef {
                kind: owner_kind.to_string(),
                id: id.to_string(),
                tree: false,
            }],
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    // --- external ids ---------------------------------------------------

    /// Inserts or replaces the id for `(owner, provider)`.
    pub async fn set_external_id(
        &self,
        owner_kind: &str,
        owner_id: &str,
        provider: &str,
        external_id: &str,
    ) -> Result<()> {
        self.db
            .query(&self.q(
                "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) \
                 VALUES (?, ?, ?, ?) \
                 ON CONFLICT (owner_kind, owner_id, provider) DO UPDATE SET external_id = excluded.external_id",
            ))
            .bind(owner_kind)
            .bind(owner_id.to_string())
            .bind(provider)
            .bind(external_id.to_string())
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The owner id holding `external_id` at `provider`, or [`Error::NotFound`].
    pub async fn find_by_external_id(
        &self,
        owner_kind: &str,
        provider: &str,
        external_id: &str,
    ) -> Result<String> {
        let row = self
            .db
            .query(&self.q(
                "SELECT owner_id FROM external_ids \
                 WHERE owner_kind = ? AND provider = ? AND external_id = ? ORDER BY owner_id LIMIT 1",
            ))
            .bind(owner_kind)
            .bind(provider)
            .bind(external_id.to_string())
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => Ok(row.get("owner_id")?),
            None => Err(Error::NotFound),
        }
    }

    // --- provider data --------------------------------------------------

    /// Replaces the owner's images of `image_kind` in one transaction.
    pub async fn replace_images(
        &self,
        owner_kind: &str,
        owner_id: &str,
        image_kind: &str,
        images: &[Image],
    ) -> Result<()> {
        let mut tx = self.db.begin().await?;
        tx.query(&self.q("DELETE FROM images WHERE owner_kind = ? AND owner_id = ? AND kind = ?"))
            .bind(owner_kind)
            .bind(owner_id.to_string())
            .bind(image_kind)
            .execute_tx(&mut tx)
            .await?;
        let now = self.now();
        for (i, img) in images.iter().enumerate() {
            // created_at is offset by 1ms per image so list_images (ordered by
            // created_at, then random id) keeps the caller's order.
            tx.query(&self.q(
                "INSERT INTO images (id, owner_kind, owner_id, kind, file_path, source_url, created_at, last_viewed_at, size_bytes) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            ))
            .bind(new_id())
            .bind(owner_kind)
            .bind(owner_id.to_string())
            .bind(image_kind)
            .bind(img.file_path.clone())
            .bind(str_or_null(&img.source_url))
            .bind(now + i as i64)
            .bind(img.last_viewed_at.map(|t| t.0))
            .bind(img.size_bytes)
            .execute_tx(&mut tx)
            .await?;
        }
        self.touch_owner_libraries(&mut tx, owner_kind, owner_id)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Stored stills with files.
    pub async fn stored_stills(&self) -> Result<Vec<Image>> {
        let rows = self.db.query(&self.q("SELECT id, owner_kind, owner_id, kind, file_path, source_url, created_at, last_viewed_at, size_bytes FROM images WHERE kind = ? AND file_path <> ''"))
            .bind(IMAGE_STILL).fetch_all(&self.db).await?;
        rows.iter()
            .map(|row| {
                Ok(Image {
                    id: row.get("id")?,
                    owner_kind: row.get("owner_kind")?,
                    owner_id: row.get("owner_id")?,
                    kind: row.get("kind")?,
                    file_path: row.get("file_path")?,
                    source_url: row.get::<Option<String>>("source_url")?.unwrap_or_default(),
                    created_at: Timestamp(row.get("created_at")?),
                    last_viewed_at: row.get::<Option<i64>>("last_viewed_at")?.map(Timestamp),
                    size_bytes: row.get("size_bytes")?,
                })
            })
            .collect()
    }

    /// Clears the stored file while retaining its source.
    pub async fn evict_image(&self, id: &str) -> Result<()> {
        self.db
            .query(&self.q("UPDATE images SET file_path = '', size_bytes = NULL WHERE id = ?"))
            .bind(id.to_string())
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Deletes all images of a kind and returns their paths.
    pub async fn delete_images_of_kind(&self, kind: &str) -> Result<Vec<String>> {
        let mut tx = self.db.begin().await?;
        let rows = tx
            .query(&self.q("SELECT file_path FROM images WHERE kind = ?"))
            .bind(kind)
            .fetch_all_tx(&mut tx)
            .await?;
        let paths = rows
            .iter()
            .map(|row| Ok(row.get("file_path")?))
            .collect::<Result<Vec<String>>>()?;
        tx.query(&self.q("DELETE FROM images WHERE kind = ?"))
            .bind(kind)
            .execute_tx(&mut tx)
            .await?;
        tx.commit().await?;
        Ok(paths)
    }

    /// Counts stored image files and known bytes by kind.
    pub async fn image_usage(&self) -> Result<Vec<(String, i64, i64)>> {
        let rows = self.db.query(&self.q("SELECT kind, COUNT(*) AS files, CAST(COALESCE(SUM(size_bytes), 0) AS BIGINT) AS bytes FROM images WHERE file_path <> '' GROUP BY kind ORDER BY kind")).fetch_all(&self.db).await?;
        rows.iter()
            .map(|row| Ok((row.get("kind")?, row.get("files")?, row.get("bytes")?)))
            .collect()
    }

    // --- provider sync --------------------------------------------------

    /// When `scope` of `provider`'s changes feed was last read; `None` when it
    /// never was.
    pub async fn provider_sync_at(&self, provider: &str, scope: &str) -> Result<Option<Timestamp>> {
        let row = self
            .db
            .query(
                &self.q("SELECT last_run_at FROM provider_sync WHERE provider = ? AND scope = ?"),
            )
            .bind(provider)
            .bind(scope)
            .fetch_optional(&self.db)
            .await?;
        Ok(row
            .map(|row| row.get::<i64>("last_run_at"))
            .transpose()?
            .map(Timestamp))
    }

    /// Records when `scope` of `provider`'s changes feed was read.
    pub async fn set_provider_sync_at(
        &self,
        provider: &str,
        scope: &str,
        at: Timestamp,
    ) -> Result<()> {
        self.db
            .query(&self.q(
                "INSERT INTO provider_sync (provider, scope, last_run_at) VALUES (?, ?, ?) \
                 ON CONFLICT (provider, scope) DO UPDATE SET last_run_at = excluded.last_run_at",
            ))
            .bind(provider)
            .bind(scope)
            .bind(at.0)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    // --- credits --------------------------------------------------------

    /// Atomically replaces one provider's credits for one owner. Returns each
    /// credited person once, with the photo URL now stored for them.
    pub async fn replace_credits(
        &self,
        kind: &str,
        id: &str,
        provider: &str,
        credits: &[Credit],
    ) -> Result<Vec<PersonPhoto>> {
        let mut people: Vec<PersonPhoto> = Vec::new();
        let mut tx = self.db.begin().await?;
        tx.query(
            &self.q("DELETE FROM credits WHERE owner_kind = ? AND owner_id = ? AND provider = ?"),
        )
        .bind(kind)
        .bind(id.to_string())
        .bind(provider)
        .execute_tx(&mut tx)
        .await?;
        for c in credits {
            if c.provider_id.is_empty() || (c.kind != "cast" && c.kind != "crew") {
                return Err(Error::Message("catalog: invalid credit".to_string()));
            }
            let person_id = new_id();
            tx.query(&self.q(
                "INSERT INTO people (id, provider, provider_id, name, original_name, gender, \
                 known_for_department, popularity, profile_url) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) \
                 ON CONFLICT (provider, provider_id) DO UPDATE SET name = excluded.name, \
                 original_name = excluded.original_name, gender = excluded.gender, \
                 known_for_department = excluded.known_for_department, \
                 popularity = excluded.popularity, profile_url = excluded.profile_url",
            ))
            .bind(person_id)
            .bind(provider)
            .bind(c.provider_id.clone())
            .bind(c.name.clone())
            .bind(c.original_name.clone())
            .bind(c.gender)
            .bind(c.known_for_department.clone())
            .bind(c.popularity)
            .bind(c.profile_url.clone())
            .execute_tx(&mut tx)
            .await?;
            let person = tx
                .query(&self.q("SELECT id FROM people WHERE provider = ? AND provider_id = ?"))
                .bind(provider)
                .bind(c.provider_id.clone())
                .fetch_one_tx(&mut tx)
                .await?;
            let person_id: String = person.get("id")?;
            // A person credited twice keeps the URL written last.
            match people.iter_mut().find(|p| p.person_id == person_id) {
                Some(seen) => seen.profile_url = c.profile_url.clone(),
                None => people.push(PersonPhoto {
                    person_id: person_id.clone(),
                    profile_url: c.profile_url.clone(),
                }),
            }
            tx.query(&self.q(
                "INSERT INTO credits (owner_kind, owner_id, provider, person_id, provider_credit_id, \
                 kind, character_name, department, job, billing_order, episode_count) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            ))
            .bind(kind)
            .bind(id.to_string())
            .bind(provider)
            .bind(person_id)
            .bind(c.credit_id.clone())
            .bind(c.kind.clone())
            .bind(c.character.clone())
            .bind(c.department.clone())
            .bind(c.job.clone())
            .bind(c.order)
            .bind(c.episode_count)
            .execute_tx(&mut tx)
            .await?;
        }
        // Only a title's own page shows these; an episode's come one by one.
        if matches!(kind, OWNER_MOVIE | OWNER_SERIES) {
            self.touch_owner_libraries(&mut tx, kind, id).await?;
        }
        tx.commit().await?;
        Ok(people)
    }

    // --- series and episode metadata ------------------------------------

    /// Writes `u` over the series' provider-derived columns except those named
    /// in its `locked_fields`.
    pub async fn apply_series_metadata(&self, series_id: &str, u: &SeriesUpdate) -> Result<()> {
        let status = if u.match_status.is_empty() {
            MATCH_MATCHED
        } else {
            u.match_status.as_str()
        };
        let locked = self
            .locked_fields_read(TitleTable::Series, series_id, "apply series metadata")
            .await?;
        let columns = series_update_columns()
            .into_iter()
            .map(|(name, value)| (name, value(u)))
            .collect();
        let mut tail = Vec::new();
        if !locked.iter().any(|f| f == "ratings") {
            tail.push(("rating = ?".to_string(), rating_score(&u.ratings)));
        }
        apply_update(
            self,
            TitleTable::Series,
            series_id,
            "apply series metadata",
            status,
            columns,
            tail,
            vec![IndexRef {
                kind: OWNER_SERIES.to_string(),
                id: series_id.to_string(),
                tree: true,
            }],
            true,
        )
        .await
    }

    /// Replaces the series' locked field names.
    pub async fn set_series_locked_fields(&self, series_id: &str, fields: &[String]) -> Result<()> {
        let affected = self
            .db
            .query(&self.q("UPDATE series SET locked_fields = ?, updated_at = ? WHERE id = ?"))
            .bind(list_json(fields))
            .bind(self.now())
            .bind(series_id.to_string())
            .execute(&self.db)
            .await?;
        expect_one(affected, "set series locked fields")
    }

    /// Sets the series' match status.
    pub async fn set_series_match_status(&self, series_id: &str, status: &str) -> Result<()> {
        if !valid_match_status(status) {
            return Err(Error::Message(format!(
                "catalog: set series match status: invalid status {status:?}"
            )));
        }
        self.set_match_status_row(
            TitleTable::Series,
            OWNER_SERIES,
            series_id,
            status,
            "set series match status",
        )
        .await
    }

    /// Writes `u` over the episode's provider-derived columns except those
    /// named in its `locked_fields`.
    pub async fn apply_episode_metadata(&self, episode_id: &str, u: &EpisodeUpdate) -> Result<()> {
        let status = if u.match_status.is_empty() {
            MATCH_MATCHED
        } else {
            u.match_status.as_str()
        };
        let columns = episode_update_columns()
            .into_iter()
            .map(|(name, value)| (name, value(u)))
            .collect();
        apply_update(
            self,
            TitleTable::Episodes,
            episode_id,
            "apply episode metadata",
            status,
            columns,
            Vec::new(),
            vec![IndexRef {
                kind: OWNER_EPISODE.to_string(),
                id: episode_id.to_string(),
                tree: false,
            }],
            false,
        )
        .await
    }

    /// Replaces the episode's locked field names.
    pub async fn set_episode_locked_fields(
        &self,
        episode_id: &str,
        fields: &[String],
    ) -> Result<()> {
        let affected = self
            .db
            .query(&self.q("UPDATE episodes SET locked_fields = ?, updated_at = ? WHERE id = ?"))
            .bind(list_json(fields))
            .bind(self.now())
            .bind(episode_id.to_string())
            .execute(&self.db)
            .await?;
        expect_one(affected, "set episode locked fields")
    }

    /// Sets the episode's match status.
    pub async fn set_episode_match_status(&self, episode_id: &str, status: &str) -> Result<()> {
        if !valid_match_status(status) {
            return Err(Error::Message(format!(
                "catalog: set episode match status: invalid status {status:?}"
            )));
        }
        self.set_match_status_row(
            TitleTable::Episodes,
            OWNER_EPISODE,
            episode_id,
            status,
            "set episode match status",
        )
        .await
    }

    /// Replaces a series' provider guide (every season and episode the provider
    /// lists, owned or not) with `seasons`. The guide is kept as season and
    /// episode rows of `titles_metadata` under the series' row, in the
    /// namespace `<provider>:guide`, so rows keep their id (and their image)
    /// across a refresh. Returns each episode's row id with its still URL, for
    /// the caller to download; empty when the series has no metadata row.
    pub async fn replace_series_guide(
        &self,
        series_id: &str,
        provider: &str,
        external_id: &str,
        seasons: &[GuideSeason],
    ) -> Result<GuideStored> {
        let row = self
            .db
            .query(&self.q("SELECT metadata_id FROM series WHERE id = ?"))
            .bind(series_id.to_string())
            .fetch_optional(&self.db)
            .await?;
        let parent: Option<String> = match row {
            Some(row) => row.get("metadata_id")?,
            None => None,
        };
        let Some(parent) = parent else {
            return Ok(GuideStored::default());
        };
        self.replace_title_guide(&parent, provider, external_id, seasons)
            .await
    }

    /// As [`Store::replace_series_guide`], for the `titles_metadata` series row
    /// `parent` itself, which a request may hold without any library.
    pub async fn replace_title_guide(
        &self,
        parent: &str,
        provider: &str,
        external_id: &str,
        seasons: &[GuideSeason],
    ) -> Result<GuideStored> {
        let parent = parent.to_string();
        let mut tx = self.db.begin().await?;
        let namespace = format!("{provider}:guide");
        let rows = tx
            .query(
                &self.q("SELECT id, provider, provider_id FROM titles_metadata \
                 WHERE parent_id = ? AND provider LIKE '%:guide'"),
            )
            .bind(parent.clone())
            .fetch_all_tx(&mut tx)
            .await?;
        let mut existing: BTreeMap<(String, String), String> = BTreeMap::new();
        for row in &rows {
            existing.insert(
                (row.get("provider")?, row.get("provider_id")?),
                row.get("id")?,
            );
        }
        let mut keep: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        let mut stills = Vec::new();
        let now = self.now();
        for season in seasons {
            let mut rows = vec![GuideRow {
                provider_id: format!("{external_id}/s{}", season.number),
                kind: TITLE_SEASON,
                season_number: season.number,
                number: 0,
                absolute: 0,
                title: if season.title.is_empty() {
                    format!("Season {}", season.number)
                } else {
                    season.title.clone()
                },
                overview: season.overview.clone(),
                date: season.air_date.clone(),
                runtime: 0,
                still: String::new(),
                large_still: String::new(),
            }];
            rows.extend(season.episodes.iter().map(|e| GuideRow {
                provider_id: format!("{external_id}/s{}e{}", season.number, e.number),
                kind: TITLE_EPISODE,
                season_number: season.number,
                number: e.number,
                absolute: e.absolute_number,
                title: if e.title.is_empty() {
                    format!("Episode {}", e.number)
                } else {
                    e.title.clone()
                },
                overview: e.overview.clone(),
                date: e.air_date.clone(),
                runtime: e.runtime_s,
                still: e.still_url.clone(),
                large_still: e.large_still_url.clone(),
            }));
            for row in rows {
                let GuideRow {
                    provider_id,
                    kind,
                    season_number,
                    number,
                    absolute,
                    title,
                    overview,
                    date,
                    runtime,
                    still,
                    large_still,
                } = row;
                let key = (namespace.clone(), provider_id.clone());
                let id = match existing.get(&key) {
                    Some(id) => id.clone(),
                    None => new_id(),
                };
                if !keep.insert(id.clone()) {
                    continue;
                }
                tx.query(&self.q("INSERT INTO titles_metadata \
                     (id, kind, provider, provider_id, parent_id, title, date, runtime_s, overview, \
                      season_number, episode_number, absolute_number, poster_url, detailed, fetched_at) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT (provider, provider_id) DO UPDATE SET \
                      parent_id = excluded.parent_id, title = excluded.title, date = excluded.date, \
                      runtime_s = excluded.runtime_s, overview = excluded.overview, \
                      season_number = excluded.season_number, episode_number = excluded.episode_number, \
                      absolute_number = excluded.absolute_number, poster_url = excluded.poster_url, \
                      fetched_at = excluded.fetched_at"))
                    .bind(id.clone())
                    .bind(kind)
                    .bind(namespace.clone())
                    .bind(provider_id)
                    .bind(parent.clone())
                    .bind(title)
                    .bind(str_or_null(&date))
                    .bind(int_or_null(runtime))
                    .bind(str_or_null(&overview))
                    .bind(season_number)
                    .bind(if kind == TITLE_SEASON { None } else { Some(number) })
                    .bind(if absolute == 0 { None } else { Some(absolute) })
                    .bind(str_or_null(&still))
                    .bind(true)
                    .bind(now)
                    .execute_tx(&mut tx)
                    .await?;
                if kind == TITLE_EPISODE && !still.is_empty() {
                    stills.push(GuideStill {
                        id,
                        thumb_url: still,
                        large_url: large_still,
                    });
                }
            }
        }
        let mut removed_paths = Vec::new();
        for id in existing.values().filter(|id| !keep.contains(*id)) {
            let rows = tx
                .query(
                    &self.q("SELECT file_path FROM images WHERE owner_kind = ? AND owner_id = ?"),
                )
                .bind(OWNER_METADATA)
                .bind(id.clone())
                .fetch_all_tx(&mut tx)
                .await?;
            for row in &rows {
                removed_paths.push(row.get::<String>("file_path")?);
            }
            tx.query(&self.q("DELETE FROM images WHERE owner_kind = ? AND owner_id = ?"))
                .bind(OWNER_METADATA)
                .bind(id.clone())
                .execute_tx(&mut tx)
                .await?;
            tx.query(&self.q("DELETE FROM titles_metadata WHERE id = ?"))
                .bind(id.clone())
                .execute_tx(&mut tx)
                .await?;
        }
        tx.commit().await?;
        Ok(GuideStored {
            stills,
            removed_paths,
        })
    }

    /// How many guide rows hang under a `titles_metadata` row.
    #[cfg(any(test, feature = "testing"))]
    pub async fn guide_rows_for_test(&self, parent: &str) -> Result<i64> {
        let row = self
            .db
            .query(&self.q("SELECT COUNT(*) AS n FROM titles_metadata \
                 WHERE parent_id = ? AND provider LIKE '%:guide'"))
            .bind(parent.to_string())
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => Ok(row.get("n")?),
            None => Ok(0),
        }
    }

    /// Every guide row under a `titles_metadata` row as (provider, season,
    /// episode, title); a season row has episode 0.
    #[cfg(any(test, feature = "testing"))]
    pub async fn guide_titles_for_test(
        &self,
        parent: &str,
    ) -> Result<Vec<(String, i64, i64, String)>> {
        let rows = self
            .db
            .query(
                &self.q("SELECT provider, season_number, episode_number, title \
                 FROM titles_metadata WHERE parent_id = ? AND provider LIKE '%:guide' \
                 ORDER BY season_number, episode_number"),
            )
            .bind(parent.to_string())
            .fetch_all(&self.db)
            .await?;
        let mut out = Vec::new();
        for row in &rows {
            out.push((
                row.get("provider")?,
                row.get::<Option<i64>>("season_number")?.unwrap_or(0),
                row.get::<Option<i64>>("episode_number")?.unwrap_or(0),
                row.get("title")?,
            ));
        }
        Ok(out)
    }

    /// The seasons of the guide stored under the series titles_metadata row
    /// `metadata_id` (by a refresh or `moss_metadata::Service::fetch_title_guide`),
    /// in number order, each as (number, name, episode count, air date,
    /// episodes with a file, episodes aired).
    /// Empty when no guide is stored.
    pub async fn title_guide_seasons(
        &self,
        metadata_id: &str,
    ) -> Result<Vec<(i64, String, i64, String, i64, i64)>> {
        let rows = self
            .db
            .query(&self.q(
                "SELECT kind, season_number, title, date FROM titles_metadata \
                 WHERE parent_id = ? AND provider LIKE '%:guide' AND kind IN (?, ?) \
                 ORDER BY season_number, episode_number",
            ))
            .bind(metadata_id.to_string())
            .bind(TITLE_SEASON)
            .bind(TITLE_EPISODE)
            .fetch_all(&self.db)
            .await?;
        let today = today();
        let mut out: Vec<(i64, String, i64, String, i64, i64)> = Vec::new();
        for row in &rows {
            let kind: String = row.get("kind")?;
            let number = row.get::<Option<i64>>("season_number")?.unwrap_or(0);
            let at = match out.iter().position(|s| s.0 == number) {
                Some(i) => i,
                None => {
                    out.push((number, String::new(), 0, String::new(), 0, 0));
                    out.len() - 1
                }
            };
            if kind == TITLE_SEASON {
                out[at].1 = row.get::<Option<String>>("title")?.unwrap_or_default();
                out[at].3 = row.get::<Option<String>>("date")?.unwrap_or_default();
            } else {
                out[at].2 += 1;
                let date = row.get::<Option<String>>("date")?.unwrap_or_default();
                if !date.is_empty() && date.get(..10).unwrap_or(&date) <= today.as_str() {
                    out[at].5 += 1;
                }
            }
        }
        out.sort_by_key(|s| s.0);
        Ok(out)
    }

    /// The seasons of the library series of `metadata_id` in `library_id`,
    /// from its own rows, so in its episode order, as
    /// [`Self::title_guide_seasons`] lists them. `None` when the title is
    /// not in the library or its series has no season yet.
    pub async fn library_seasons(
        &self,
        metadata_id: &str,
        library_id: &str,
    ) -> Result<Option<Vec<(i64, String, i64, String, i64, i64)>>> {
        let live = crate::episode_has_live_file_sql("e.id");
        let rows = self
            .db
            .query(&self.q(&format!(
                "SELECT s.number, s.title, s.air_date, COUNT(e.id) AS episodes, \
                 COUNT(CASE WHEN {live} THEN 1 END) AS available, \
                 COUNT(CASE WHEN e.air_date <> '' AND SUBSTR(e.air_date, 1, 10) <= ? THEN 1 END) AS aired \
                 FROM seasons s JOIN series r ON r.id = s.series_id \
                 LEFT JOIN episodes e ON e.season_id = s.id \
                 WHERE r.metadata_id = ? AND r.library_id = ? \
                 GROUP BY s.id, s.number, s.title, s.air_date ORDER BY s.number"
            )))
            .bind(today())
            .bind(metadata_id.to_string())
            .bind(library_id.to_string())
            .fetch_all(&self.db)
            .await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push((
                row.get::<i64>("number")?,
                row.get::<Option<String>>("title")?.unwrap_or_default(),
                row.get::<i64>("episodes")?,
                row.get::<Option<String>>("air_date")?.unwrap_or_default(),
                row.get::<i64>("available")?,
                row.get::<i64>("aired")?,
            ));
        }
        Ok(Some(out))
    }

    /// The `titles_metadata` row of a guide episode, when the series has one.
    pub async fn guide_episode_id(
        &self,
        series_id: &str,
        season: i64,
        number: i64,
    ) -> Result<Option<String>> {
        let row = self
            .db
            .query(&self.q("SELECT t.id FROM titles_metadata t \
                 WHERE t.parent_id = (SELECT metadata_id FROM series WHERE id = ?) \
                 AND t.provider LIKE '%:guide' AND t.kind = ? AND t.season_number = ? \
                 AND t.episode_number = ?"))
            .bind(series_id.to_string())
            .bind(TITLE_EPISODE)
            .bind(season)
            .bind(number)
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => Ok(Some(row.get("id")?)),
            None => Ok(None),
        }
    }

    /// The stored guide, seasons in number order with their episodes; empty when
    /// the series has never been refreshed against a provider.
    pub(crate) async fn series_guide_on(
        &self,
        db: &mut DbRef<'_>,
        series_id: &str,
    ) -> Result<Vec<GuideSeason>> {
        let rows = db
            .query(&self.q(
                "SELECT t.id, t.kind, t.season_number, t.episode_number, t.absolute_number, \
                 t.title, t.overview, t.date, t.runtime_s, \
                 (SELECT COUNT(*) FROM images i WHERE i.owner_kind = ? AND i.owner_id = t.id \
                  AND i.kind = ?) AS thumbs, \
                 (SELECT COUNT(*) FROM images i WHERE i.owner_kind = ? AND i.owner_id = t.id \
                  AND i.kind = ?) AS large_stills \
                 FROM titles_metadata t \
                 WHERE t.parent_id = (SELECT metadata_id FROM series WHERE id = ?) \
                 AND t.provider LIKE '%:guide' ORDER BY t.season_number, t.episode_number",
            ))
            .bind(OWNER_METADATA)
            .bind(IMAGE_THUMB)
            .bind(OWNER_METADATA)
            .bind(IMAGE_STILL)
            .bind(series_id.to_string())
            .fetch_all_on(db)
            .await?;
        let mut seasons: Vec<GuideSeason> = Vec::new();
        for row in &rows {
            let kind: String = row.get("kind")?;
            let number = row.get::<Option<i64>>("season_number")?.unwrap_or(0);
            if kind == TITLE_SEASON {
                seasons.push(GuideSeason {
                    number,
                    title: row.get("title")?,
                    overview: row.get::<Option<String>>("overview")?.unwrap_or_default(),
                    air_date: row.get::<Option<String>>("date")?.unwrap_or_default(),
                    ..GuideSeason::default()
                });
            }
        }
        for row in &rows {
            let kind: String = row.get("kind")?;
            if kind != TITLE_EPISODE {
                continue;
            }
            let number = row.get::<Option<i64>>("season_number")?.unwrap_or(0);
            if let Some(season) = seasons.iter_mut().find(|s| s.number == number) {
                season.episodes.push(GuideEpisode {
                    id: row.get("id")?,
                    number: row.get::<Option<i64>>("episode_number")?.unwrap_or(0),
                    absolute_number: row.get::<Option<i64>>("absolute_number")?.unwrap_or(0),
                    title: row.get("title")?,
                    overview: row.get::<Option<String>>("overview")?.unwrap_or_default(),
                    air_date: row.get::<Option<String>>("date")?.unwrap_or_default(),
                    runtime_s: row.get::<Option<i64>>("runtime_s")?.unwrap_or(0),
                    still_url: String::new(),
                    large_still_url: String::new(),
                    has_thumb: row.get::<i64>("thumbs")? > 0,
                    has_still: row.get::<i64>("large_stills")? > 0,
                });
            }
        }
        for season in &mut seasons {
            season.episode_count = season.episodes.len() as i64;
        }
        Ok(seasons)
    }

    /// The row's locked fields, or `None` when the row does not exist.
    async fn locked_fields(
        &self,
        tx: &mut db::Tx,
        table: TitleTable,
        id: &str,
        what: &str,
    ) -> Result<Option<Vec<String>>> {
        let row = tx
            .query(&self.q(&format!(
                "SELECT locked_fields FROM {} WHERE id = ?",
                table.as_sql()
            )))
            .bind(id.to_string())
            .fetch_optional_tx(tx)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        match row.get::<Option<String>>("locked_fields")? {
            Some(raw) if !raw.is_empty() => serde_json::from_str(&raw)
                .map(Some)
                .map_err(|e| Error::Message(format!("catalog: {what}: locked fields: {e}"))),
            _ => Ok(Some(Vec::new())),
        }
    }

    /// [`Store::locked_fields`] outside a transaction.
    async fn locked_fields_read(
        &self,
        table: TitleTable,
        id: &str,
        what: &str,
    ) -> Result<Vec<String>> {
        let mut tx = self.db.begin().await?;
        let out = self.locked_fields(&mut tx, table, id, what).await?;
        tx.rollback().await?;
        out.ok_or(Error::NotFound)
    }

    // --- files ----------------------------------------------------------

    /// The library root and the file's relative path for a live file, or
    /// [`Error::NotFound`].
    pub async fn locate(&self, id: &str) -> Result<(String, String)> {
        let row = self
            .db
            .query(&self.q("SELECT l.root_path, f.rel_path FROM video_files f \
                 JOIN libraries l ON l.id = f.library_id \
                 WHERE f.id = ? AND f.removed_at IS NULL"))
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else {
            return Err(Error::NotFound);
        };
        Ok((row.get("root_path")?, row.get("rel_path")?))
    }

    /// The library's files (removed ones included) at the given paths, keyed by
    /// path.
    pub async fn files_by_path(
        &self,
        library_id: &str,
        rels: &[String],
    ) -> Result<BTreeMap<String, VideoFile>> {
        let mut out = BTreeMap::new();
        for batch in rels.chunks(FILE_BATCH) {
            if batch.is_empty() {
                continue;
            }
            let query = self.q(&format!(
                "SELECT {} FROM video_files WHERE library_id = ? AND rel_path IN ({})",
                FILE_COLS,
                placeholders(batch.len())
            ));
            let mut statement = self.db.query(&query).bind(library_id.to_string());
            for rel in batch {
                statement = statement.bind(rel.clone());
            }
            for row in statement.fetch_all(&self.db).await? {
                let file = scan_file(&row)?;
                out.insert(file.rel_path.clone(), file);
            }
        }
        Ok(out)
    }

    /// The library's live files that were never probed, by path after `after`,
    /// and the count of all of them.
    pub async fn unprobed_files(
        &self,
        library_id: &str,
        after: &str,
        limit: i64,
    ) -> Result<(Vec<VideoFile>, i64)> {
        const LIVE: &str = "library_id = ? AND removed_at IS NULL AND probed_at IS NULL";
        let total: i64 = self
            .db
            .query(&self.q(&format!(
                "SELECT COUNT(*) AS n FROM video_files WHERE {LIVE}"
            )))
            .bind(library_id.to_string())
            .fetch_one(&self.db)
            .await?
            .get("n")?;
        let mut query =
            format!("SELECT id, rel_path, size, version FROM video_files WHERE {LIVE} AND rel_path > ? ORDER BY rel_path");
        if limit > 0 {
            query.push_str(" LIMIT ?");
        }
        let mut statement = self
            .db
            .query(&self.q(&query))
            .bind(library_id.to_string())
            .bind(after.to_string());
        if limit > 0 {
            statement = statement.bind(limit);
        }
        let mut files = Vec::new();
        for row in statement.fetch_all(&self.db).await? {
            files.push(VideoFile {
                id: row.get("id")?,
                rel_path: row.get("rel_path")?,
                size: row.get("size")?,
                version: row.get("version")?,
                ..VideoFile::default()
            });
        }
        Ok((files, total))
    }

    /// Deletes the library's files removed before `before`, then the titles and
    /// show rows they leave empty. A film or episode left with no file row at
    /// all is told to the hook in the same transaction
    /// ([`super::deletion::DeleteHook::purged`]); one with another file row,
    /// also a file that is only missing for now, is not. Returns how many
    /// files were purged.
    pub async fn purge_removed(&self, library_id: &str, before: Timestamp) -> Result<i64> {
        let mut tx = self.db.begin().await?;

        let rows = tx
            .query(&self.q(
                "SELECT id, owner_kind, owner_id, removed_at FROM owned_files \
                 WHERE library_id = ? AND removed_at IS NOT NULL AND removed_at < ?",
            ))
            .bind(library_id.to_string())
            .bind(before.0)
            .fetch_all_tx(&mut tx)
            .await?;
        let mut ids = BTreeSet::new();
        // Each owner, with how many of its files go.
        let mut purged: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut removed_at = 0;
        for row in &rows {
            ids.insert(row.get::<String>("id")?);
            *purged
                .entry((row.get("owner_kind")?, row.get("owner_id")?))
                .or_default() += 1;
            removed_at = removed_at.max(row.get::<i64>("removed_at")?);
        }

        for id in &ids {
            tx.query(&self.q("DELETE FROM video_files WHERE id = ?"))
                .bind(id.clone())
                .execute_tx(&mut tx)
                .await?;
        }
        let mut emptied = BTreeMap::new();
        for ((kind, id), files) in purged {
            if kind == OWNER_EPISODE {
                super::store::sync_has_file(&mut tx, &id).await?;
            }
            let left: i64 = tx
                .query(&self.q(
                    "SELECT COUNT(*) AS n FROM owned_files WHERE owner_kind = ? AND owner_id = ?",
                ))
                .bind(kind.clone())
                .bind(id.clone())
                .fetch_one_tx(&mut tx)
                .await?
                .get("n")?;
            if left == 0 {
                emptied.insert((kind, id), files);
            }
        }
        // Before the title rows go: they name what was lost.
        if let Some(hook) = &self.delete_hook {
            for (library_id, gone) in super::deletion::emptied(&mut tx, &emptied).await? {
                let purge = super::Purge {
                    library_id,
                    gone,
                    removed_at: Timestamp(removed_at),
                    at: Timestamp(self.now()),
                };
                hook.purged(&mut tx, &purge).await?;
            }
        }
        for (kind, id) in emptied.keys() {
            if kind != OWNER_MOVIE {
                continue;
            }
            for stmt in [
                "DELETE FROM credits WHERE owner_kind = ? AND owner_id = ?",
                "DELETE FROM external_ids WHERE owner_kind = ? AND owner_id = ?",
                "DELETE FROM images WHERE owner_kind = ? AND owner_id = ?",
                "DELETE FROM watch_progress WHERE owner_kind = ? AND owner_id = ?",
            ] {
                tx.query(&self.q(stmt))
                    .bind(kind.clone())
                    .bind(id.clone())
                    .execute_tx(&mut tx)
                    .await?;
            }
            tx.query(&self.q("DELETE FROM movies WHERE id = ?"))
                .bind(id.clone())
                .execute_tx(&mut tx)
                .await?;
        }

        // Shows: the purged episode files hand their owner rows to the emptied
        // chain. An episode goes only when it has no file row at all and no
        // provider lists it (unmatched); matched and manual episodes stay.
        // Episodes and their refs go first, then the season and its refs, then
        // the series and its refs.
        let mut affected: Vec<(String, String)> = Vec::new();
        for (kind, id) in emptied.keys() {
            if kind != OWNER_EPISODE {
                continue;
            }
            let row = tx
                .query(&self.q("SELECT season_id, series_id FROM episodes WHERE id = ?"))
                .bind(id.clone())
                .fetch_optional_tx(&mut tx)
                .await?;
            let Some(row) = row else { continue };
            affected.push((row.get("season_id")?, row.get("series_id")?));
        }
        for (season_id, series_id) in &affected {
            let episode_empty = format!(
                "SELECT e.id FROM episodes e \
                 WHERE e.season_id = ? AND NOT EXISTS ( \
                 SELECT 1 FROM {} f WHERE f.owner_kind = ?) \
                 AND e.match_status = 'unmatched'",
                crate::episode_files_sql("e.id")
            );
            let season_empty = "SELECT id FROM seasons WHERE id = ? AND NOT EXISTS ( \
                 SELECT 1 FROM episodes e WHERE e.season_id = seasons.id)";
            let series_empty = "SELECT id FROM series WHERE id = ? AND NOT EXISTS ( \
                 SELECT 1 FROM seasons se WHERE se.series_id = series.id)";
            let season = db::Value::Text(season_id.clone());
            let episode = db::Value::Text(OWNER_EPISODE.to_string());

            let mut steps: Vec<(String, Vec<db::Value>)> = Vec::new();
            for table in [
                OwnedTable::ExternalIds,
                OwnedTable::Images,
                OwnedTable::Credits,
            ] {
                steps.push((
                    format!(
                        "DELETE FROM {} WHERE owner_kind = ? AND owner_id IN ({episode_empty})",
                        table.as_sql()
                    ),
                    vec![
                        db::Value::Text(OWNER_EPISODE.to_string()),
                        season.clone(),
                        episode.clone(),
                    ],
                ));
            }
            steps.push((
                format!(
                    "DELETE FROM watch_progress WHERE owner_kind = ? AND owner_id IN ({episode_empty})"
                ),
                vec![episode.clone(), season.clone(), episode.clone()],
            ));
            steps.push((
                format!("DELETE FROM episodes WHERE id IN ({episode_empty})"),
                vec![season.clone(), episode.clone()],
            ));
            for table in [
                OwnedTable::ExternalIds,
                OwnedTable::Images,
                OwnedTable::Credits,
            ] {
                steps.push((
                    format!(
                        "DELETE FROM {} WHERE owner_kind = ? AND owner_id IN ({season_empty})",
                        table.as_sql()
                    ),
                    vec![db::Value::Text(OWNER_SEASON.to_string()), season.clone()],
                ));
            }
            steps.push((
                "DELETE FROM seasons WHERE id = ? AND NOT EXISTS ( \
                 SELECT 1 FROM episodes e WHERE e.season_id = seasons.id)"
                    .to_string(),
                vec![season],
            ));
            for table in [
                OwnedTable::ExternalIds,
                OwnedTable::Images,
                OwnedTable::Credits,
            ] {
                steps.push((
                    format!(
                        "DELETE FROM {} WHERE owner_kind = ? AND owner_id IN ({series_empty})",
                        table.as_sql()
                    ),
                    vec![
                        db::Value::Text(OWNER_SERIES.to_string()),
                        db::Value::Text(series_id.clone()),
                    ],
                ));
            }
            steps.push((
                "DELETE FROM series WHERE id = ? AND NOT EXISTS ( \
                 SELECT 1 FROM seasons se WHERE se.series_id = series.id)"
                    .to_string(),
                vec![db::Value::Text(series_id.clone())],
            ));
            for (sql, args) in steps {
                let mut statement = tx.query(&self.q(&sql));
                for arg in args {
                    statement = statement.bind(arg);
                }
                tx.execute(statement).await?;
            }
        }
        if self.index.is_some() && !ids.is_empty() {
            if let Some(index) = &self.index {
                index.prune_library(&mut tx, library_id).await?;
            }
        }
        self.touch_library(&mut tx, library_id).await?;
        tx.commit().await?;
        Ok(ids.len() as i64)
    }
}

/// Writes the provider's collection of the movie's library and returns its id,
/// or NULL when the provider names none.
async fn upsert_collection(
    tx: &mut db::Tx,
    store: &Store,
    movie_id: &str,
    reference: Option<&CollectionRef>,
    now: i64,
) -> Result<db::Value> {
    let Some(reference) = reference else {
        return Ok(db::Value::NullText);
    };
    if reference.provider_id.is_empty() {
        return Ok(db::Value::NullText);
    }
    let library_id: String = tx
        .query(&store.q("SELECT library_id FROM movies WHERE id = ?"))
        .bind(movie_id.to_string())
        .fetch_one_tx(tx)
        .await?
        .get("library_id")?;
    tx.query(&store.q(
        "INSERT INTO collections (id, library_id, provider, provider_id, name, overview, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?) \
         ON CONFLICT (library_id, provider, provider_id) DO UPDATE SET name = excluded.name, \
         overview = CASE WHEN excluded.overview IS NULL THEN collections.overview ELSE excluded.overview END",
    ))
    .bind(new_id())
    .bind(library_id.clone())
    .bind(reference.provider.clone())
    .bind(reference.provider_id.clone())
    .bind(reference.name.clone())
    .bind(str_or_null(&reference.overview))
    .bind(now)
    .execute_tx(tx)
    .await?;
    let id: String = tx
        .query(&store.q(
            "SELECT id FROM collections WHERE library_id = ? AND provider = ? AND provider_id = ?",
        ))
        .bind(library_id)
        .bind(reference.provider.clone())
        .bind(reference.provider_id.clone())
        .fetch_one_tx(tx)
        .await?
        .get("id")?;
    Ok(db::Value::Text(id))
}

fn expect_one(affected: u64, what: &str) -> Result<()> {
    if affected == 0 {
        return Err(Error::NotFound);
    }
    let _ = what;
    Ok(())
}

impl Store {}

/// One season or episode row of a guide, before it is stored.
struct GuideRow {
    provider_id: String,
    kind: &'static str,
    season_number: i64,
    number: i64,
    absolute: i64,
    title: String,
    overview: String,
    date: String,
    runtime: i64,
    still: String,
    large_still: String,
}
