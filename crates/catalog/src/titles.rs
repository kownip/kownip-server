//! Title lists across libraries: one sort, a flat AND of filters and a page of
//! movies and series the caller may see. Port of `internal/catalog/titles_list.go`.

use std::collections::{BTreeMap, BTreeSet};

use super::store::parse_list;
use super::tables::TitleTable;
use super::*;
use moss_platform::db::{self, DbRef};

/// One query: a kind over one library, or over every library when `library` is
/// empty.
#[derive(Debug, Clone)]
struct TitleBranch {
    kind: String,
    library: String,
}

/// The rows one branch query reads: `limit` rows (every row when `None`)
/// after skipping `offset`. An offset needs a limit.
#[derive(Debug, Clone, Copy)]
struct Window {
    limit: Option<i64>,
    offset: i64,
}

impl Store {
    /// Returns up to `q.limit` titles in `q`'s order, after the cursor and the
    /// offset. A caller who wants to know whether another page exists asks for
    /// one more row than it shows.
    pub async fn list_titles(&self, q: &TitleQuery) -> Result<Vec<TitleListing>> {
        let mut db = DbRef::Db(&self.db);
        self.list_titles_on(&mut db, q).await
    }

    /// As [`Self::list_titles`], on one held connection.
    pub(crate) async fn list_titles_on(
        &self,
        db: &mut DbRef<'_>,
        q: &TitleQuery,
    ) -> Result<Vec<TitleListing>> {
        if q.limit.is_some_and(|limit| limit <= 0) {
            return Ok(Vec::new());
        }
        let sort = parse_title_sort(&q.sort).ok_or(Error::BadCursor)?;
        check_search(q)?;
        let branches = title_branches(q);
        let offset = q.offset.max(0);
        // One branch pages in SQL. Several are merged here, so each reads to
        // the end of the page and the offset is skipped after the merge.
        let (window, skip) = match q.limit {
            Some(limit) if branches.len() == 1 => (
                Window {
                    limit: Some(limit),
                    offset,
                },
                0,
            ),
            limit => (
                Window {
                    limit: limit.map(|limit| limit.saturating_add(offset)),
                    offset: 0,
                },
                offset,
            ),
        };
        let mut out = Vec::new();
        for branch in &branches {
            let mut rows = self
                .title_branch_rows_on(db, q, sort, branch, window)
                .await?;
            out.append(&mut rows);
        }
        out.sort_by(|a, b| compare_title_listings(sort, a, b));
        let skip = usize::try_from(skip).unwrap_or(usize::MAX);
        let mut out: Vec<TitleListing> = out.into_iter().skip(skip).collect();
        if let Some(limit) = q.limit {
            out.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        }
        Ok(out)
    }

    /// How many titles `q` lists in all: its scope, filters and search,
    /// without its cursor, offset or limit.
    pub async fn count_titles(&self, q: &TitleQuery) -> Result<i64> {
        let mut db = DbRef::Db(&self.db);
        self.count_titles_on(&mut db, q).await
    }

    /// As [`Self::count_titles`], on one held connection.
    pub(crate) async fn count_titles_on(&self, db: &mut DbRef<'_>, q: &TitleQuery) -> Result<i64> {
        check_search(q)?;
        let mut total = 0;
        for branch in title_branches(q) {
            let (table, filter, args) = self.title_branch_where(q, &branch)?;
            let query = format!(
                "SELECT COUNT(*) AS total FROM {} WHERE {filter}",
                table.as_sql()
            );
            let mut builder = db.query(&query);
            for arg in args {
                builder = builder.bind(arg);
            }
            let row = builder.fetch_one_on(db).await?;
            total += row.get::<i64>("total")?;
        }
        Ok(total)
    }

    /// How many titles of `q` have each genre, by genre name: the same scope,
    /// filters and search as [`Self::count_titles`], so a count equals the
    /// total of the list that the genre filters.
    pub(crate) async fn count_genres_on(
        &self,
        db: &mut DbRef<'_>,
        q: &TitleQuery,
    ) -> Result<BTreeMap<String, i64>> {
        check_search(q)?;
        let mut counts = BTreeMap::new();
        for branch in title_branches(q) {
            let (table, filter, args) = self.title_branch_where(q, &branch)?;
            // Many titles share one list of genres: each list is read once.
            let query = format!(
                "SELECT genres, COUNT(*) AS total FROM {} WHERE {filter} GROUP BY genres",
                table.as_sql()
            );
            let mut builder = db.query(&query);
            for arg in args {
                builder = builder.bind(arg);
            }
            for row in builder.fetch_all_on(db).await? {
                let total = row.get::<i64>("total")?;
                let genres: BTreeSet<String> = parse_list(&row, "genres")?.into_iter().collect();
                for genre in genres {
                    *counts.entry(genre).or_default() += total;
                }
            }
        }
        Ok(counts)
    }

    /// How many titles of `q` were released in each year: the same scope, filters
    /// and search as [`Self::count_titles`]. A title without a year is not in it.
    pub(crate) async fn count_years_on(
        &self,
        db: &mut DbRef<'_>,
        q: &TitleQuery,
    ) -> Result<BTreeMap<i64, i64>> {
        check_search(q)?;
        let mut counts = BTreeMap::new();
        for branch in title_branches(q) {
            let (table, filter, args) = self.title_branch_where(q, &branch)?;
            let query = format!(
                "SELECT year, COUNT(*) AS total FROM {} WHERE {filter} AND year > 0 GROUP BY year",
                table.as_sql()
            );
            let mut builder = db.query(&query);
            for arg in args {
                builder = builder.bind(arg);
            }
            for row in builder.fetch_all_on(db).await? {
                *counts.entry(row.get::<i64>("year")?).or_default() += row.get::<i64>("total")?;
            }
        }
        Ok(counts)
    }

    /// Runs one branch query on one held connection.
    async fn title_branch_rows_on(
        &self,
        db: &mut DbRef<'_>,
        q: &TitleQuery,
        sort: TitleSort,
        branch: &TitleBranch,
        window: Window,
    ) -> Result<Vec<TitleListing>> {
        let (query, args) = self.title_branch_sql(q, sort, branch, window)?;
        let mut builder = db.query(&query);
        for arg in args {
            builder = builder.bind(arg);
        }
        let rows = builder.fetch_all_on(db).await?;
        let key_column = self.title_key_alias(branch);
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let value = normalize_title_key(sort, row, &key_column)?;
            let key = title_key_text(&value);
            if branch.kind == TITLE_MOVIE {
                out.push(TitleListing {
                    kind: TITLE_MOVIE.to_string(),
                    movie: MovieListing {
                        movie: scan_movie_public(row)?,
                        playable: row.get("playable")?,
                        available: row.get("available")?,
                        poster: row.get("poster_id")?,
                        backdrop: row.get("backdrop_id")?,
                    },
                    series: SeriesListing {
                        series: Series::default(),
                        playable: false,
                        available: false,
                        poster: None,
                        backdrop: None,
                    },
                    key,
                    value: value.clone(),
                });
            } else {
                out.push(TitleListing {
                    kind: TITLE_SERIES.to_string(),
                    movie: MovieListing {
                        movie: Movie::default(),
                        playable: false,
                        available: false,
                        poster: None,
                        backdrop: None,
                    },
                    series: SeriesListing {
                        series: scan_series_public(row)?,
                        playable: row.get("playable")?,
                        available: row.get("available")?,
                        poster: row.get("poster_id")?,
                        backdrop: row.get("backdrop_id")?,
                    },
                    key,
                    value,
                });
            }
        }
        Ok(out)
    }

    fn title_key_alias(&self, _branch: &TitleBranch) -> String {
        "sort_key".to_string()
    }

    /// The query of a page of 50 films, for a test of its plan.
    #[cfg(test)]
    pub(crate) fn film_page_sql(
        &self,
        q: &TitleQuery,
        library: &str,
    ) -> Result<(String, Vec<db::Value>)> {
        let branch = TitleBranch {
            kind: TITLE_MOVIE.to_string(),
            library: library.to_string(),
        };
        let window = Window {
            limit: Some(50),
            offset: 0,
        };
        self.title_branch_sql(q, TitleSort::Title, &branch, window)
    }

    /// The query of one branch: the kind's listing columns, the sort key, the
    /// filters, the cursor and the window.
    fn title_branch_sql(
        &self,
        q: &TitleQuery,
        sort: TitleSort,
        branch: &TitleBranch,
        window: Window,
    ) -> Result<(String, Vec<db::Value>)> {
        let key = match sort {
            TitleSort::Title => self.sort_col().to_string(),
            _ => title_sort_key(sort, &branch.kind),
        };
        let (table, filter, filter_args) = self.title_branch_where(q, branch)?;
        let mut query = String::new();
        let mut args: Vec<db::Value> = Vec::new();
        match table {
            TitleTable::Movies => {
                let image = super::image_owner::first_image_sql("movies");
                query.push_str(&format!(
                    "SELECT {MOVIE_SELECT_COLS_PUB}, \
                     EXISTS (SELECT 1 FROM video_files f \
                         WHERE f.owner_kind = ? AND f.owner_id = movies.id AND f.removed_at IS NULL AND f.probed_at IS NOT NULL) AS playable, \
                     EXISTS (SELECT 1 FROM video_files f \
                         WHERE f.owner_kind = ? AND f.owner_id = movies.id AND f.removed_at IS NULL) AS available, \
                     {image} AS poster_id, \
                     {image} AS backdrop_id, \
                     {key} AS sort_key \
                     FROM movies"
                ));
                args.push(OWNER_MOVIE.into());
                args.push(OWNER_MOVIE.into());
                args.extend(super::image_owner::has_image_args(
                    OWNER_MOVIE,
                    IMAGE_POSTER,
                ));
                args.extend(super::image_owner::has_image_args(
                    OWNER_MOVIE,
                    IMAGE_BACKDROP,
                ));
            }
            _ => {
                // Go's join-shaped form (`JOIN video_files f ON f.owner_id =
                // e.id`) with only `owner_kind` bound drove the plan from
                // `video_files_owner (owner_kind, owner_id)`, so every series
                // scanned every episode file (O30). The nested EXISTS is the
                // same question in the order the indexes answer it: the series'
                // episodes from `episodes_series (series_id, number)`, then each
                // of their files with both columns bound.
                let image = super::image_owner::first_image_sql("series");
                query.push_str(&format!(
                    "SELECT {SERIES_SELECT_COLS_PUB}, \
                     EXISTS (SELECT 1 FROM episodes e \
                         WHERE e.series_id = series.id \
                           AND EXISTS (SELECT 1 FROM {files} f \
                               WHERE f.owner_kind = ? \
                                 AND f.removed_at IS NULL AND f.probed_at IS NOT NULL)) AS playable, \
                     EXISTS (SELECT 1 FROM episodes e \
                         WHERE e.series_id = series.id \
                           AND EXISTS (SELECT 1 FROM {files} f \
                               WHERE f.owner_kind = ? \
                                 AND f.removed_at IS NULL)) AS available, \
                     {image} AS poster_id, \
                     {image} AS backdrop_id, \
                     {key} AS sort_key \
                     FROM series",
                    files = super::episode_files_sql("e.id"),
                ));
                args.push(OWNER_EPISODE.into());
                args.push(OWNER_EPISODE.into());
                args.extend(super::image_owner::has_image_args(
                    OWNER_SERIES,
                    IMAGE_POSTER,
                ));
                args.extend(super::image_owner::has_image_args(
                    OWNER_SERIES,
                    IMAGE_BACKDROP,
                ));
            }
        }
        query.push_str(" WHERE ");
        query.push_str(&filter);
        args.extend(filter_args);
        if let Some(after) = &q.after {
            if after.sort != sort_as_str(sort) {
                return Err(Error::BadCursor);
            }
            let value = parse_title_key(sort, &after.key).ok_or(Error::BadCursor)?;
            let op = if sort_is_desc(sort) { "<" } else { ">" };
            query.push_str(&format!(" AND ({key}, id) {op} (?, ?)"));
            args.extend([value.into(), after.id.clone().into()]);
        }
        let dir = if sort_is_desc(sort) { " DESC" } else { "" };
        query.push_str(&format!(" ORDER BY {key}{dir}, id{dir}"));
        if let Some(limit) = window.limit {
            query.push_str(" LIMIT ?");
            args.push(limit.into());
            if window.offset > 0 {
                query.push_str(" OFFSET ?");
                args.push(window.offset.into());
            }
        }
        Ok((query, args))
    }

    /// The table and the WHERE clause of one branch: the live-file rule, the
    /// filters and the search. The cursor is not part of it, so a total counts
    /// the whole list.
    fn title_branch_where(
        &self,
        q: &TitleQuery,
        branch: &TitleBranch,
    ) -> Result<(TitleTable, String, Vec<db::Value>)> {
        let (owner_kind, owner_table) = match branch.kind.as_str() {
            TITLE_MOVIE => (OWNER_MOVIE, TitleTable::Movies),
            TITLE_SERIES => (OWNER_SERIES, TitleTable::Series),
            other => {
                return Err(Error::Message(format!(
                    "list titles: unknown kind {other:?}"
                )))
            }
        };
        let mut query = listed_sql(owner_table, q.filter.include_wanted);
        let mut args: Vec<db::Value> = Vec::new();
        let mut add = |clause: String, clause_args: Vec<db::Value>| {
            query.push_str(" AND ");
            query.push_str(&clause);
            args.extend(clause_args);
        };
        if !branch.library.is_empty() {
            add(
                "library_id = ?".to_string(),
                vec![branch.library.clone().into()],
            );
        }
        if q.filter.looked_up {
            let table = owner_table.as_sql();
            add(
                format!(
                    "({table}.match_status <> ? OR {table}.match_tried_at IS NOT NULL \
                     OR NOT EXISTS (SELECT 1 FROM libraries l WHERE l.id = {table}.library_id AND l.auto_metadata))"
                ),
                vec![MATCH_UNMATCHED.into()],
            );
        }
        if q.filter.year != 0 {
            add("year = ?".to_string(), vec![q.filter.year.into()]);
        }
        if branch.kind == TITLE_MOVIE && !q.filter.collection_id.is_empty() {
            add(
                "collection_id = ?".to_string(),
                vec![q.filter.collection_id.clone().into()],
            );
        }
        if !q.filter.genre.is_empty() {
            // genres is a JSON array; the quoted name matches one element.
            let raw = serde_json::to_string(&q.filter.genre)
                .map_err(|e| Error::Message(e.to_string()))?;
            add(
                r#"genres LIKE ? ESCAPE '\'"#.to_string(),
                vec![format!("%{}%", escape_like_public(&raw)).into()],
            );
        }
        if !q.filter.tag.is_empty() {
            add(
                format!(
                    "EXISTS (SELECT 1 FROM title_tags t WHERE t.title_kind = ? AND t.title_id = {}.id AND t.tag = ?)",
                    owner_table.as_sql()
                ),
                vec![branch.kind.clone().into(), q.filter.tag.clone().into()],
            );
        }
        if !q.search.is_empty() {
            let (clause, search_args) =
                self.title_search_public(owner_kind, &branch.library, &q.search);
            add(clause, search_args);
        }
        Ok((owner_table, query, args))
    }

    fn title_search_public(
        &self,
        owner_kind: &str,
        library_id: &str,
        search: &str,
    ) -> (String, Vec<db::Value>) {
        self.search_clause(owner_kind, library_id, search)
    }

    /// The SQL of one branch of `q`, with its filters, cursor and limit.
    ///
    /// Public because the equal-results test (`tests/titles_equality.rs`) runs
    /// it beside the pre-O30 text from Go, and an integration test only sees
    /// public items; Go's `titleBranchSQL` was reachable from its own package
    /// tests the same way. The query-plan test in `catalog::tests` is the other
    /// caller.
    pub fn title_branch_sql_for_test(
        &self,
        q: &TitleQuery,
        kind: &str,
        library: &str,
    ) -> Result<(String, Vec<db::Value>)> {
        let sort = parse_title_sort(&q.sort).ok_or(Error::BadCursor)?;
        self.title_branch_sql(
            q,
            sort,
            &TitleBranch {
                kind: kind.to_string(),
                library: library.to_string(),
            },
            Window {
                limit: q.limit,
                offset: if q.limit.is_some() { q.offset } else { 0 },
            },
        )
    }
}

impl From<TitleKey> for db::Value {
    fn from(value: TitleKey) -> db::Value {
        match value {
            TitleKey::Int(v) => db::Value::I64(v),
            TitleKey::Float(v) => db::Value::F64(v),
            TitleKey::Text(v) => db::Value::Text(v),
        }
    }
}

/// SQL that is true for the rows of `table` (films or series) that a list of
/// titles shows: those with a live file, and with `wanted` the monitored ones
/// too. A library's own list and its count both use it.
pub(crate) fn listed_sql(table: TitleTable, wanted: bool) -> String {
    let id = format!("{}.id", table.as_sql());
    let live = match table {
        TitleTable::Movies => has_live_file_sql(&format!("'{OWNER_MOVIE}'"), &id),
        _ => series_has_live_file_sql(&id),
    };
    if wanted {
        format!("({live} OR {}.monitored)", table.as_sql())
    } else {
        live
    }
}

/// A search reads one library's index, so it needs one library.
fn check_search(q: &TitleQuery) -> Result<()> {
    if !q.search.is_empty() && q.scope.all && q.filter.library_ids.is_empty() {
        return Err(Error::Message(
            "list titles: search needs one library".to_string(),
        ));
    }
    Ok(())
}

/// Lists the queries a page needs.
fn title_branches(q: &TitleQuery) -> Vec<TitleBranch> {
    let mut kinds: Vec<String> = match q.filter.kind.as_str() {
        TITLE_MOVIE | TITLE_SERIES => vec![q.filter.kind.clone()],
        _ => vec![TITLE_MOVIE.to_string(), TITLE_SERIES.to_string()],
    };
    if !q.filter.collection_id.is_empty() {
        kinds.retain(|k| k != TITLE_SERIES);
    }
    let libs: Vec<String> = if !q.filter.library_ids.is_empty() {
        q.filter
            .library_ids
            .iter()
            .filter(|id| q.scope.all || q.scope.libraries.iter().any(|seen| seen == *id))
            .cloned()
            .collect()
    } else if q.scope.all {
        vec![String::new()]
    } else {
        q.scope.libraries.clone()
    };
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for library in libs {
        if seen.contains(&library) {
            continue;
        }
        seen.push(library.clone());
        for kind in &kinds {
            out.push(TitleBranch {
                kind: kind.clone(),
                library: library.clone(),
            });
        }
    }
    out
}

fn escape_like_public(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for c in value.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

// The store's scan helpers are private to `store.rs`; the title list needs the
// same column sets.
const MOVIE_SELECT_COLS_PUB: &str = "id, library_id, title, sort_title, year, match_status, added_at, updated_at, \
    original_title, original_language, release_date, runtime_s, status, overview, tagline, homepage, \
    content_rating, adult, ratings, genres, keywords, production_companies, production_countries, \
    spoken_languages, collection_name, locked_fields, metadata_updated_at, collection_id, metadata_id";

const SERIES_SELECT_COLS_PUB: &str =
    "id, library_id, title, sort_title, year, match_status, added_at, updated_at, \
    original_title, original_language, first_air_date, status, overview, tagline, homepage, \
    content_rating, adult, ratings, genres, keywords, production_companies, production_countries, \
    spoken_languages, networks, locked_fields, metadata_updated_at, metadata_id";

pub(crate) fn scan_movie_public(row: &db::Row) -> Result<Movie> {
    super::store::scan_movie_row(row)
}

pub(crate) fn scan_series_public(row: &db::Row) -> Result<Series> {
    super::store::scan_series_row(row)
}
