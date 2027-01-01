//! The `titles_metadata` half of the catalog: provider-described titles held by
//! no library, the aliases that come with them, and the library items that link
//! to them. Port of `internal/catalog/titles.go`.

use super::store::{int_or_null, new_id, nullable, parse_list, str_or_null};
use super::tables::TitleTable;
use super::*;
use moss_platform::db;
use moss_platform::timestamp::Timestamp;
use std::collections::HashSet;

const TITLE_COLS: &str = "id, kind, provider, provider_id, parent_id, title, original_title, original_language, \
    year, date, runtime_s, status, overview, tagline, homepage, content_rating, adult, genres, keywords, \
    production_companies, production_countries, spoken_languages, networks, collection_name, \
    season_number, episode_number, poster_url, popularity, detailed, fetched_at";

fn valid_title_kind(kind: &str) -> bool {
    kind == TITLE_MOVIE || kind == TITLE_SERIES || kind == TITLE_SEASON || kind == TITLE_EPISODE
}

fn scan_title(row: &db::Row) -> Result<TitleMetadata> {
    let title = TitleMetadata {
        id: row.get("id")?,
        kind: row.get("kind")?,
        provider: row.get("provider")?,
        provider_id: row.get("provider_id")?,
        parent_id: nullable(row, "parent_id")?,
        title: row.get("title")?,
        original_title: nullable(row, "original_title")?,
        original_language: nullable(row, "original_language")?,
        year: row.get::<Option<i64>>("year")?.unwrap_or(0),
        date: nullable(row, "date")?,
        runtime_s: row.get::<Option<i64>>("runtime_s")?.unwrap_or(0),
        status: nullable(row, "status")?,
        overview: nullable(row, "overview")?,
        tagline: nullable(row, "tagline")?,
        homepage: nullable(row, "homepage")?,
        content_rating: nullable(row, "content_rating")?,
        adult: row.get("adult")?,
        genres: parse_list(row, "genres")?,
        keywords: parse_list(row, "keywords")?,
        production_companies: parse_list(row, "production_companies")?,
        production_countries: parse_list(row, "production_countries")?,
        spoken_languages: parse_list(row, "spoken_languages")?,
        networks: parse_list(row, "networks")?,
        collection_name: nullable(row, "collection_name")?,
        season_number: row.get::<Option<i64>>("season_number")?.unwrap_or(0),
        episode_number: row.get::<Option<i64>>("episode_number")?.unwrap_or(0),
        poster_url: nullable(row, "poster_url")?,
        popularity: row.get::<Option<f64>>("popularity")?.unwrap_or(0.0),
        detailed: row.get("detailed")?,
        fetched_at: Timestamp(row.get("fetched_at")?),
        aliases: Vec::new(),
    };
    Ok(title)
}

impl Store {
    /// Inserts `t`, or updates the row with the same provider and provider id,
    /// and fills `t.id`. A row from a search result does not overwrite a
    /// detailed row.
    pub async fn upsert_title_metadata(&self, t: &mut TitleMetadata) -> Result<()> {
        if !valid_title_kind(&t.kind)
            || t.provider.is_empty()
            || t.provider_id.is_empty()
            || t.title.is_empty()
        {
            return Err(Error::Message(
                "catalog: upsert title metadata: kind, provider, provider id and title are required"
                    .to_string(),
            ));
        }
        if t.fetched_at.is_zero() {
            t.fetched_at = Timestamp(self.now());
        }
        let mut tx = self.db.begin().await?;
        let mut existing = self.stored_title(&mut tx, t).await?;
        // On Postgres another writer can add the row after that read: this one
        // then waits for it, adds nothing, and updates the row instead.
        if existing.is_none() && !self.insert_title(&mut tx, t).await? {
            existing = self.stored_title(&mut tx, t).await?;
        }
        if let Some((id, detailed)) = existing {
            t.id = id;
            if detailed && !t.detailed {
                tx.query(&self.q("UPDATE titles_metadata SET popularity = ?, \
                         poster_url = COALESCE(poster_url, ?) WHERE id = ?"))
                    .bind(t.popularity)
                    .bind(str_or_null(&t.poster_url))
                    .bind(t.id.clone())
                    .execute_tx(&mut tx)
                    .await?;
            } else {
                tx.query(&self.q(
                        "UPDATE titles_metadata SET kind = ?, parent_id = ?, title = ?, \
                         original_title = ?, original_language = ?, year = ?, date = ?, runtime_s = ?, \
                         status = ?, overview = ?, tagline = ?, homepage = ?, content_rating = ?, adult = ?, \
                         genres = ?, keywords = ?, production_companies = ?, production_countries = ?, \
                         spoken_languages = ?, networks = ?, collection_name = ?, season_number = ?, \
                         episode_number = ?, poster_url = ?, popularity = ?, detailed = ?, fetched_at = ? \
                         WHERE id = ?",
                    ))
                    .bind(t.kind.clone())
                    .bind(str_or_null(&t.parent_id))
                    .bind(t.title.clone())
                    .bind(str_or_null(&t.original_title))
                    .bind(str_or_null(&t.original_language))
                    .bind(int_or_null(t.year))
                    .bind(str_or_null(&t.date))
                    .bind(int_or_null(t.runtime_s))
                    .bind(str_or_null(&t.status))
                    .bind(str_or_null(&t.overview))
                    .bind(str_or_null(&t.tagline))
                    .bind(str_or_null(&t.homepage))
                    .bind(str_or_null(&t.content_rating))
                    .bind(t.adult)
                    .bind(super::store::list_json(&t.genres))
                    .bind(super::store::list_json(&t.keywords))
                    .bind(super::store::list_json(&t.production_companies))
                    .bind(super::store::list_json(&t.production_countries))
                    .bind(super::store::list_json(&t.spoken_languages))
                    .bind(super::store::list_json(&t.networks))
                    .bind(str_or_null(&t.collection_name))
                    .bind(int_or_null(t.season_number))
                    .bind(int_or_null(t.episode_number))
                    .bind(str_or_null(&t.poster_url))
                    .bind(t.popularity)
                    .bind(t.detailed)
                    .bind(t.fetched_at.0)
                    .bind(t.id.clone())
                    .execute_tx(&mut tx)
                    .await?;
            }
        }
        if !t.detailed {
            let refs = self.title_refs(&mut tx, &t.id).await?;
            self.reindex(&mut tx, &refs).await?;
            tx.commit().await?;
            return Ok(());
        }
        tx.query(&self.q("DELETE FROM title_aliases WHERE title_id = ?"))
            .bind(t.id.clone())
            .execute_tx(&mut tx)
            .await?;
        for alias in &t.aliases {
            if alias.text.trim().is_empty() {
                continue;
            }
            tx.query(&self.q(
                "INSERT INTO title_aliases (title_id, language, country, type, text) VALUES (?, ?, ?, ?, ?)",
            ))
            .bind(t.id.clone())
            .bind(alias.language.clone())
            .bind(alias.country.clone())
            .bind(alias.r#type.clone())
            .bind(alias.text.clone())
            .execute_tx(&mut tx)
            .await?;
        }
        let refs = self.title_refs(&mut tx, &t.id).await?;
        self.reindex(&mut tx, &refs).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The id of the row with the provider and provider id of `t`, and whether
    /// it is detailed.
    async fn stored_title(
        &self,
        tx: &mut db::Tx,
        t: &TitleMetadata,
    ) -> Result<Option<(String, bool)>> {
        let row = tx
            .query(&self.q(
                "SELECT id, detailed FROM titles_metadata WHERE provider = ? AND provider_id = ?",
            ))
            .bind(t.provider.clone())
            .bind(t.provider_id.clone())
            .fetch_optional_tx(tx)
            .await?;
        Ok(match row {
            Some(row) => Some((row.get("id")?, row.get("detailed")?)),
            None => None,
        })
    }

    /// Inserts `t` and fills `t.id`, unless its provider and provider id have a
    /// row. Whether it was inserted.
    async fn insert_title(&self, tx: &mut db::Tx, t: &mut TitleMetadata) -> Result<bool> {
        if t.id.is_empty() {
            t.id = new_id();
        }
        let added = tx
            .query(&self.q(&format!(
                "INSERT INTO titles_metadata ({TITLE_COLS}) VALUES ({}) \
                     ON CONFLICT (provider, provider_id) DO NOTHING",
                super::store::placeholders(30)
            )))
            .bind(t.id.clone())
            .bind(t.kind.clone())
            .bind(t.provider.clone())
            .bind(t.provider_id.clone())
            .bind(str_or_null(&t.parent_id))
            .bind(t.title.clone())
            .bind(str_or_null(&t.original_title))
            .bind(str_or_null(&t.original_language))
            .bind(int_or_null(t.year))
            .bind(str_or_null(&t.date))
            .bind(int_or_null(t.runtime_s))
            .bind(str_or_null(&t.status))
            .bind(str_or_null(&t.overview))
            .bind(str_or_null(&t.tagline))
            .bind(str_or_null(&t.homepage))
            .bind(str_or_null(&t.content_rating))
            .bind(t.adult)
            .bind(super::store::list_json(&t.genres))
            .bind(super::store::list_json(&t.keywords))
            .bind(super::store::list_json(&t.production_companies))
            .bind(super::store::list_json(&t.production_countries))
            .bind(super::store::list_json(&t.spoken_languages))
            .bind(super::store::list_json(&t.networks))
            .bind(str_or_null(&t.collection_name))
            .bind(int_or_null(t.season_number))
            .bind(int_or_null(t.episode_number))
            .bind(str_or_null(&t.poster_url))
            .bind(t.popularity)
            .bind(t.detailed)
            .bind(t.fetched_at.0)
            .execute_tx(tx)
            .await?;
        Ok(added > 0)
    }

    /// The reindex set after a titles_metadata row changes: the row itself and
    /// every library item linked to it.
    async fn title_refs(&self, tx: &mut db::Tx, id: &str) -> Result<Vec<IndexRef>> {
        let mut refs = vec![IndexRef {
            kind: INDEX_TITLE.to_string(),
            id: id.to_string(),
            tree: false,
        }];
        if self.index.is_none() {
            return Ok(refs);
        }
        for (kind, table) in [
            (OWNER_MOVIE, TitleTable::Movies),
            (OWNER_SERIES, TitleTable::Series),
            (OWNER_EPISODE, TitleTable::Episodes),
        ] {
            let rows = tx
                .query(&self.q(&format!(
                    "SELECT id FROM {} WHERE metadata_id = ?",
                    table.as_sql()
                )))
                .bind(id.to_string())
                .fetch_all_tx(tx)
                .await;
            let Ok(rows) = rows else { continue };
            for row in &rows {
                if let Ok(item) = row.get::<String>("id") {
                    refs.push(IndexRef {
                        kind: kind.to_string(),
                        id: item,
                        tree: false,
                    });
                }
            }
        }
        Ok(refs)
    }

    /// One titles_metadata row with its aliases.
    pub async fn get_title_metadata(&self, id: &str) -> Result<TitleMetadata> {
        let row = self
            .db
            .query(&self.q(&format!(
                "SELECT {TITLE_COLS} FROM titles_metadata WHERE id = ?"
            )))
            .bind(id)
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else {
            return Err(Error::NotFound);
        };
        let mut title = scan_title(&row)?;
        let rows = self
            .db
            .query(
                &self.q("SELECT language, country, type, text FROM title_aliases \
                 WHERE title_id = ? ORDER BY language, country, text"),
            )
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        for row in &rows {
            title.aliases.push(TitleAlias {
                language: nullable(row, "language")?,
                country: nullable(row, "country")?,
                r#type: nullable(row, "type")?,
                text: row.get("text")?,
            });
        }
        Ok(title)
    }

    /// The row of `(provider, providerId)`.
    pub async fn title_metadata_by_provider(
        &self,
        provider: &str,
        provider_id: &str,
    ) -> Result<TitleMetadata> {
        let row = self
            .db
            .query(&self.q("SELECT id FROM titles_metadata WHERE provider = ? AND provider_id = ?"))
            .bind(provider)
            .bind(provider_id)
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else {
            return Err(Error::NotFound);
        };
        let id: String = row.get("id")?;
        self.get_title_metadata(&id).await
    }

    /// The library items linked to the metadata row `id`.
    pub async fn title_links(&self, id: &str) -> Result<Vec<TitleLink>> {
        let movie = crate::has_live_file_sql(&format!("'{OWNER_MOVIE}'"), "movies.id");
        let series = crate::series_has_live_file_sql("series.id");
        let rows = self
            .db
            .query(&self.q(&format!(
                "SELECT 'movie' AS kind, id, library_id, {movie} AS playable \
                 FROM movies WHERE metadata_id = ? \
                 UNION ALL SELECT 'series', id, library_id, {series} FROM series WHERE metadata_id = ? \
                 UNION ALL SELECT 'episode', e.id, s.library_id, TRUE FROM episodes e \
                 JOIN series s ON s.id = e.series_id \
                 WHERE e.metadata_id = ? AND e.has_file"
            )))
            .bind(id)
            .bind(id)
            .bind(id)
            .fetch_all(&self.db)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(TitleLink {
                owner_kind: row.get("kind")?,
                owner_id: row.get("id")?,
                library_id: row.get("library_id")?,
                playable: row.get("playable")?,
            });
        }
        Ok(out)
    }

    /// Points a movie, series, season or episode at a titles_metadata row
    /// (empty unlinks it) and stores `ids` (provider, external id) on the
    /// item in the same transaction, so a provider id is never stored on an
    /// item without its link. Returns the id of the row that holds the link:
    /// a movie or series whose library already holds the title is merged
    /// with that row into the older of the two ([`Store::join_title_tx`]),
    /// so the returned id can be the other row's.
    pub async fn link_metadata(
        &self,
        owner_kind: &str,
        owner_id: &str,
        metadata_id: &str,
        ids: &[(&str, &str)],
    ) -> Result<String> {
        let Some(table) = TitleTable::of_owner(owner_kind) else {
            return Err(Error::Message(format!(
                "catalog: link metadata: unknown owner kind {owner_kind:?}"
            )));
        };
        let mut refs = Vec::new();
        let mut tx = self.db.begin().await?;
        let row = tx
            .query(&self.q(&format!(
                "SELECT metadata_id{} FROM {} WHERE id = ?",
                if matches!(table, TitleTable::Movies | TitleTable::Series) {
                    ", library_id"
                } else {
                    ""
                },
                table.as_sql()
            )))
            .bind(owner_id.to_string())
            .fetch_optional_tx(&mut tx)
            .await?;
        let Some(row) = row else {
            return Err(Error::NotFound);
        };
        let previous: String = row
            .get::<Option<String>>("metadata_id")?
            .unwrap_or_default();
        // A library holds one row per title: linking a second one merges.
        let joined = if metadata_id.is_empty() {
            None
        } else {
            match table {
                TitleTable::Movies | TitleTable::Series => {
                    let library_id: String = row.get("library_id")?;
                    Some(
                        self.join_title_tx(&mut tx, table, owner_id, &library_id, metadata_id)
                            .await?,
                    )
                }
                TitleTable::Seasons | TitleTable::Episodes => None,
            }
        };
        let merged = joined.as_ref().is_some_and(|j| j.merged);
        let owner_id = joined.map_or_else(|| owner_id.to_string(), |j| j.id);
        let owner_id = owner_id.as_str();
        if owner_kind != OWNER_SEASON {
            refs.push(IndexRef {
                kind: owner_kind.to_string(),
                id: owner_id.to_string(),
                tree: false,
            });
        }
        tx.query(&self.q(&format!(
            "UPDATE {} SET metadata_id = ? WHERE id = ?",
            table.as_sql()
        )))
        .bind(str_or_null(metadata_id))
        .bind(owner_id.to_string())
        .execute_tx(&mut tx)
        .await?;
        for (provider, external_id) in ids {
            tx.query(&self.q(
                "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) \
                 VALUES (?, ?, ?, ?) \
                 ON CONFLICT (owner_kind, owner_id, provider) DO UPDATE SET external_id = excluded.external_id",
            ))
            .bind(owner_kind)
            .bind(owner_id.to_string())
            .bind(*provider)
            .bind(external_id.to_string())
            .execute_tx(&mut tx)
            .await?;
        }
        // A request made before the title was in the library monitors it
        // now.
        if !metadata_id.is_empty() && matches!(owner_kind, OWNER_MOVIE | OWNER_SERIES) {
            super::monitoring::monitor_requested_tx(&mut tx, table, owner_id).await?;
        }
        for id in [previous.as_str(), metadata_id] {
            if !id.is_empty() {
                refs.push(IndexRef {
                    kind: INDEX_TITLE.to_string(),
                    id: id.to_string(),
                    tree: false,
                });
            }
        }
        self.reindex(&mut tx, &refs).await?;
        self.touch_owner_libraries(&mut tx, owner_kind, owner_id)
            .await?;
        tx.commit().await?;
        if merged {
            self.merged();
        }
        Ok(owner_id.to_string())
    }

    /// Splits the movie and series titles_metadata rows fetched before the
    /// cutoff into the library items to refresh (linked rows) and the ids of
    /// unlinked rows.
    pub async fn stale_titles(&self, before: Timestamp) -> Result<(Vec<TitleLink>, Vec<String>)> {
        let rows = self
            .db
            .query(&self.q(
                "SELECT t.id, \
                 (SELECT m.id FROM movies m WHERE m.metadata_id = t.id ORDER BY m.id LIMIT 1) AS movie_id, \
                 (SELECT r.id FROM series r WHERE r.metadata_id = t.id ORDER BY r.id LIMIT 1) AS series_id \
                 FROM titles_metadata t WHERE t.kind IN (?, ?) AND t.fetched_at < ? ORDER BY t.id",
            ))
            .bind(TITLE_MOVIE)
            .bind(TITLE_SERIES)
            .bind(before.0)
            .fetch_all(&self.db)
            .await?;
        let mut linked = Vec::new();
        let mut unlinked = Vec::new();
        for row in &rows {
            let movie: Option<String> = row.get("movie_id")?;
            let series: Option<String> = row.get("series_id")?;
            if let Some(id) = movie {
                linked.push(TitleLink {
                    owner_kind: OWNER_MOVIE.to_string(),
                    owner_id: id,
                    library_id: String::new(),
                    playable: false,
                });
            } else if let Some(id) = series {
                linked.push(TitleLink {
                    owner_kind: OWNER_SERIES.to_string(),
                    owner_id: id,
                    library_id: String::new(),
                    playable: false,
                });
            } else {
                unlinked.push(row.get("id")?);
            }
        }
        Ok((linked, unlinked))
    }

    /// The cached titles no library holds and no request wants, with the
    /// bytes of their stored images (the title row's own art and its child
    /// rows' images: season posters, guide stills) and when each was last
    /// used (the later of its fetch and the last view of one of its images).
    pub async fn cache_titles(&self) -> Result<Vec<CachedTitle>> {
        let free = "t.kind IN (?, ?) AND t.parent_id IS NULL AND t.wanted = ? \
             AND NOT EXISTS (SELECT 1 FROM movies m WHERE m.metadata_id = t.id) \
             AND NOT EXISTS (SELECT 1 FROM series r WHERE r.metadata_id = t.id)";
        let rows = self
            .db
            .query(&self.q(&format!(
                "SELECT t.id, t.fetched_at FROM titles_metadata t WHERE {free} ORDER BY t.id"
            )))
            .bind(TITLE_MOVIE)
            .bind(TITLE_SERIES)
            .bind(false)
            .fetch_all(&self.db)
            .await?;
        let mut titles = std::collections::BTreeMap::new();
        for row in &rows {
            let id: String = row.get("id")?;
            titles.insert(
                id.clone(),
                CachedTitle {
                    id,
                    bytes: 0,
                    used_at: Timestamp(row.get("fetched_at")?),
                },
            );
        }
        let rows = self
            .db
            .query(&self.q(&format!(
                "SELECT g.id AS row_id, g.parent_id, i.size_bytes, i.last_viewed_at \
                 FROM images i JOIN titles_metadata g ON g.id = i.owner_id \
                 WHERE i.owner_kind = ? AND (g.id IN \
                 (SELECT t.id FROM titles_metadata t WHERE {free}) OR g.parent_id IN \
                 (SELECT t.id FROM titles_metadata t WHERE {free}))"
            )))
            .bind(OWNER_METADATA)
            .bind(TITLE_MOVIE)
            .bind(TITLE_SERIES)
            .bind(false)
            .bind(TITLE_MOVIE)
            .bind(TITLE_SERIES)
            .bind(false)
            .fetch_all(&self.db)
            .await?;
        for row in &rows {
            // A free title row has no parent; an image on it counts for it,
            // an image on a child row for the child's parent.
            let own: String = row.get("row_id")?;
            let id = if titles.contains_key(&own) {
                own
            } else {
                row.get::<Option<String>>("parent_id")?.unwrap_or_default()
            };
            let Some(title) = titles.get_mut(&id) else {
                continue;
            };
            title.bytes += row.get::<Option<i64>>("size_bytes")?.unwrap_or(0);
            if let Some(viewed) = row.get::<Option<i64>>("last_viewed_at")? {
                title.used_at = Timestamp(title.used_at.0.max(viewed));
            }
        }
        Ok(titles.into_values().collect())
    }

    /// Marks a title as wanted (or not): a request holds it even when no
    /// library does, so the sweep keeps it.
    pub async fn set_title_wanted(&self, id: &str, wanted: bool) -> Result<()> {
        let affected = self
            .db
            .query(&self.q("UPDATE titles_metadata SET wanted = ? WHERE id = ?"))
            .bind(wanted)
            .bind(id.to_string())
            .execute(&self.db)
            .await?;
        if affected == 0 {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    /// Which of `ids` have a titles_metadata row.
    pub async fn title_metadata_present(&self, ids: &[String]) -> Result<HashSet<String>> {
        if ids.is_empty() {
            return Ok(HashSet::new());
        }
        let sql = self.q(&format!(
            "SELECT id FROM titles_metadata WHERE id IN ({})",
            super::store::placeholders(ids.len())
        ));
        let query = ids
            .iter()
            .fold(self.db.query(&sql), |query, id| query.bind(id.clone()));
        let rows = query.fetch_all(&self.db).await?;
        rows.iter().map(|row| Ok(row.get("id")?)).collect()
    }

    /// Deletes titles_metadata rows that no library item links to and nobody
    /// wants, with their index entries. Returns how many it deleted and the
    /// files of the images that went with them (the row's own art and its
    /// child rows' images), for the caller to remove.
    pub async fn delete_title_metadata(&self, ids: &[String]) -> Result<DeletedTitles> {
        let mut out = DeletedTitles::default();
        for id in ids {
            let mut tx = self.db.begin().await?;
            // Its own art and the images of its child rows (season
            // posters, guide stills) go with it.
            let owners = "owner_kind = ? AND (owner_id = ? OR owner_id IN \
                 (SELECT id FROM titles_metadata WHERE parent_id = ?)) \
                 AND NOT EXISTS (SELECT 1 FROM movies WHERE metadata_id = ?) \
                 AND NOT EXISTS (SELECT 1 FROM series WHERE metadata_id = ?) \
                 AND NOT EXISTS (SELECT 1 FROM titles_metadata w WHERE w.id = ? AND w.wanted = ?)";
            let rows = tx
                .query(&self.q(&format!("SELECT file_path FROM images WHERE {owners}")))
                .bind(OWNER_METADATA)
                .bind(id.clone())
                .bind(id.clone())
                .bind(id.clone())
                .bind(id.clone())
                .bind(id.clone())
                .bind(true)
                .fetch_all_tx(&mut tx)
                .await
                .map_err(|e| Error::Message(format!("catalog: list title images: {e}")))?;
            let mut paths = Vec::new();
            for row in &rows {
                paths.push(row.get::<String>("file_path")?);
            }
            tx.query(&self.q(&format!("DELETE FROM images WHERE {owners}")))
                .bind(OWNER_METADATA)
                .bind(id.clone())
                .bind(id.clone())
                .bind(id.clone())
                .bind(id.clone())
                .bind(id.clone())
                .bind(true)
                .execute_tx(&mut tx)
                .await
                .map_err(|e| Error::Message(format!("catalog: delete title images: {e}")))?;
            let affected = tx
                .query(&self.q("DELETE FROM titles_metadata WHERE id = ? \
                     AND NOT EXISTS (SELECT 1 FROM movies WHERE metadata_id = ?) \
                     AND NOT EXISTS (SELECT 1 FROM series WHERE metadata_id = ?) \
                     AND wanted = ?"))
                .bind(id.clone())
                .bind(id.clone())
                .bind(id.clone())
                .bind(false)
                .execute_tx(&mut tx)
                .await
                .map_err(|e| Error::Message(format!("catalog: delete title metadata: {e}")))?;
            if affected > 0 {
                out.deleted += 1;
                out.image_paths.extend(paths);
            }
            self.reindex(
                &mut tx,
                &[IndexRef {
                    kind: INDEX_TITLE.to_string(),
                    id: id.clone(),
                    tree: false,
                }],
            )
            .await?;
            tx.commit().await?;
        }
        Ok(out)
    }
}

/// A cached title and what it costs, for the cache size cap.
#[derive(Debug, Clone)]
pub struct CachedTitle {
    /// The `titles_metadata` id.
    pub id: String,
    /// Bytes of the stored images of its guide rows.
    pub bytes: i64,
    /// When it was last fetched or one of its images was last viewed.
    pub used_at: Timestamp,
}

/// What [`Store::delete_title_metadata`] removed.
#[derive(Debug, Default)]
pub struct DeletedTitles {
    /// How many titles_metadata rows went.
    pub deleted: i64,
    /// Data-directory paths of the guide images whose rows went; the files stay
    /// until the caller removes them.
    pub image_paths: Vec<String>,
}
