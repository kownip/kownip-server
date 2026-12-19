//! The in-app search over the catalog: an index kept in step with every
//! catalog write, and the `GET /api/v1/search` endpoint that queries it. Port
//! of `internal/catalog/search`.
//!
//! The index is one table of entries (`search_docs`) with a full-text structure
//! beside it: an FTS5 table on SQLite, a weighted tsvector column on Postgres.
//! Text is folded before it reaches either, so both drivers match the same
//! tokens. The index is derived data: the package owns its schema, and rebuilds
//! it from the catalog when the schema version changes.
#![deny(unsafe_code)]

pub mod categories;
pub mod codes;
pub mod details;
pub mod http;
pub mod normalize;
pub mod online;
pub mod provider;
pub mod query;
pub mod tasks;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod http_tests;

#[cfg(test)]
mod tasks_tests;

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use moss_catalog::IndexRef;
use moss_platform::db::{self, Db, Row, Tx, Value};

pub use details::DetailsProvider;
pub use http::Handler;
pub use http::{Titles, DEFAULT_LIMIT, KIND_SETTING, MAX_LIMIT, MAX_QUERY_LEN, SETTINGS_GROUP};
pub use normalize::{compact, fold, telling_text, title_text, words};
pub use online::{
    Online, OnlinePolicy, OnlineProvider, OnlineResult, OnlineStore, ProviderError, ProviderStatus,
};
pub use query::{
    snippet, Cursor, Hit, Page, Query, Scope, Segment, KIND_EPISODE, KIND_LIBRARY, KIND_MOVIE,
    KIND_SERIES, TIER_EXACT, TIER_OTHER, TIER_TITLE_PREFIX, TIER_WORD_PREFIX,
};
pub use tasks::{Progress, Starter, JOB_KEY, JOB_KIND, KIND_REINDEX};

/// The shape of the index tables and of what goes into them. Bump it whenever
/// either changes: the next start drops the index and rebuilds it from the
/// catalog.
pub const SCHEMA_VERSION: &str = "4";

/// Bounds the ids in one `IN (...)` list.
pub const CHUNK: usize = 500;

/// An index failure.
#[derive(Debug, Error)]
pub enum Error {
    /// A database failure with the search context Go wrapped around it.
    #[error("{0}")]
    Message(String),
    /// A bare database failure.
    #[error(transparent)]
    Db(#[from] db::Error),
}

/// The result of an index operation.
pub type Result<T> = std::result::Result<T, Error>;

fn context(what: &str, error: impl std::fmt::Display) -> Error {
    Error::Message(format!("search: {what}: {error}"))
}

/// Which aliases are indexed: translations in languages (besides each title's
/// original language) and alternative titles of countries.
#[derive(Debug, Clone, Default)]
struct AliasFilter {
    languages: Vec<String>,
    countries: Vec<String>,
}

/// The default alias filter: the metadata language of the TMDB client (en-US).
const DEFAULT_ALIAS_LANGUAGES: &[&str] = &["en"];
/// The default alias filter's countries.
const DEFAULT_ALIAS_COUNTRIES: &[&str] = &["US"];

/// The search index. It implements [`moss_catalog::Indexer`].
pub struct Index {
    db: Db,
    pg: bool,
    alias: Mutex<AliasFilter>,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("search::Index")
            .field("postgres", &self.pg)
            .finish_non_exhaustive()
    }
}

impl Index {
    /// An index over `db`.
    pub fn new(db: Db) -> Index {
        Index {
            pg: db.is_postgres(),
            db,
            alias: Mutex::new(AliasFilter::default()),
        }
    }

    /// The database the index lives in.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Whether the index is on Postgres.
    pub fn is_postgres(&self) -> bool {
        self.pg
    }

    /// Sets which aliases are indexed: translations in `languages` (besides
    /// each title's original language) and alternative titles of `countries`.
    /// It applies to entries written from now on; reindex to apply it
    /// everywhere. Empty lists restore the defaults.
    pub fn set_alias_filter(&self, languages: &[String], countries: &[String]) {
        if let Ok(mut filter) = self.alias.lock() {
            filter.languages = languages.to_vec();
            filter.countries = countries.to_vec();
        }
    }

    /// The lists [`Index::set_alias_filter`] last set.
    pub fn alias_filter(&self) -> (Vec<String>, Vec<String>) {
        match self.alias.lock() {
            Ok(filter) => (filter.languages.clone(), filter.countries.clone()),
            Err(_) => (Vec::new(), Vec::new()),
        }
    }

    fn alias_sets(&self) -> (HashSet<String>, HashSet<String>) {
        let filter = self.alias.lock().map(|f| f.clone()).unwrap_or_default();
        let languages: Vec<String> = if filter.languages.is_empty() {
            DEFAULT_ALIAS_LANGUAGES
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            filter.languages
        };
        let countries: Vec<String> = if filter.countries.is_empty() {
            DEFAULT_ALIAS_COUNTRIES
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            filter.countries
        };
        (
            languages.into_iter().map(|v| v.to_lowercase()).collect(),
            countries.into_iter().map(|v| v.to_uppercase()).collect(),
        )
    }
}

// --- schema -----------------------------------------------------------------

const DOC_COLUMNS: &str = "
	kind           TEXT NOT NULL,
	ref_id         TEXT NOT NULL,
	library_id     TEXT NOT NULL,
	parent_id      TEXT,
	parent_title   TEXT,
	title          TEXT NOT NULL,
	sort_title     TEXT NOT NULL,
	year           INTEGER,
	season_number  INTEGER,
	episode_number INTEGER,
	searchable     INTEGER NOT NULL,
	norm_title     TEXT NOT NULL,
	compact_title  TEXT NOT NULL,
	title_words    TEXT NOT NULL,
	fields         TEXT NOT NULL,
	metadata_id    TEXT,              -- the titles_metadata row a library item links to
	discovery      INTEGER NOT NULL,  -- 1 for a titles_metadata row (library_id '')
	provider       TEXT,
	provider_id    TEXT,
	poster_url     TEXT,              -- the provider's image, for discovery rows
	UNIQUE (kind, ref_id)";

impl Index {
    fn create_statements(&self) -> Vec<String> {
        if self.pg {
            return vec![
                format!(
                    "CREATE TABLE search_docs (
				doc_id BIGSERIAL PRIMARY KEY,{DOC_COLUMNS},
				fts_title  TEXT NOT NULL DEFAULT '',
				fts_alt    TEXT NOT NULL DEFAULT '',
				fts_body   TEXT NOT NULL DEFAULT '',
				fts_parent TEXT NOT NULL DEFAULT '',
				tsv_title tsvector GENERATED ALWAYS AS (to_tsvector('simple', fts_title)) STORED,
				tsv tsvector GENERATED ALWAYS AS (
					setweight(to_tsvector('simple', fts_title), 'A') ||
					setweight(to_tsvector('simple', fts_alt), 'B') ||
					setweight(to_tsvector('simple', fts_body), 'C') ||
					setweight(to_tsvector('simple', fts_parent), 'D')) STORED)"
                ),
                "CREATE INDEX search_docs_tsv ON search_docs USING GIN (tsv)".to_string(),
                "CREATE INDEX search_docs_tsv_title ON search_docs USING GIN (tsv_title)".to_string(),
                "CREATE INDEX search_docs_library ON search_docs (library_id)".to_string(),
                "CREATE INDEX search_docs_metadata ON search_docs (metadata_id)".to_string(),
                "CREATE INDEX search_docs_sxe ON search_docs (season_number, episode_number)"
                    .to_string(),
                "CREATE INDEX search_docs_norm ON search_docs (kind, norm_title COLLATE \"C\")"
                    .to_string(),
                "CREATE INDEX search_docs_compact ON search_docs (kind, compact_title COLLATE \"C\")"
                    .to_string(),
            ];
        }
        vec![
            format!(
                "CREATE TABLE search_docs (
			doc_id INTEGER PRIMARY KEY,{DOC_COLUMNS})"
            ),
            "CREATE INDEX search_docs_library ON search_docs (library_id)".to_string(),
            "CREATE INDEX search_docs_metadata ON search_docs (metadata_id)".to_string(),
            "CREATE INDEX search_docs_sxe ON search_docs (season_number, episode_number)"
                .to_string(),
            "CREATE INDEX search_docs_norm ON search_docs (kind, norm_title)".to_string(),
            "CREATE INDEX search_docs_compact ON search_docs (kind, compact_title)".to_string(),
            // The rowid of a search_fts or search_title_fts row is the doc_id of
            // its entry. search_title_fts holds titles alone, so a title-only
            // match does not walk the doclists of every overview. Prefix indexes
            // keep 1-3 character type-ahead queries fast.
            "CREATE VIRTUAL TABLE search_fts USING fts5(
			title, alt_titles, body, extra, parent,
			tokenize = 'unicode61 remove_diacritics 2',
			prefix = '1 2 3')"
                .to_string(),
            "CREATE VIRTUAL TABLE search_title_fts USING fts5(
			title,
			tokenize = 'unicode61 remove_diacritics 2',
			prefix = '1 2 3')"
                .to_string(),
        ]
    }

    /// Creates the index tables if needed. When they are missing or were built
    /// by another [`SCHEMA_VERSION`] it (re)creates them and rebuilds the index
    /// from the catalog, and reports `rebuilt = true`.
    pub async fn ensure_schema(&self) -> Result<bool> {
        self.db
            .execute(
                "CREATE TABLE IF NOT EXISTS search_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
            )
            .await
            .map_err(|e| context("create meta", e))?;
        let version: Option<String> = match self
            .db
            .query("SELECT value FROM search_meta WHERE key = ?")
            .bind("schema_version")
            .fetch_optional(&self.db)
            .await
        {
            Ok(Some(row)) => Some(row.get::<String>("value")?),
            Ok(None) => None,
            Err(e) => return Err(context("read schema version", e)),
        };
        if version.as_deref() == Some(SCHEMA_VERSION) {
            return Ok(false);
        }

        let mut tx = self
            .db
            .begin()
            .await
            .map_err(|e| context("create schema", e))?;
        {
            let mut q = Querier(&mut tx);
            let mut drops = vec!["DROP TABLE IF EXISTS search_docs".to_string()];
            if !self.pg {
                drops.insert(0, "DROP TABLE IF EXISTS search_title_fts".to_string());
                drops.insert(0, "DROP TABLE IF EXISTS search_fts".to_string());
            }
            for statement in drops.iter().chain(self.create_statements().iter()) {
                q.execute(statement, &[])
                    .await
                    .map_err(|e| context("create schema", e))?;
            }
            fill(self, &mut q, true, None)
                .await
                .map_err(|e| context("create schema", e))?;
            q.execute(
                "INSERT INTO search_meta (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                &[Value::from("schema_version"), Value::from(SCHEMA_VERSION)],
            )
            .await
            .map_err(|e| context("write schema version", e))?;
        }
        tx.commit().await.map_err(|e| context("create schema", e))?;
        Ok(true)
    }
}

// --- documents --------------------------------------------------------------

/// One named piece of a title's text, kept so a hit can say where it matched
/// and show a snippet of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Field {
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "t")]
    text: String,
}

/// Field names, in the order a hit's matched Field is chosen.
pub const FIELD_TITLE: &str = "title";
/// See [`FIELD_TITLE`].
pub const FIELD_ORIGINAL_TITLE: &str = "original_title";
/// See [`FIELD_TITLE`].
pub const FIELD_ALIAS: &str = "alias";
/// See [`FIELD_TITLE`].
pub const FIELD_SERIES: &str = "series";
/// See [`FIELD_TITLE`].
pub const FIELD_TAGLINE: &str = "tagline";
/// See [`FIELD_TITLE`].
pub const FIELD_OVERVIEW: &str = "overview";
/// See [`FIELD_TITLE`].
pub const FIELD_GENRES: &str = "genres";
/// See [`FIELD_TITLE`].
pub const FIELD_KEYWORDS: &str = "keywords";
/// See [`FIELD_TITLE`].
pub const FIELD_COLLECTION: &str = "collection";
/// See [`FIELD_TITLE`].
pub const FIELD_COMPANIES: &str = "companies";
/// See [`FIELD_TITLE`].
pub const FIELD_NETWORKS: &str = "networks";
/// See [`FIELD_TITLE`].
pub const FIELD_YEAR: &str = "year";

/// One index entry.
#[derive(Debug, Clone, Default)]
struct Doc {
    kind: String,
    ref_id: String,
    library_id: String,
    parent_id: String,
    parent_title: String,
    title: String,
    sort_title: String,
    year: i64,
    season: i64,
    episode: i64,
    searchable: bool,
    fields: Vec<Field>,

    metadata_id: String, // library items: their titles_metadata row
    discovery: bool,     // a titles_metadata row rather than a library item
    provider: String,
    provider_id: String,
    poster_url: String,
    original_language: String, // picks which translated aliases are indexed

    // Full-text columns, folded.
    fts_title: String,
    fts_alt: String,
    fts_body: String,
    fts_extra: String,
    fts_parent: String,
}

impl Doc {
    fn add(&mut self, name: &str, text: &str) {
        if !text.trim().is_empty() {
            self.fields.push(Field {
                name: name.to_string(),
                text: text.to_string(),
            });
        }
    }

    /// Fills the full-text columns from the fields.
    fn finish(&mut self) {
        let mut alt: Vec<String> = Vec::new();
        let mut body: Vec<String> = Vec::new();
        let mut extra: Vec<String> = Vec::new();
        for f in &self.fields {
            match f.name.as_str() {
                FIELD_TITLE => self.fts_title = title_text(&f.text),
                FIELD_ORIGINAL_TITLE | FIELD_ALIAS => alt.push(title_text(&f.text)),
                FIELD_SERIES => self.fts_parent = title_text(&f.text),
                FIELD_TAGLINE | FIELD_OVERVIEW => body.push(telling_text(&f.text)),
                _ => extra.push(telling_text(&f.text)),
            }
        }
        self.fts_alt = alt.join(" ");
        self.fts_body = body.join(" ");
        self.fts_extra = extra.join(" ");
    }

    fn norm_title(&self) -> String {
        fold(&self.title)
    }
}

pub(crate) fn year_text(y: i64) -> String {
    if y == 0 {
        String::new()
    } else {
        y.to_string()
    }
}

/// Reads a JSON string list column and joins it, as Go's `joinList` did.
fn join_list(raw: Option<String>) -> String {
    let Some(raw) = raw else {
        return String::new();
    };
    if raw.is_empty() {
        return String::new();
    }
    match serde_json::from_str::<Vec<String>>(&raw) {
        Ok(list) => list.join(", "),
        Err(_) => String::new(),
    }
}

fn sort_key(sort_title: &str, title: &str) -> String {
    let key = fold(sort_title);
    if !key.is_empty() {
        return key;
    }
    fold(title)
}

/// `?, ?, ...` for `n` values.
fn placeholders(n: usize) -> String {
    let mut out = String::with_capacity(n.saturating_mul(3));
    for i in 0..n {
        if i > 0 {
            out.push_str(", ");
        }
        out.push('?');
    }
    out
}

fn text_args(ids: &[String]) -> Vec<Value> {
    ids.iter().map(Value::from).collect()
}

/// Go's `strings.EqualFold` for the values moss stores: a lowercase comparison.
fn equal_fold(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

// --- the querier ------------------------------------------------------------

/// Go's `querier` for the transaction the index writes in. Every index write
/// shares the caller's transaction, so a rolled back catalog write leaves no
/// trace in the index.
struct Querier<'a>(&'a mut Tx);

fn bind_all(mut query: db::Query, values: &[Value]) -> db::Query {
    for value in values {
        query = query.bind(value.clone());
    }
    query
}

impl Querier<'_> {
    async fn execute(
        &mut self,
        sql: &str,
        values: &[Value],
    ) -> std::result::Result<u64, db::Error> {
        let query = self.0.query(sql);
        bind_all(query, values).execute_tx(self.0).await
    }

    async fn fetch_all(
        &mut self,
        sql: &str,
        values: &[Value],
    ) -> std::result::Result<Vec<Row>, db::Error> {
        let query = self.0.query(sql);
        bind_all(query, values).fetch_all_tx(self.0).await
    }

    async fn fetch_one(
        &mut self,
        sql: &str,
        values: &[Value],
    ) -> std::result::Result<Row, db::Error> {
        let query = self.0.query(sql);
        bind_all(query, values).fetch_one_tx(self.0).await
    }
}

// --- loading ----------------------------------------------------------------

/// Reads the docs of the given ids of `kind`. Ids with no row are absent from
/// the result.
async fn load(index: &Index, q: &mut Querier<'_>, kind: &str, ids: &[String]) -> Result<Vec<Doc>> {
    let mut out = Vec::new();
    for part in ids.chunks(CHUNK) {
        let mut docs = load_chunk(index, q, kind, part)
            .await
            .map_err(|e| context(&format!("load {kind}"), e))?;
        out.append(&mut docs);
    }
    Ok(out)
}

async fn load_chunk(
    index: &Index,
    q: &mut Querier<'_>,
    kind: &str,
    ids: &[String],
) -> Result<Vec<Doc>> {
    let in_list = placeholders(ids.len());
    let query: String;
    let mut args: Vec<Value>;
    match kind {
        moss_catalog::INDEX_LIBRARY => {
            query = format!("SELECT id, name FROM libraries WHERE id IN ({in_list})");
            args = text_args(ids);
        }
        moss_catalog::OWNER_MOVIE => {
            query = format!(
                "SELECT m.id, m.library_id, m.title, m.sort_title, m.year, m.match_status,
			m.original_title, m.overview, m.tagline, m.genres, m.keywords, m.production_companies,
			m.collection_name, m.metadata_id, m.original_language,
			EXISTS (SELECT 1 FROM video_files f
				WHERE f.owner_kind = ? AND f.owner_id = m.id AND f.removed_at IS NULL)
			FROM movies m WHERE m.id IN ({in_list})"
            );
            args = vec![Value::from(moss_catalog::OWNER_MOVIE)];
            args.extend(text_args(ids));
        }
        moss_catalog::OWNER_SERIES => {
            query = format!(
                "SELECT s.id, s.library_id, s.title, s.sort_title, s.year, s.match_status,
			s.original_title, s.overview, s.tagline, s.genres, s.keywords, s.production_companies,
			s.networks, s.metadata_id, s.original_language,
			EXISTS (SELECT 1 FROM episodes e WHERE e.series_id = s.id AND EXISTS (
				SELECT 1 FROM video_files f
				WHERE f.owner_kind = ? AND f.owner_id = e.id AND f.removed_at IS NULL))
			FROM series s WHERE s.id IN ({in_list})"
            );
            args = vec![Value::from(moss_catalog::OWNER_EPISODE)];
            args.extend(text_args(ids));
        }
        moss_catalog::OWNER_EPISODE => {
            query = format!(
                "SELECT e.id, s.library_id, e.series_id, s.title, e.title, e.number, n.number,
			e.air_date, e.match_status,
			EXISTS (SELECT 1 FROM video_files f
				WHERE f.owner_kind = ? AND f.owner_id = e.id AND f.removed_at IS NULL)
			FROM episodes e
			JOIN series s ON s.id = e.series_id
			JOIN seasons n ON n.id = e.season_id
			WHERE e.id IN ({in_list})"
            );
            args = vec![Value::from(moss_catalog::OWNER_EPISODE)];
            args.extend(text_args(ids));
        }
        moss_catalog::INDEX_TITLE => {
            // Discovery entries: movie and series rows; seasons and episodes of
            // discovery series are not searchable.
            query = format!(
                "SELECT id, kind, provider, provider_id, title, year, original_title, original_language,
			overview, tagline, genres, keywords, production_companies, collection_name, networks, poster_url
			FROM titles_metadata WHERE kind IN (?, ?) AND id IN ({in_list})"
            );
            args = vec![
                Value::from(moss_catalog::TITLE_MOVIE),
                Value::from(moss_catalog::TITLE_SERIES),
            ];
            args.extend(text_args(ids));
        }
        other => {
            return Err(Error::Message(format!("unknown kind {other:?}")));
        }
    }
    let rows = q.fetch_all(&query, &args).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(scan_doc(kind, row)?);
    }
    add_aliases(index, q, &mut out).await?;
    for d in &mut out {
        d.finish();
    }
    Ok(out)
}

/// Adds the indexed aliases of each Doc's `titles_metadata` row (decision
/// Q19): translations in the configured languages or the title's original
/// language, and alternative titles of the configured countries.
async fn add_aliases(index: &Index, q: &mut Querier<'_>, docs: &mut [Doc]) -> Result<()> {
    let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, d) in docs.iter().enumerate() {
        let id = if d.discovery {
            d.ref_id.clone()
        } else {
            d.metadata_id.clone()
        };
        if !id.is_empty() {
            by_title.entry(id).or_default().push(i);
        }
    }
    if by_title.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = by_title.keys().cloned().collect();
    let query = format!(
        "SELECT title_id, language, country, text FROM title_aliases
		WHERE title_id IN ({}) ORDER BY title_id, language, country, text",
        placeholders(ids.len())
    );
    let rows = q.fetch_all(&query, &text_args(&ids)).await?;
    let (languages, countries) = index.alias_sets();
    for row in &rows {
        let id: String = row.get("title_id")?;
        let language: String = row.get("language")?;
        let country: String = row.get("country")?;
        let text: String = row.get("text")?;
        let Some(indices) = by_title.get(&id) else {
            continue;
        };
        for &i in indices {
            let d = &docs[i];
            let keep = (!language.is_empty()
                && (languages.contains(&language) || language == d.original_language))
                || (!country.is_empty() && countries.contains(&country));
            if keep && !equal_fold(&text, &d.title) {
                docs[i].add(FIELD_ALIAS, &text);
            }
        }
    }
    Ok(())
}

/// Reads one catalog row into a Doc.
fn scan_doc(kind: &str, row: &Row) -> Result<Doc> {
    let mut d = Doc {
        kind: kind.to_string(),
        ..Doc::default()
    };
    match kind {
        moss_catalog::INDEX_LIBRARY => {
            d.ref_id = row.get_index(0)?;
            d.title = row.get_index(1)?;
            d.library_id = d.ref_id.clone();
            d.sort_title = fold(&d.title);
            d.searchable = true;
            d.add(FIELD_TITLE, &d.title.clone());
        }
        moss_catalog::OWNER_MOVIE | moss_catalog::OWNER_SERIES => {
            d.ref_id = row.get_index(0)?;
            d.library_id = row.get_index(1)?;
            d.title = row.get_index(2)?;
            let sort_title: Option<String> = row.get_index(3)?;
            let year: Option<i64> = row.get_index(4)?;
            let matched: String = row.get_index(5)?;
            let original: Option<String> = row.get_index(6)?;
            let overview: Option<String> = row.get_index(7)?;
            let tagline: Option<String> = row.get_index(8)?;
            let genres: Option<String> = row.get_index(9)?;
            let keywords: Option<String> = row.get_index(10)?;
            let companies: Option<String> = row.get_index(11)?;
            let last: Option<String> = row.get_index(12)?;
            let metadata_id: Option<String> = row.get_index(13)?;
            let original_language: Option<String> = row.get_index(14)?;
            let live: bool = row.get_index(15)?;
            d.metadata_id = metadata_id.unwrap_or_default();
            d.original_language = original_language.unwrap_or_default();
            d.year = year.unwrap_or(0);
            d.sort_title = sort_key(&sort_title.unwrap_or_default(), &d.title.clone());
            d.searchable = live && matched != moss_catalog::MATCH_UNMATCHED;
            d.add(FIELD_TITLE, &d.title.clone());
            let original = original.unwrap_or_default();
            if !equal_fold(&original, &d.title.clone()) {
                d.add(FIELD_ORIGINAL_TITLE, &original);
            }
            d.add(FIELD_TAGLINE, &tagline.unwrap_or_default());
            d.add(FIELD_OVERVIEW, &overview.unwrap_or_default());
            d.add(FIELD_GENRES, &join_list(genres));
            d.add(FIELD_KEYWORDS, &join_list(keywords));
            if kind == moss_catalog::OWNER_MOVIE {
                d.add(FIELD_COLLECTION, &last.clone().unwrap_or_default());
            }
            d.add(FIELD_COMPANIES, &join_list(companies));
            if kind == moss_catalog::OWNER_SERIES {
                d.add(FIELD_NETWORKS, &join_list(last));
            }
            d.add(FIELD_YEAR, &year_text(d.year));
        }
        moss_catalog::OWNER_EPISODE => {
            d.ref_id = row.get_index(0)?;
            d.library_id = row.get_index(1)?;
            d.parent_id = row.get_index(2)?;
            d.parent_title = row.get_index(3)?;
            d.title = row.get_index(4)?;
            let episode: Option<i64> = row.get_index(5)?;
            let season: Option<i64> = row.get_index(6)?;
            let air: Option<String> = row.get_index(7)?;
            let matched: String = row.get_index(8)?;
            let live: bool = row.get_index(9)?;
            d.episode = episode.unwrap_or(0);
            d.season = season.unwrap_or(0);
            let air = air.unwrap_or_default();
            if air.len() >= 4 {
                d.year = air[..4].parse::<i64>().unwrap_or(0);
            }
            d.sort_title = fold(&d.title);
            d.searchable = live && matched != moss_catalog::MATCH_UNMATCHED;
            d.add(FIELD_TITLE, &d.title.clone());
            d.add(FIELD_SERIES, &d.parent_title.clone());
            d.add(FIELD_YEAR, &year_text(d.year));
        }
        moss_catalog::INDEX_TITLE => {
            d.ref_id = row.get_index(0)?;
            d.kind = row.get_index(1)?;
            d.provider = row.get_index(2)?;
            d.provider_id = row.get_index(3)?;
            d.title = row.get_index(4)?;
            let year: Option<i64> = row.get_index(5)?;
            let original: Option<String> = row.get_index(6)?;
            let original_language: Option<String> = row.get_index(7)?;
            let overview: Option<String> = row.get_index(8)?;
            let tagline: Option<String> = row.get_index(9)?;
            let genres: Option<String> = row.get_index(10)?;
            let keywords: Option<String> = row.get_index(11)?;
            let companies: Option<String> = row.get_index(12)?;
            let collection: Option<String> = row.get_index(13)?;
            let networks: Option<String> = row.get_index(14)?;
            let image: Option<String> = row.get_index(15)?;
            d.discovery = true;
            d.searchable = true;
            d.year = year.unwrap_or(0);
            d.original_language = original_language.unwrap_or_default();
            d.poster_url = image.unwrap_or_default();
            d.sort_title = fold(&d.title);
            d.add(FIELD_TITLE, &d.title.clone());
            let original = original.unwrap_or_default();
            if !equal_fold(&original, &d.title.clone()) {
                d.add(FIELD_ORIGINAL_TITLE, &original);
            }
            d.add(FIELD_TAGLINE, &tagline.unwrap_or_default());
            d.add(FIELD_OVERVIEW, &overview.unwrap_or_default());
            d.add(FIELD_GENRES, &join_list(genres));
            d.add(FIELD_KEYWORDS, &join_list(keywords));
            d.add(FIELD_COLLECTION, &collection.unwrap_or_default());
            d.add(FIELD_COMPANIES, &join_list(companies));
            d.add(FIELD_NETWORKS, &join_list(networks));
            d.add(FIELD_YEAR, &year_text(d.year));
        }
        other => {
            return Err(Error::Message(format!("unknown kind {other:?}")));
        }
    }
    Ok(d)
}

// --- writing ----------------------------------------------------------------

const UPSERT_COLUMNS: &str =
    "kind, ref_id, library_id, parent_id, parent_title, title, sort_title, year,
	season_number, episode_number, searchable, norm_title, compact_title, title_words, fields,
	metadata_id, discovery, provider, provider_id, poster_url";

const UPSERT_SET: &str = "library_id = excluded.library_id, parent_id = excluded.parent_id,
	parent_title = excluded.parent_title, title = excluded.title,
	sort_title = excluded.sort_title, year = excluded.year,
	season_number = excluded.season_number, episode_number = excluded.episode_number,
	searchable = excluded.searchable, norm_title = excluded.norm_title,
	compact_title = excluded.compact_title, title_words = excluded.title_words,
	fields = excluded.fields, metadata_id = excluded.metadata_id, discovery = excluded.discovery,
	provider = excluded.provider, provider_id = excluded.provider_id, poster_url = excluded.poster_url";

fn null_text(value: &str) -> Value {
    if value.is_empty() {
        Value::NullText
    } else {
        Value::Text(value.to_string())
    }
}

fn null_int(value: i64) -> Value {
    if value == 0 {
        Value::NullI64
    } else {
        Value::I64(value)
    }
}

fn bool_int(value: bool) -> Value {
    Value::I64(i64::from(value))
}

/// Inserts or replaces `d`'s entry. On Postgres the full-text columns live in
/// `search_docs` and go in the same statement; on SQLite they go to the FTS
/// tables under the entry's `doc_id`.
async fn write(index: &Index, q: &mut Querier<'_>, d: &Doc, fresh: bool) -> Result<()> {
    let fields = serde_json::to_string(&d.fields).map_err(|e| Error::Message(e.to_string()))?;
    let norm = d.norm_title();
    let mut values = vec![
        Value::from(d.kind.clone()),
        Value::from(d.ref_id.clone()),
        Value::from(d.library_id.clone()),
        null_text(&d.parent_id),
        null_text(&d.parent_title),
        Value::from(d.title.clone()),
        Value::from(d.sort_title.clone()),
        null_int(d.year),
        null_int(d.season),
        null_int(d.episode),
        bool_int(d.searchable),
        Value::from(norm.clone()),
        Value::from(compact(&norm)),
        Value::from(format!(" {} ", d.fts_title)),
        Value::from(fields),
        null_text(&d.metadata_id),
        bool_int(d.discovery),
        null_text(&d.provider),
        null_text(&d.provider_id),
        null_text(&d.poster_url),
    ];

    if index.pg {
        values.push(Value::from(d.fts_title.clone()));
        values.push(Value::from(d.fts_alt.clone()));
        values.push(Value::from(
            format!("{} {}", d.fts_body, d.fts_extra).trim().to_string(),
        ));
        values.push(Value::from(d.fts_parent.clone()));
        let sql = format!(
            "INSERT INTO search_docs ({UPSERT_COLUMNS},
			fts_title, fts_alt, fts_body, fts_parent)
			VALUES ({})
			ON CONFLICT (kind, ref_id) DO UPDATE SET {UPSERT_SET},
				fts_title = excluded.fts_title, fts_alt = excluded.fts_alt,
				fts_body = excluded.fts_body, fts_parent = excluded.fts_parent
			RETURNING doc_id",
            placeholders(values.len())
        );
        if let Err(e) = q.fetch_one(&sql, &values).await {
            return Err(context(&format!("write {} {}", d.kind, d.ref_id), e));
        }
        return Ok(());
    }

    let sql = format!(
        "INSERT INTO search_docs ({UPSERT_COLUMNS})
		VALUES ({})
		ON CONFLICT (kind, ref_id) DO UPDATE SET {UPSERT_SET}
		RETURNING doc_id",
        placeholders(values.len())
    );
    let row = match q.fetch_one(&sql, &values).await {
        Ok(row) => row,
        Err(e) => return Err(context(&format!("write {} {}", d.kind, d.ref_id), e)),
    };
    let doc_id: i64 = match row.get_index(0) {
        Ok(id) => id,
        Err(e) => return Err(context(&format!("write {} {}", d.kind, d.ref_id), e)),
    };
    let id_value = [Value::I64(doc_id)];
    if !fresh {
        if let Err(e) = q
            .execute("DELETE FROM search_fts WHERE rowid = ?", &id_value)
            .await
        {
            return Err(context(&format!("write {} {}", d.kind, d.ref_id), e));
        }
        if let Err(e) = q
            .execute("DELETE FROM search_title_fts WHERE rowid = ?", &id_value)
            .await
        {
            return Err(context(&format!("write {} {}", d.kind, d.ref_id), e));
        }
    }
    if let Err(e) = q
        .execute(
            "INSERT INTO search_fts (rowid, title, alt_titles, body, extra, parent)
			VALUES (?, ?, ?, ?, ?, ?)",
            &[
                Value::I64(doc_id),
                Value::from(d.fts_title.clone()),
                Value::from(d.fts_alt.clone()),
                Value::from(d.fts_body.clone()),
                Value::from(d.fts_extra.clone()),
                Value::from(d.fts_parent.clone()),
            ],
        )
        .await
    {
        return Err(context(&format!("write {} {}", d.kind, d.ref_id), e));
    }
    if let Err(e) = q
        .execute(
            "INSERT INTO search_title_fts (rowid, title) VALUES (?, ?)",
            &[Value::I64(doc_id), Value::from(d.fts_title.clone())],
        )
        .await
    {
        return Err(context(&format!("write {} {}", d.kind, d.ref_id), e));
    }
    Ok(())
}

/// A SQLite full-text table of the index; its rowid is the entry's `doc_id`.
#[derive(Debug, Clone, Copy)]
enum FtsTable {
    Search,
    SearchTitle,
}

impl FtsTable {
    const fn as_sql(self) -> &'static str {
        match self {
            Self::Search => "search_fts",
            Self::SearchTitle => "search_title_fts",
        }
    }
}

/// Removes the entries that match `where` (a condition on `search_docs`) from
/// the index.
async fn delete_where(
    index: &Index,
    q: &mut Querier<'_>,
    condition: &str,
    values: &[Value],
) -> Result<()> {
    if !index.pg {
        for table in [FtsTable::Search, FtsTable::SearchTitle] {
            let sql = format!(
                "DELETE FROM {} WHERE rowid IN
				(SELECT doc_id FROM search_docs WHERE {condition})",
                table.as_sql()
            );
            q.execute(&sql, values)
                .await
                .map_err(|e| context("delete", e))?;
        }
    }
    q.execute(
        &format!("DELETE FROM search_docs WHERE {condition}"),
        values,
    )
    .await
    .map_err(|e| context("delete", e))?;
    Ok(())
}

/// Writes `docs` and deletes the entries of the ids that have no Doc.
async fn sync(
    index: &Index,
    q: &mut Querier<'_>,
    kind: &str,
    ids: &[String],
    docs: &[Doc],
) -> Result<()> {
    let found: HashSet<&str> = docs.iter().map(|d| d.ref_id.as_str()).collect();
    for d in docs {
        write(index, q, d, false).await?;
    }
    for id in ids {
        if found.contains(id.as_str()) {
            continue;
        }
        delete_where(
            index,
            q,
            "kind = ? AND ref_id = ?",
            &[Value::from(kind), Value::from(id.clone())],
        )
        .await?;
    }
    Ok(())
}

// --- moss_catalog::Indexer --------------------------------------------------------

#[async_trait]
impl moss_catalog::Indexer for Index {
    /// Rewrites the entries of `refs`. A refreshed episode also refreshes its
    /// series, which is searchable only while one of its episodes has a live
    /// file.
    async fn reindex(&self, tx: &mut Tx, refs: &[IndexRef]) -> moss_catalog::Result<()> {
        inner(self, tx, refs)
            .await
            .map_err(|e| moss_catalog::Error::Index(e.to_string()))
    }

    async fn drop_library(&self, tx: &mut Tx, library_id: &str) -> moss_catalog::Result<()> {
        let mut q = Querier(tx);
        delete_where(
            self,
            &mut q,
            "library_id = ?",
            &[Value::from(library_id.to_string())],
        )
        .await
        .map_err(|e| moss_catalog::Error::Index(e.to_string()))
    }

    /// Deletes the library's entries whose catalog rows are gone.
    async fn prune_library(&self, tx: &mut Tx, library_id: &str) -> moss_catalog::Result<()> {
        let mut q = Querier(tx);
        delete_where(
            self,
            &mut q,
            "library_id = ? AND (
		(kind = ? AND NOT EXISTS (SELECT 1 FROM movies m WHERE m.id = search_docs.ref_id)) OR
		(kind = ? AND NOT EXISTS (SELECT 1 FROM series s WHERE s.id = search_docs.ref_id)) OR
		(kind = ? AND NOT EXISTS (SELECT 1 FROM episodes e WHERE e.id = search_docs.ref_id)))",
            &[
                Value::from(library_id.to_string()),
                Value::from(moss_catalog::OWNER_MOVIE),
                Value::from(moss_catalog::OWNER_SERIES),
                Value::from(moss_catalog::OWNER_EPISODE),
            ],
        )
        .await
        .map_err(|e| moss_catalog::Error::Index(e.to_string()))
    }

    /// A subquery of the ids of the library's titles of `owner_kind` whose
    /// title matches `search` by token prefix. A search with no letters or
    /// digits matches nothing.
    fn title_match(
        &self,
        owner_kind: &str,
        library_id: &str,
        search: &str,
    ) -> (String, Vec<String>) {
        let tokens = words(&fold(search)); // SxxEyy is plain text here
        if tokens.is_empty() {
            return (
                "SELECT ref_id FROM search_docs WHERE 1 = 0".to_string(),
                Vec::new(),
            );
        }
        if self.pg {
            return (
                "SELECT ref_id FROM search_docs
			WHERE tsv_title @@ to_tsquery('simple', ?) AND kind = ? AND library_id = ?"
                    .to_string(),
                vec![
                    query::ts_query(&tokens, ""),
                    owner_kind.to_string(),
                    library_id.to_string(),
                ],
            );
        }
        (
            "SELECT d.ref_id FROM search_title_fts JOIN search_docs d ON d.doc_id = search_title_fts.rowid
		WHERE search_title_fts MATCH ? AND d.kind = ? AND d.library_id = ?"
                .to_string(),
            vec![
                query::fts_match(&tokens, "title"),
                owner_kind.to_string(),
                library_id.to_string(),
            ],
        )
    }
}

/// The body of [`moss_catalog::Indexer::reindex`], in the search's own error type.
async fn inner(index: &Index, tx: &mut Tx, refs: &[IndexRef]) -> Result<()> {
    let mut q = Querier(tx);
    let mut ids: HashMap<String, Vec<String>> = HashMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut add = |kind: &str, id: &str, ids: &mut HashMap<String, Vec<String>>| {
        if id.is_empty() || !seen.insert((kind.to_string(), id.to_string())) {
            return;
        }
        ids.entry(kind.to_string())
            .or_default()
            .push(id.to_string());
    };
    for r in refs {
        add(&r.kind, &r.id, &mut ids);
        if r.kind == moss_catalog::OWNER_SERIES && r.tree {
            let eps = episode_ids(&mut q, &r.id).await?;
            for id in eps {
                add(moss_catalog::OWNER_EPISODE, &id, &mut ids);
            }
        }
    }
    if let Some(eps) = ids.get(moss_catalog::OWNER_EPISODE).cloned() {
        if !eps.is_empty() {
            let docs = load(index, &mut q, moss_catalog::OWNER_EPISODE, &eps).await?;
            sync(index, &mut q, moss_catalog::OWNER_EPISODE, &eps, &docs).await?;
            for d in &docs {
                add(moss_catalog::OWNER_SERIES, &d.parent_id, &mut ids);
            }
        }
    }
    for kind in [
        moss_catalog::INDEX_LIBRARY,
        moss_catalog::OWNER_MOVIE,
        moss_catalog::OWNER_SERIES,
    ] {
        let Some(list) = ids.get(kind).cloned() else {
            continue;
        };
        if list.is_empty() {
            continue;
        }
        let docs = load(index, &mut q, kind, &list).await?;
        sync(index, &mut q, kind, &list, &docs).await?;
    }
    if let Some(titles) = ids.get(moss_catalog::INDEX_TITLE).cloned() {
        if !titles.is_empty() {
            let docs = load(index, &mut q, moss_catalog::INDEX_TITLE, &titles).await?;
            let found: HashSet<&str> = docs.iter().map(|d| d.ref_id.as_str()).collect();
            for d in &docs {
                write(index, &mut q, d, false).await?;
            }
            for id in &titles {
                if !found.contains(id.as_str()) {
                    delete_where(
                        index,
                        &mut q,
                        "discovery = 1 AND ref_id = ?",
                        &[Value::from(id.clone())],
                    )
                    .await?;
                }
            }
        }
    }
    Ok(())
}

async fn episode_ids(q: &mut Querier<'_>, series_id: &str) -> Result<Vec<String>> {
    ids(
        q,
        "SELECT id FROM episodes WHERE series_id = ?",
        &[Value::from(series_id.to_string())],
    )
    .await
}

async fn ids(q: &mut Querier<'_>, query: &str, values: &[Value]) -> Result<Vec<String>> {
    let rows = q
        .fetch_all(query, values)
        .await
        .map_err(|e| context("list ids", e))?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        out.push(row.get_index::<String>(0)?);
    }
    Ok(out)
}

// --- rebuild ----------------------------------------------------------------

impl Index {
    /// Replaces the whole index with entries built from the catalog, in one
    /// transaction, so searches see the old index until it commits. `progress`,
    /// when set, is called after each batch with the entries written so far and
    /// the total.
    pub async fn rebuild(&self, progress: Option<&(dyn Fn(i64, i64) + Send + Sync)>) -> Result<()> {
        let mut tx = self.db.begin().await.map_err(|e| context("rebuild", e))?;
        {
            let mut q = Querier(&mut tx);
            delete_where(self, &mut q, "1 = 1", &[]).await?;
            fill(self, &mut q, true, progress).await?;
        }
        tx.commit().await.map_err(|e| context("rebuild", e))?;
        Ok(())
    }
}

/// Writes an entry for every catalog row into an index that is empty.
async fn fill(
    index: &Index,
    q: &mut Querier<'_>,
    fresh: bool,
    progress: Option<&(dyn Fn(i64, i64) + Send + Sync)>,
) -> Result<()> {
    let sources: [(&str, &str); 5] = [
        (moss_catalog::INDEX_LIBRARY, "SELECT id FROM libraries"),
        (moss_catalog::OWNER_MOVIE, "SELECT id FROM movies"),
        (moss_catalog::OWNER_SERIES, "SELECT id FROM series"),
        (moss_catalog::OWNER_EPISODE, "SELECT id FROM episodes"),
        (
            moss_catalog::INDEX_TITLE,
            "SELECT id FROM titles_metadata WHERE kind IN ('movie', 'series')",
        ),
    ];
    let mut all: Vec<Vec<String>> = Vec::with_capacity(sources.len());
    let mut total = 0i64;
    for (_, query) in sources.iter() {
        let list = ids(q, query, &[]).await?;
        total += list.len() as i64;
        all.push(list);
    }
    let mut done = 0i64;
    for (i, (kind, _)) in sources.iter().enumerate() {
        for part in all[i].chunks(CHUNK) {
            let docs = load(index, q, kind, part).await?;
            for d in &docs {
                write(index, q, d, fresh).await?;
            }
            done += part.len() as i64;
            if let Some(progress) = progress {
                progress(done, total);
            }
        }
    }
    Ok(())
}
