//! The catalog store: SQL for libraries, titles, files, tracks, images and
//! counts. SQL strings are copied verbatim from the Go code, including the ones
//! built at run time.

use std::sync::Arc;

use super::episodes_of::{episode_refs, later_episodes, set_later_episodes};
use super::tables::{LibraryRowTable, TitleTable};
use super::*;
use moss_platform::db::{self, Db, DbRef, Tx};
use moss_platform::timestamp::Timestamp;

const LIBRARY_COLS: &str = "id, name, kind, storage_type, root_path, scan_interval_s, scan_schedule, last_scan_at, created_at, auto_metadata, watch_party_sharing";

const MOVIE_COLS: &str = "id, library_id, title, sort_title, year, match_status, added_at, updated_at, \
    original_title, original_language, release_date, runtime_s, status, overview, tagline, homepage, \
    content_rating, adult, ratings, genres, keywords, production_companies, production_countries, \
    spoken_languages, collection_name, locked_fields, metadata_updated_at";

const MOVIE_SELECT_COLS: &str = "id, library_id, title, sort_title, year, match_status, added_at, updated_at, \
    original_title, original_language, release_date, runtime_s, status, overview, tagline, homepage, \
    content_rating, adult, ratings, genres, keywords, production_companies, production_countries, \
    spoken_languages, collection_name, locked_fields, metadata_updated_at, collection_id, metadata_id";

const SERIES_COLS: &str =
    "id, library_id, title, sort_title, year, match_status, added_at, updated_at, \
    original_title, original_language, first_air_date, status, overview, tagline, homepage, \
    content_rating, adult, ratings, genres, keywords, production_companies, production_countries, \
    spoken_languages, networks, locked_fields, metadata_updated_at";

const SERIES_SELECT_COLS: &str =
    "id, library_id, title, sort_title, year, match_status, added_at, updated_at, \
    original_title, original_language, first_air_date, status, overview, tagline, homepage, \
    content_rating, adult, ratings, genres, keywords, production_companies, production_countries, \
    spoken_languages, networks, locked_fields, metadata_updated_at, metadata_id";

const SEASON_COLS: &str = "id, series_id, number, title, overview, air_date, added_at, updated_at";

const EPISODE_COLS: &str = "id, season_id, series_id, number, absolute_number, title, overview, \
    air_date, runtime_s, match_status, locked_fields, metadata_updated_at, added_at, updated_at, \
    has_file";

/// The columns of `video_files` a file write sets, in bind order.
const FILE_TABLE_COLS: &str = "id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, \
    version, edition, container, duration_ms, probed_at, added_at, removed_at";

/// What [`scan_file`] reads, for a `SELECT ... FROM video_files` with no
/// alias. The probe is in `video_file_media`, so that a write to a file row
/// does not rewrite it.
pub(crate) const FILE_COLS: &str =
    "id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, \
    edition, container, duration_ms, probed_at, added_at, removed_at, \
    (SELECT m.media_info FROM video_file_media m WHERE m.file_id = video_files.id) AS media_info";

/// [`FILE_COLS`] for a `SELECT ... FROM owned_files` with no alias: the owner is
/// the episode asked for, also when another one is the file's first.
const OWNED_FILE_COLS: &str =
    "id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, \
    edition, container, duration_ms, probed_at, added_at, removed_at, \
    (SELECT m.media_info FROM video_file_media m WHERE m.file_id = owned_files.id) AS media_info";

/// Whether an item, its kind and id bound, has a live file.
const LIVE_FILE_SQL: &str = "EXISTS (SELECT 1 FROM owned_files f \
    WHERE f.owner_kind = ? AND f.owner_id = ? AND f.removed_at IS NULL)";

const COLLECTION_COLS: &str = "c.id, c.library_id, c.provider, c.provider_id, c.name, c.overview, c.poster_url, c.backdrop_url, \
    (SELECT COUNT(*) FROM movies m WHERE m.collection_id = c.id)";

const SHORTCUT_COLS: &str = "id, user_id, name, filter, pinned, position, created_at, updated_at";

/// A title for comparison: lowercase, letters and digits only. The naming
/// engine changes punctuation a file system rejects (`Title: Part` becomes
/// `Title - Part`), so a folder and its title differ only there.
pub fn title_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether a folder title names `title`: the same ignoring case, or the same
/// [`title_key`] (a title of punctuation only has an empty key, which names
/// nothing).
pub fn title_matches(folder: &str, title: &str) -> bool {
    if folder.to_lowercase() == title.to_lowercase() {
        return true;
    }
    let key = title_key(folder);
    !key.is_empty() && key == title_key(title)
}

/// Reads and writes the catalog tables.
#[derive(Clone)]
pub struct Store {
    pub(crate) db: Db,
    pub(crate) index: Option<Arc<dyn Indexer>>,
    /// Told what an administrator deletes, in the delete's transaction.
    pub(crate) delete_hook: Option<Arc<dyn DeleteHook>>,
    clock: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
    /// How many times rows of one title merged ([`Store::join_title_tx`])
    /// in this process. A cache of row ids (the scan's show resolver) starts
    /// over when it moves. Shared by every clone.
    merges: Arc<std::sync::atomic::AtomicU64>,
}

/// The ids of the libraries that some enabled user who is not an
/// administrator has no grant for. Binds `false` twice.
const RESTRICTED: &str = "SELECT l.id FROM libraries l JOIN users u \
     ON u.is_admin = ? AND u.disabled = ? \
     WHERE NOT EXISTS (SELECT 1 FROM access_grants g \
       WHERE g.principal_type = 'user' AND g.principal_id = u.id \
       AND g.scope_type = 'library' AND g.scope_id = l.id)";

impl Store {
    /// A store over `db`.
    pub fn new(db: Db) -> Store {
        Store {
            db,
            index: None,
            delete_hook: None,
            clock: None,
            merges: Arc::default(),
        }
    }

    /// How many times rows of one title merged in this process; a merge
    /// deletes rows, so ids read before it may name none.
    pub fn merge_count(&self) -> u64 {
        self.merges.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Counts a committed merge and tells the export tree.
    pub(crate) fn merged(&self) {
        self.merges
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.tree_changed();
    }

    /// Announces that a file may have moved in the export tree
    /// (`moss_files::tree`): a library made, renamed or deleted; a file
    /// saved, renamed, moved, removed or restored; a title deleted. Called
    /// after the change is committed; the exports listen for it.
    pub(crate) fn tree_changed(&self) {
        self.db
            .announce(vec![moss_platform::changes::Change::tree()]);
    }

    /// Replaces the wall clock, as Go's unexported `Store.now` field let its
    /// tests. `None` goes back to the system clock. Callers that need written
    /// rows to order by `added_at` use a clock that moves on every call.
    pub fn set_clock(&mut self, clock: Option<Arc<dyn Fn() -> i64 + Send + Sync>>) {
        self.clock = clock;
    }

    /// The database, for callers that need a read this store does not offer.
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Makes the store keep `index` up to date on every catalog write. `None`
    /// turns that off.
    pub fn set_indexer(&mut self, index: Option<Arc<dyn Indexer>>) {
        self.index = index;
    }

    /// Makes the store tell `hook` what an administrator deletes (see
    /// [`deletion`]). `None` turns that off.
    pub fn set_delete_hook(&mut self, hook: Option<Arc<dyn DeleteHook>>) {
        self.delete_hook = hook;
    }

    pub(crate) fn q(&self, query: &str) -> String {
        self.db.rebind(query)
    }

    /// `sort_title` as ORDER BY and cursor comparisons need it. Postgres sorts
    /// text by the locale collation; `COLLATE "C"` gives byte order, as SQLite
    /// has.
    pub(crate) fn sort_col(&self) -> &'static str {
        if self.db.is_postgres() {
            r#"sort_title COLLATE "C""#
        } else {
            "sort_title"
        }
    }

    pub(crate) async fn reindex(&self, tx: &mut Tx, refs: &[IndexRef]) -> Result<()> {
        let Some(index) = &self.index else {
            return Ok(());
        };
        if refs.is_empty() {
            return Ok(());
        }
        index.reindex(tx, refs).await
    }

    fn index_refs(&self, refs: &[IndexRef]) -> Vec<IndexRef> {
        refs.to_vec()
    }

    /// Runs `f` in a transaction and reindexes `refs` before committing. The
    /// closure form Go used becomes explicit transaction code at each call
    /// site; this helper is for the simple cases.
    async fn commit_with(&self, mut tx: Tx, refs: &[IndexRef]) -> Result<()> {
        self.reindex(&mut tx, refs).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Moves the stamp of library `library_id`, so cached title lists
    /// revalidate, and announces that its titles changed.
    pub(crate) async fn touch_library(&self, tx: &mut Tx, library_id: &str) -> Result<()> {
        let now = self.now();
        let moved = tx
            .execute(
                tx.query(
                    "UPDATE libraries SET updated_at = \
                     CASE WHEN updated_at >= ? THEN updated_at + 1 ELSE ? END WHERE id = ?",
                )
                .bind(now)
                .bind(now)
                .bind(library_id.to_string()),
            )
            .await?;
        if moved > 0 {
            tx.announce(moss_platform::changes::Change::library(library_id));
        }
        Ok(())
    }

    /// Moves the stamp of the library that holds row `id` of `table`.
    pub(crate) async fn touch_row_library(
        &self,
        tx: &mut Tx,
        table: LibraryRowTable,
        id: &str,
    ) -> Result<()> {
        let query = format!("SELECT library_id FROM {} WHERE id = ?", table.as_sql());
        let row = tx
            .fetch_optional(tx.query(&query).bind(id.to_string()))
            .await?;
        match row {
            Some(row) => {
                self.touch_library(tx, &row.get::<String>("library_id")?)
                    .await
            }
            None => Ok(()),
        }
    }

    /// Moves the stamp of every library that shows a title `(owner_kind,
    /// owner_id)` is, or is part of. A `titles_metadata` row (a title's, or a
    /// season's or episode's under it) counts for each library that holds the
    /// title; a person for none.
    pub(crate) async fn touch_owner_libraries(
        &self,
        tx: &mut Tx,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<()> {
        let (query, binds) = if owner_kind == OWNER_METADATA {
            (
                "SELECT library_id FROM movies WHERE metadata_id = ? \
                 UNION SELECT library_id FROM series WHERE metadata_id = ? \
                 UNION SELECT s.library_id FROM titles_metadata t \
                 JOIN series s ON s.metadata_id = t.parent_id WHERE t.id = ? \
                 ORDER BY library_id",
                3,
            )
        } else {
            match owner_library_sql(owner_kind) {
                Some(query) => (query, 1),
                None => return Ok(()),
            }
        };
        let mut query = tx.query(query);
        for _ in 0..binds {
            query = query.bind(owner_id.to_string());
        }
        for row in &tx.fetch_all(query).await? {
            self.touch_library(tx, &row.get::<String>("library_id")?)
                .await?;
        }
        Ok(())
    }

    /// The current time, in milliseconds.
    pub(crate) fn now(&self) -> i64 {
        match &self.clock {
            Some(clock) => clock(),
            None => Timestamp::now().0,
        }
    }

    // --- libraries -----------------------------------------------------

    /// Inserts `library`, filling id, storage type and creation time.
    pub async fn create_library(&self, library: &mut Library) -> Result<()> {
        if library.id.is_empty() {
            library.id = new_id();
        }
        if library.storage_type.is_empty() {
            library.storage_type = "local".to_string();
        }
        library.created_at = Timestamp(self.now());
        library.auto_metadata = true;
        library.watch_party_sharing = true;
        let refs = self.index_refs(&[IndexRef {
            kind: INDEX_LIBRARY.to_string(),
            id: library.id.clone(),
            tree: false,
        }]);
        let mut tx = self.db.begin().await?;
        tx.execute(
            tx.query(
                "INSERT INTO libraries (id, name, kind, storage_type, root_path, scan_interval_s, scan_schedule, last_scan_at, created_at, auto_metadata, watch_party_sharing) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, TRUE, TRUE)",
            )
            .bind(library.id.clone())
            .bind(library.name.clone())
            .bind(library.kind.clone())
            .bind(library.storage_type.clone())
            .bind(library.root_path.clone())
            .bind(library.scan_interval_s)
            .bind(library.scan_schedule.clone())
            .bind(ms_or_null(library.last_scan_at))
            .bind(library.created_at.0),
        )
        .await?;
        self.commit_with(tx, &refs).await?;
        self.tree_changed();
        Ok(())
    }

    /// The library with `id`, or [`Error::NotFound`].
    pub async fn get_library(&self, id: &str) -> Result<Library> {
        let mut db = DbRef::Db(&self.db);
        self.get_library_on(&mut db, id).await
    }

    /// As [`Self::get_library`], on one held connection.
    pub(crate) async fn get_library_on(&self, db: &mut DbRef<'_>, id: &str) -> Result<Library> {
        let query = format!("SELECT {LIBRARY_COLS} FROM libraries WHERE id = ?");
        let row = db
            .query(&query)
            .bind(id.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            Some(row) => scan_library(&row),
            None => Err(Error::NotFound),
        }
    }

    /// Every library ordered by name.
    pub async fn list_libraries(&self) -> Result<Vec<Library>> {
        let rows = self
            .db
            .query(&format!(
                "SELECT {LIBRARY_COLS} FROM libraries ORDER BY name"
            ))
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan_library).collect()
    }

    /// Records a scan of `id` at `at`.
    pub async fn touch_scan(&self, id: &str, at: Timestamp) -> Result<()> {
        let mut tx = self.db.begin().await?;
        tx.execute(
            tx.query("UPDATE libraries SET last_scan_at = ? WHERE id = ?")
                .bind(at.0)
                .bind(id.to_string()),
        )
        .await?;
        self.touch_library(&mut tx, id).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Applies `patch` to library `id` and returns the updated row.
    pub async fn update_library(&self, id: &str, patch: &LibraryPatch) -> Result<Library> {
        let mut sets: Vec<&str> = Vec::new();
        let mut args: Vec<db::Value> = Vec::new();
        if let Some(name) = &patch.name {
            sets.push("name = ?");
            args.push(name.clone().into());
        }
        if let Some(interval) = patch.scan_interval_s {
            sets.push("scan_interval_s = ?");
            args.push(interval.into());
        }
        if let Some(schedule) = &patch.scan_schedule {
            sets.push("scan_schedule = ?");
            args.push(schedule.clone().into());
        }
        if let Some(auto) = patch.auto_metadata {
            sets.push("auto_metadata = ?");
            args.push(db::Value::Bool(auto));
        }
        if let Some(share) = patch.watch_party_sharing {
            sets.push("watch_party_sharing = ?");
            args.push(db::Value::Bool(share));
        }
        if !sets.is_empty() {
            let query = format!("UPDATE libraries SET {} WHERE id = ?", sets.join(", "));
            let refs = self.index_refs(&[IndexRef {
                kind: INDEX_LIBRARY.to_string(),
                id: id.to_string(),
                tree: false,
            }]);
            let mut tx = self.db.begin().await?;
            let mut q = tx.query(&query);
            for arg in args {
                q = q.bind(arg);
            }
            tx.execute(q.bind(id.to_string())).await?;
            self.touch_library(&mut tx, id).await?;
            self.commit_with(tx, &refs).await?;
            if patch.name.is_some() {
                self.tree_changed();
            }
        }
        self.get_library(id).await
    }

    /// Permanently deletes library `id` with everything it owns. The delete
    /// hook is told that administrator `by` deleted it, in the same
    /// transaction.
    pub async fn delete_library(&self, id: &str, by: &str) -> Result<DeletedLibrary> {
        let mut tx = self.db.begin().await?;
        let library = tx
            .fetch_optional(
                tx.query("SELECT name FROM libraries WHERE id = ?")
                    .bind(id.to_string()),
            )
            .await?;
        let Some(library) = library else {
            return Err(Error::NotFound);
        };
        let name: String = library.get("name")?;
        let mut out = DeletedLibrary::default();
        let rows = tx
            .fetch_all(
                tx.query("SELECT id, rel_path FROM video_files WHERE library_id = ?")
                    .bind(id.to_string()),
            )
            .await?;
        for row in &rows {
            out.file_ids.push(row.get("id")?);
            out.file_paths.push(row.get("rel_path")?);
        }

        let mut image_paths = Vec::new();
        let rows = tx
            .fetch_all(
                tx.query(
                    "SELECT file_path FROM images WHERE owner_kind = ? \
                     AND owner_id IN (SELECT id FROM movies WHERE library_id = ?)",
                )
                .bind(OWNER_MOVIE)
                .bind(id.to_string()),
            )
            .await?;
        for row in &rows {
            image_paths.push(row.get::<String>("file_path")?);
        }
        for statement in [
            "DELETE FROM credits WHERE owner_kind = ? AND owner_id IN (SELECT id FROM movies WHERE library_id = ?)",
            "DELETE FROM external_ids WHERE owner_kind = ? AND owner_id IN (SELECT id FROM movies WHERE library_id = ?)",
            "DELETE FROM images WHERE owner_kind = ? AND owner_id IN (SELECT id FROM movies WHERE library_id = ?)",
            "DELETE FROM watch_progress WHERE owner_kind = ? AND owner_id IN (SELECT id FROM movies WHERE library_id = ?)",
        ] {
            tx.execute(tx.query(statement).bind(OWNER_MOVIE).bind(id.to_string()))
                .await?;
        }
        let levels: [(&str, &str, bool); 3] = [
            (OWNER_SERIES, "SELECT id FROM series WHERE library_id = ?", false),
            (
                OWNER_SEASON,
                "SELECT id FROM seasons WHERE series_id IN (SELECT id FROM series WHERE library_id = ?)",
                false,
            ),
            (
                OWNER_EPISODE,
                "SELECT id FROM episodes WHERE series_id IN (SELECT id FROM series WHERE library_id = ?)",
                true,
            ),
        ];
        for (owner_kind, owners, watch) in levels {
            let rows = tx
                .fetch_all(
                    tx.query(&format!(
                        "SELECT file_path FROM images WHERE owner_kind = ? AND owner_id IN ({owners})"
                    ))
                    .bind(owner_kind)
                    .bind(id.to_string()),
                )
                .await?;
            for row in &rows {
                image_paths.push(row.get::<String>("file_path")?);
            }
            let mut statements = [
                format!("DELETE FROM credits WHERE owner_kind = ? AND owner_id IN ({owners})"),
                format!("DELETE FROM external_ids WHERE owner_kind = ? AND owner_id IN ({owners})"),
                format!("DELETE FROM images WHERE owner_kind = ? AND owner_id IN ({owners})"),
            ]
            .to_vec();
            if watch {
                statements.push(format!(
                    "DELETE FROM watch_progress WHERE owner_kind = ? AND owner_id IN ({owners})"
                ));
            }
            for statement in statements {
                tx.execute(tx.query(&statement).bind(owner_kind).bind(id.to_string()))
                    .await?;
            }
        }
        tx.execute(
            tx.query("DELETE FROM video_files WHERE library_id = ?")
                .bind(id.to_string()),
        )
        .await?;
        tx.execute(
            tx.query("DELETE FROM movies WHERE library_id = ?")
                .bind(id.to_string()),
        )
        .await?;
        tx.execute(
            tx.query("DELETE FROM access_grants WHERE scope_type = 'library' AND scope_id = ?")
                .bind(id.to_string()),
        )
        .await?;
        tx.execute(
            tx.query("DELETE FROM libraries WHERE id = ?")
                .bind(id.to_string()),
        )
        .await?;
        if let Some(index) = &self.index {
            index.drop_library(&mut tx, id).await?;
        }
        let deletion = Deletion {
            library_id: id.to_string(),
            deleted: Deleted::Library { name },
            by: self.deleted_by(by),
        };
        self.tell_deleted(&mut tx, deletion).await?;
        tx.commit().await?;
        self.tree_changed();
        out.image_paths = image_paths;
        Ok(out)
    }

    // --- movies --------------------------------------------------------

    /// Inserts `movie`, filling id, match status and the timestamps.
    pub async fn create_movie(&self, movie: &mut Movie) -> Result<()> {
        if movie.id.is_empty() {
            movie.id = new_id();
        }
        if movie.match_status.is_empty() {
            movie.match_status = MATCH_UNMATCHED.to_string();
        }
        movie.added_at = Timestamp(self.now());
        movie.updated_at = movie.added_at;
        let refs = self.index_refs(&[IndexRef {
            kind: OWNER_MOVIE.to_string(),
            id: movie.id.clone(),
            tree: false,
        }]);
        let mut tx = self.db.begin().await?;
        let insert = format!(
            "INSERT INTO movies ({MOVIE_COLS}, rating) VALUES ({})",
            placeholders(28)
        );
        tx.execute(
            tx.query(&insert)
                .bind(movie.id.clone())
                .bind(movie.library_id.clone())
                .bind(movie.title.clone())
                .bind(movie.sort_title.clone())
                .bind(int_or_null(movie.year))
                .bind(movie.match_status.clone())
                .bind(movie.added_at.0)
                .bind(movie.updated_at.0)
                .bind(str_or_null(&movie.original_title))
                .bind(str_or_null(&movie.original_language))
                .bind(str_or_null(&movie.release_date))
                .bind(int_or_null(movie.runtime_s))
                .bind(str_or_null(&movie.status))
                .bind(str_or_null(&movie.overview))
                .bind(str_or_null(&movie.tagline))
                .bind(str_or_null(&movie.homepage))
                .bind(str_or_null(&movie.content_rating))
                .bind(movie.adult)
                .bind(str_or_null(&movie.ratings))
                .bind(list_json(&movie.genres))
                .bind(list_json(&movie.keywords))
                .bind(list_json(&movie.production_companies))
                .bind(list_json(&movie.production_countries))
                .bind(list_json(&movie.spoken_languages))
                .bind(str_or_null(&movie.collection_name))
                .bind(list_json(&movie.locked_fields))
                .bind(ms_or_null(movie.metadata_updated_at))
                .bind(rating_score(&movie.ratings)),
        )
        .await?;
        self.touch_library(&mut tx, &movie.library_id).await?;
        self.commit_with(tx, &refs).await
    }

    /// The movie with `id`, or [`Error::NotFound`].
    pub async fn get_movie(&self, id: &str) -> Result<Movie> {
        let mut db = DbRef::Db(&self.db);
        self.get_movie_on(&mut db, id).await
    }

    /// As [`Self::get_movie`], on one held connection.
    pub async fn get_movie_on(&self, db: &mut DbRef<'_>, id: &str) -> Result<Movie> {
        let query = format!("SELECT {MOVIE_SELECT_COLS} FROM movies WHERE id = ?");
        let row = self
            .db
            .query(&query)
            .bind(id.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            Some(row) => scan_movie(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The oldest movie in the library a folder title names, by
    /// [`title_matches`] against its title or original title. A folder year
    /// of 0 finds the title of any year: a title with no year first, then the
    /// oldest. A folder year finds titles of that year, oldest first.
    pub async fn find_movie(&self, library_id: &str, title: &str, year: i64) -> Result<Movie> {
        match self
            .find_title(TitleTable::Movies, library_id, title, year)
            .await?
        {
            Some(id) => self.get_movie(&id).await,
            None => Err(Error::NotFound),
        }
    }

    /// The id of the first row of `table` (movies or series) in the library
    /// that [`Self::find_movie`] and [`Self::find_series`] pick.
    async fn find_title(
        &self,
        table: TitleTable,
        library_id: &str,
        title: &str,
        year: i64,
    ) -> Result<Option<String>> {
        let mut query = format!(
            "SELECT id, title, original_title FROM {} WHERE library_id = ?",
            table.as_sql()
        );
        // A folder with no year finds the title of any year (once metadata
        // sets the year, a year-less folder still belongs to it).
        if year == 0 {
            query.push_str(" ORDER BY (year IS NULL) DESC, added_at, id");
        } else {
            query.push_str(" AND year = ? ORDER BY added_at, id");
        }
        let mut q = self.db.query(&query).bind(library_id.to_string());
        if year != 0 {
            q = q.bind(year);
        }
        // The key cannot be computed in SQL: compare the candidates here.
        for row in q.fetch_all(&self.db).await? {
            let candidate: String = row.get("title")?;
            let original: Option<String> = row.get("original_title")?;
            if title_matches(title, &candidate)
                || original.is_some_and(|o| title_matches(title, &o))
            {
                return Ok(Some(row.get("id")?));
            }
        }
        Ok(None)
    }

    /// The library that holds the movie, series, season or episode `owner_id`.
    pub async fn owner_library_id(&self, owner_kind: &str, owner_id: &str) -> Result<String> {
        let mut db = DbRef::Db(&self.db);
        self.owner_library_id_on(&mut db, owner_kind, owner_id)
            .await
    }

    /// As [`Self::owner_library_id`], on one held connection.
    pub async fn owner_library_id_on(
        &self,
        db: &mut DbRef<'_>,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<String> {
        let query = owner_library_sql(owner_kind).ok_or(Error::NotFound)?;
        let row = db
            .query(query)
            .bind(owner_id.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            Some(row) => Ok(row.get("library_id")?),
            None => Err(Error::NotFound),
        }
    }

    /// Whether the movie or episode has a live file.
    pub async fn has_live_file(&self, owner_kind: &str, owner_id: &str) -> Result<bool> {
        let row = self
            .db
            .query(&format!("SELECT {} AS live", LIVE_FILE_SQL))
            .bind(owner_kind.to_string())
            .bind(owner_id.to_string())
            .fetch_one(&self.db)
            .await?;
        Ok(row.get("live")?)
    }

    /// Which kind of item `id` names: [`OWNER_MOVIE`], [`OWNER_SERIES`] or
    /// [`OWNER_EPISODE`]. `None`: none of them.
    pub async fn item_kind(&self, id: &str) -> Result<Option<&'static str>> {
        let row = self
            .db
            .query(
                "SELECT CASE \
                 WHEN EXISTS (SELECT 1 FROM movies WHERE id = ?) THEN 1 \
                 WHEN EXISTS (SELECT 1 FROM series WHERE id = ?) THEN 2 \
                 WHEN EXISTS (SELECT 1 FROM episodes WHERE id = ?) THEN 3 \
                 ELSE 0 END AS kind",
            )
            .bind(id.to_string())
            .bind(id.to_string())
            .bind(id.to_string())
            .fetch_one(&self.db)
            .await?;
        Ok(match row.get::<i64>("kind")? {
            1 => Some(OWNER_MOVIE),
            2 => Some(OWNER_SERIES),
            3 => Some(OWNER_EPISODE),
            _ => None,
        })
    }

    /// One keyset page of movies that still have a live file.
    pub async fn list_movies_page(&self, q: &MovieQuery) -> Result<Vec<MovieListing>> {
        if q.limit <= 0 {
            return Ok(Vec::new());
        }
        let mut query = format!(
            "SELECT {MOVIE_SELECT_COLS}, \
             EXISTS (SELECT 1 FROM video_files f \
                 WHERE f.owner_kind = ? AND f.owner_id = movies.id AND f.removed_at IS NULL AND f.probed_at IS NOT NULL) AS playable, \
             EXISTS (SELECT 1 FROM video_files f \
                 WHERE f.owner_kind = ? AND f.owner_id = movies.id AND f.removed_at IS NULL) AS available, \
             {image} AS poster_id, \
             {image} AS backdrop_id \
             FROM movies \
             WHERE library_id = ? \
               AND EXISTS (SELECT 1 FROM video_files f \
                 WHERE f.owner_kind = ? AND f.owner_id = movies.id AND f.removed_at IS NULL)",
            image = super::image_owner::first_image_sql("movies"),
        );
        let mut args: Vec<db::Value> = vec![OWNER_MOVIE.into(), OWNER_MOVIE.into()];
        args.extend(super::image_owner::has_image_args(
            OWNER_MOVIE,
            IMAGE_POSTER,
        ));
        args.extend(super::image_owner::has_image_args(
            OWNER_MOVIE,
            IMAGE_BACKDROP,
        ));
        args.extend([q.library_id.clone().into(), OWNER_MOVIE.into()]);
        if !q.search.is_empty() {
            let (clause, clause_args) = self.title_search(OWNER_MOVIE, &q.library_id, &q.search);
            query.push_str(" AND ");
            query.push_str(&clause);
            args.extend(clause_args);
        }
        if let Some(after) = &q.after {
            let col = self.sort_col();
            query.push_str(&format!(" AND ({col} > ? OR ({col} = ? AND id > ?))"));
            args.push(after.sort_title.clone().into());
            args.push(after.sort_title.clone().into());
            args.push(after.id.clone().into());
        }
        query.push_str(&format!(" ORDER BY {}, id LIMIT ?", self.sort_col()));
        args.push(q.limit.into());
        let mut query_builder = self.db.query(&query);
        for arg in args {
            query_builder = query_builder.bind(arg);
        }
        let rows = query_builder.fetch_all(&self.db).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(MovieListing {
                movie: scan_movie(row)?,
                playable: row.get("playable")?,
                available: row.get("available")?,
                poster: row.get("poster_id")?,
                backdrop: row.get("backdrop_id")?,
            });
        }
        Ok(out)
    }

    /// The title filter of a page query, for the title-list module.
    pub(crate) fn search_clause(
        &self,
        owner_kind: &str,
        library_id: &str,
        search: &str,
    ) -> (String, Vec<db::Value>) {
        self.title_search(owner_kind, library_id, search)
    }

    /// The title filter of a page query.
    fn title_search(
        &self,
        owner_kind: &str,
        library_id: &str,
        search: &str,
    ) -> (String, Vec<db::Value>) {
        if let Some(index) = &self.index {
            let (sub, args) = index.title_match(owner_kind, library_id, search);
            return (
                format!("id IN ({sub})"),
                args.into_iter().map(db::Value::Text).collect(),
            );
        }
        (
            r"LOWER(title) LIKE ? ESCAPE '\'".to_string(),
            vec![format!("%{}%", escape_like(search.to_lowercase().as_str())).into()],
        )
    }

    /// Every movie of `library_id` in `(sort_title, id)` order, with no page or
    /// live-file rule. Go's `ListMovies`.
    pub async fn list_movies(&self, library_id: &str) -> Result<Vec<Movie>> {
        let query = format!(
            "SELECT {MOVIE_SELECT_COLS} FROM movies WHERE library_id = ? ORDER BY {}, id",
            self.sort_col()
        );
        let rows = self
            .db
            .query(&query)
            .bind(library_id.to_string())
            .fetch_all(self.db())
            .await?;
        rows.iter().map(scan_movie).collect()
    }

    /// The movie's live files ordered by rel_path.
    pub async fn list_movie_files(&self, movie_id: &str) -> Result<Vec<VideoFile>> {
        let mut db = DbRef::Db(&self.db);
        self.list_movie_files_on(&mut db, movie_id).await
    }

    /// As [`Self::list_movie_files`], on one held connection.
    pub async fn list_movie_files_on(
        &self,
        db: &mut DbRef<'_>,
        movie_id: &str,
    ) -> Result<Vec<VideoFile>> {
        let query = format!(
            "SELECT {FILE_COLS} FROM video_files WHERE owner_kind = ? AND owner_id = ? \
             AND removed_at IS NULL ORDER BY rel_path"
        );
        let rows = db
            .query(&query)
            .bind(OWNER_MOVIE)
            .bind(movie_id.to_string())
            .fetch_all_on(db)
            .await?;
        rows.iter().map(scan_file).collect()
    }

    // --- series, seasons and episodes ----------------------------------

    /// Inserts `series`, filling id, match status and the timestamps.
    pub async fn create_series(&self, series: &mut Series) -> Result<()> {
        if series.id.is_empty() {
            series.id = new_id();
        }
        if series.match_status.is_empty() {
            series.match_status = MATCH_UNMATCHED.to_string();
        }
        series.added_at = Timestamp(self.now());
        series.updated_at = series.added_at;
        let refs = self.index_refs(&[IndexRef {
            kind: OWNER_SERIES.to_string(),
            id: series.id.clone(),
            tree: false,
        }]);
        let mut tx = self.db.begin().await?;
        let insert = format!(
            "INSERT INTO series ({SERIES_COLS}, rating) VALUES ({})",
            placeholders(27)
        );
        tx.execute(
            tx.query(&insert)
                .bind(series.id.clone())
                .bind(series.library_id.clone())
                .bind(series.title.clone())
                .bind(series.sort_title.clone())
                .bind(int_or_null(series.year))
                .bind(series.match_status.clone())
                .bind(series.added_at.0)
                .bind(series.updated_at.0)
                .bind(str_or_null(&series.original_title))
                .bind(str_or_null(&series.original_language))
                .bind(str_or_null(&series.first_air_date))
                .bind(str_or_null(&series.status))
                .bind(str_or_null(&series.overview))
                .bind(str_or_null(&series.tagline))
                .bind(str_or_null(&series.homepage))
                .bind(str_or_null(&series.content_rating))
                .bind(series.adult)
                .bind(str_or_null(&series.ratings))
                .bind(list_json(&series.genres))
                .bind(list_json(&series.keywords))
                .bind(list_json(&series.production_companies))
                .bind(list_json(&series.production_countries))
                .bind(list_json(&series.spoken_languages))
                .bind(list_json(&series.networks))
                .bind(list_json(&series.locked_fields))
                .bind(ms_or_null(series.metadata_updated_at))
                .bind(rating_score(&series.ratings)),
        )
        .await?;
        self.touch_library(&mut tx, &series.library_id).await?;
        self.commit_with(tx, &refs).await
    }

    /// The series with `id`, or [`Error::NotFound`].
    pub async fn get_series(&self, id: &str) -> Result<Series> {
        let mut db = DbRef::Db(&self.db);
        self.get_series_on(&mut db, id).await
    }

    /// As [`Self::get_series`], on one held connection.
    pub async fn get_series_on(&self, db: &mut DbRef<'_>, id: &str) -> Result<Series> {
        let query = format!("SELECT {SERIES_SELECT_COLS} FROM series WHERE id = ?");
        let row = self
            .db
            .query(&query)
            .bind(id.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            Some(row) => scan_series(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The oldest series in the library a folder title names; the same
    /// rules as [`Self::find_movie`].
    pub async fn find_series(&self, library_id: &str, title: &str, year: i64) -> Result<Series> {
        match self
            .find_title(TitleTable::Series, library_id, title, year)
            .await?
        {
            Some(id) => self.get_series(&id).await,
            None => Err(Error::NotFound),
        }
    }

    /// The series named `title` (its title or original title, as
    /// [`title_matches`] compares) that holds a live episode file of
    /// `library_id` under `folder` (a path relative to the library root, on
    /// path-component boundaries); the oldest when several do. A new file of
    /// that show there belongs to it, whatever year the folder names (CT1:
    /// after a merge the folder's files sit on the kept row, whose year can
    /// differ). The name keeps a folder of several shows apart.
    pub async fn series_holding_folder(
        &self,
        library_id: &str,
        folder: &str,
        title: &str,
    ) -> Result<Option<String>> {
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
                "SELECT s.id, s.title, s.original_title, f.rel_path FROM video_files f \
                 JOIN episodes e ON e.id = f.owner_id \
                 JOIN series s ON s.id = e.series_id \
                 WHERE f.library_id = ? AND f.owner_kind = ? AND f.removed_at IS NULL \
                 AND f.rel_path LIKE ? ESCAPE '\\' \
                 ORDER BY s.added_at, s.id",
            )
            .bind(library_id.to_string())
            .bind(OWNER_EPISODE)
            .bind(format!("{escaped}/%"))
            .fetch_all(&self.db)
            .await?;
        let prefix = format!("{folder}/");
        for row in &rows {
            let rel: String = row.get("rel_path")?;
            if !rel.starts_with(&prefix) {
                continue;
            }
            let name: String = row.get("title")?;
            let original: Option<String> = row.get("original_title")?;
            if title_matches(title, &name)
                || original.is_some_and(|o| !o.is_empty() && title_matches(title, &o))
            {
                return Ok(Some(row.get("id")?));
            }
        }
        Ok(None)
    }

    /// Every series of the library ordered by sort title, then id.
    pub async fn list_series(&self, library_id: &str) -> Result<Vec<Series>> {
        let query = format!(
            "SELECT {SERIES_SELECT_COLS} FROM series WHERE library_id = ? ORDER BY {}, id",
            self.sort_col()
        );
        let rows = self
            .db
            .query(&query)
            .bind(library_id.to_string())
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan_series).collect()
    }

    /// One keyset page of series that still have a live episode file.
    ///
    /// The "has a file" tests are nested EXISTS (O30): the series' episodes
    /// through `episodes_series (series_id, number)`, then each episode's files
    /// with both `video_files_owner` columns bound. Go's join-shaped form bound
    /// only `owner_kind` and scanned every episode file per series.
    pub async fn list_series_page(&self, q: &SeriesQuery) -> Result<Vec<SeriesListing>> {
        if q.limit <= 0 {
            return Ok(Vec::new());
        }
        let mut query = format!(
            "SELECT {SERIES_SELECT_COLS}, \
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
             {image} AS backdrop_id \
             FROM series \
             WHERE library_id = ? \
               AND EXISTS (SELECT 1 FROM episodes e \
                 WHERE e.series_id = series.id \
                   AND EXISTS (SELECT 1 FROM {files} f \
                       WHERE f.owner_kind = ? \
                         AND f.removed_at IS NULL))",
            image = super::image_owner::first_image_sql("series"),
            files = super::episode_files_sql("e.id"),
        );
        let mut args: Vec<db::Value> = vec![OWNER_EPISODE.into(), OWNER_EPISODE.into()];
        args.extend(super::image_owner::has_image_args(
            OWNER_SERIES,
            IMAGE_POSTER,
        ));
        args.extend(super::image_owner::has_image_args(
            OWNER_SERIES,
            IMAGE_BACKDROP,
        ));
        args.extend([q.library_id.clone().into(), OWNER_EPISODE.into()]);
        if !q.search.is_empty() {
            let (clause, clause_args) = self.title_search(OWNER_SERIES, &q.library_id, &q.search);
            query.push_str(" AND ");
            query.push_str(&clause);
            args.extend(clause_args);
        }
        if let Some(after) = &q.after {
            let col = self.sort_col();
            query.push_str(&format!(" AND ({col} > ? OR ({col} = ? AND id > ?))"));
            args.push(after.sort_title.clone().into());
            args.push(after.sort_title.clone().into());
            args.push(after.id.clone().into());
        }
        query.push_str(&format!(" ORDER BY {}, id LIMIT ?", self.sort_col()));
        args.push(q.limit.into());
        let mut builder = self.db.query(&query);
        for arg in args {
            builder = builder.bind(arg);
        }
        let rows = builder.fetch_all(&self.db).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(SeriesListing {
                series: scan_series(row)?,
                playable: row.get("playable")?,
                available: row.get("available")?,
                poster: row.get("poster_id")?,
                backdrop: row.get("backdrop_id")?,
            });
        }
        Ok(out)
    }

    /// Inserts `season`, filling id and the timestamps. Its monitored flag
    /// follows the series' `monitor_new_seasons` (see
    /// [`Self::new_season_flag`]); its episodes inherit the flag.
    pub async fn create_season(&self, season: &mut Season) -> Result<()> {
        if season.id.is_empty() {
            season.id = new_id();
        }
        season.added_at = Timestamp(self.now());
        season.updated_at = season.added_at;
        let monitored = self.new_season_flag(season).await?;
        let insert = format!(
            "INSERT INTO seasons ({SEASON_COLS}, monitored) VALUES ({})",
            placeholders(9)
        );
        self.db
            .query(&insert)
            .bind(season.id.clone())
            .bind(season.series_id.clone())
            .bind(season.number)
            .bind(str_or_null(&season.title))
            .bind(str_or_null(&season.overview))
            .bind(str_or_null(&season.air_date))
            .bind(season.added_at.0)
            .bind(season.updated_at.0)
            .bind(monitored)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The season with `id`.
    pub async fn get_season(&self, id: &str) -> Result<Season> {
        let mut db = DbRef::Db(&self.db);
        self.get_season_on(&mut db, id).await
    }

    /// As [`Self::get_season`], on one held connection.
    pub async fn get_season_on(&self, db: &mut DbRef<'_>, id: &str) -> Result<Season> {
        let query = format!("SELECT {SEASON_COLS} FROM seasons WHERE id = ?");
        let row = self
            .db
            .query(&query)
            .bind(id.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            Some(row) => scan_season(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The season with `number` in the series.
    pub async fn find_season(&self, series_id: &str, number: i64) -> Result<Season> {
        let mut db = DbRef::Db(&self.db);
        self.find_season_on(&mut db, series_id, number).await
    }

    /// As [`Self::find_season`], on one held connection.
    pub(crate) async fn find_season_on(
        &self,
        db: &mut DbRef<'_>,
        series_id: &str,
        number: i64,
    ) -> Result<Season> {
        let query = format!("SELECT {SEASON_COLS} FROM seasons WHERE series_id = ? AND number = ?");
        let row = self
            .db
            .query(&query)
            .bind(series_id.to_string())
            .bind(number)
            .fetch_optional_on(db)
            .await?;
        match row {
            Some(row) => scan_season(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The series' seasons ordered by number.
    pub async fn list_seasons(&self, series_id: &str) -> Result<Vec<Season>> {
        let mut db = DbRef::Db(&self.db);
        self.list_seasons_on(&mut db, series_id).await
    }

    /// As [`Self::list_seasons`], on one held connection.
    pub async fn list_seasons_on(
        &self,
        db: &mut DbRef<'_>,
        series_id: &str,
    ) -> Result<Vec<Season>> {
        let query =
            format!("SELECT {SEASON_COLS} FROM seasons WHERE series_id = ? ORDER BY number");
        let rows = db
            .query(&query)
            .bind(series_id.to_string())
            .fetch_all_on(db)
            .await?;
        rows.iter().map(scan_season).collect()
    }

    /// Inserts `episode` when its id is empty and updates it otherwise.
    pub async fn save_episode(&self, episode: &mut Episode) -> Result<()> {
        let refs = self.index_refs(&[IndexRef {
            kind: OWNER_EPISODE.to_string(),
            id: episode.id.clone(),
            tree: false,
        }]);
        let mut tx = self.db.begin().await?;
        if episode.id.is_empty() {
            episode.id = new_id();
            if episode.match_status.is_empty() {
                episode.match_status = MATCH_UNMATCHED.to_string();
            }
            episode.added_at = Timestamp(self.now());
            episode.updated_at = episode.added_at;
            // A new episode inherits its season's monitored flag, unless an
            // open request names its season.
            let monitored = monitoring::new_episode_flag_tx(
                &mut tx,
                &episode.season_id,
                episode.number,
                &episode.air_date,
            )
            .await?;
            let insert = format!(
                "INSERT INTO episodes ({EPISODE_COLS}, monitored) VALUES ({})",
                placeholders(16)
            );
            tx.execute(
                tx.query(&insert)
                    .bind(episode.id.clone())
                    .bind(episode.season_id.clone())
                    .bind(episode.series_id.clone())
                    .bind(episode.number)
                    .bind(int_or_null(episode.absolute_number))
                    .bind(episode.title.clone())
                    .bind(str_or_null(&episode.overview))
                    .bind(str_or_null(&episode.air_date))
                    .bind(int_or_null(episode.runtime_s))
                    .bind(episode.match_status.clone())
                    .bind(list_json(&episode.locked_fields))
                    .bind(ms_or_null(episode.metadata_updated_at))
                    .bind(episode.added_at.0)
                    .bind(episode.updated_at.0)
                    .bind(false)
                    .bind(monitored),
            )
            .await?;
        } else {
            if episode.match_status.is_empty() {
                episode.match_status = MATCH_UNMATCHED.to_string();
            }
            episode.updated_at = Timestamp(self.now());
            let n = tx
                .execute(
                    tx.query(
                        "UPDATE episodes SET season_id = ?, series_id = ?, number = ?, absolute_number = ?, \
                         title = ?, overview = ?, air_date = ?, runtime_s = ?, match_status = ?, \
                         locked_fields = ?, metadata_updated_at = ?, updated_at = ? WHERE id = ?",
                    )
                    .bind(episode.season_id.clone())
                    .bind(episode.series_id.clone())
                    .bind(episode.number)
                    .bind(int_or_null(episode.absolute_number))
                    .bind(episode.title.clone())
                    .bind(str_or_null(&episode.overview))
                    .bind(str_or_null(&episode.air_date))
                    .bind(int_or_null(episode.runtime_s))
                    .bind(episode.match_status.clone())
                    .bind(list_json(&episode.locked_fields))
                    .bind(ms_or_null(episode.metadata_updated_at))
                    .bind(episode.updated_at.0)
                    .bind(episode.id.clone()),
                )
                .await?;
            if n == 0 {
                return Err(Error::NotFound);
            }
        }
        self.commit_with(tx, &refs).await
    }

    /// The episode with `id`.
    pub async fn get_episode(&self, id: &str) -> Result<Episode> {
        let mut db = DbRef::Db(&self.db);
        self.get_episode_on(&mut db, id).await
    }

    /// As [`Self::get_episode`], on one held connection.
    pub async fn get_episode_on(&self, db: &mut DbRef<'_>, id: &str) -> Result<Episode> {
        let query = format!("SELECT {EPISODE_COLS} FROM episodes WHERE id = ?");
        let row = self
            .db
            .query(&query)
            .bind(id.to_string())
            .fetch_optional_on(db)
            .await?;
        match row {
            Some(row) => scan_episode(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The episode with `number` in the season.
    pub async fn find_episode(&self, season_id: &str, number: i64) -> Result<Episode> {
        let query =
            format!("SELECT {EPISODE_COLS} FROM episodes WHERE season_id = ? AND number = ?");
        let row = self
            .db
            .query(&query)
            .bind(season_id.to_string())
            .bind(number)
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => scan_episode(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The season's episodes ordered by number.
    pub async fn list_episodes(&self, season_id: &str) -> Result<Vec<Episode>> {
        let mut db = DbRef::Db(&self.db);
        self.list_episodes_on(&mut db, season_id).await
    }

    /// As [`Self::list_episodes`], on one held connection.
    pub async fn list_episodes_on(
        &self,
        db: &mut DbRef<'_>,
        season_id: &str,
    ) -> Result<Vec<Episode>> {
        let query =
            format!("SELECT {EPISODE_COLS} FROM episodes WHERE season_id = ? ORDER BY number");
        let rows = db
            .query(&query)
            .bind(season_id.to_string())
            .fetch_all_on(db)
            .await?;
        rows.iter().map(scan_episode).collect()
    }

    /// Per season of a series: how many episodes it has, and how many of them
    /// have a file. One grouped query; a season without episodes is absent.
    pub(crate) async fn season_episode_counts_on(
        &self,
        db: &mut DbRef<'_>,
        series_id: &str,
    ) -> Result<std::collections::HashMap<String, (i64, i64)>> {
        let rows = db
            .query(
                "SELECT season_id, COUNT(*) AS total, COUNT(CASE WHEN has_file THEN 1 END) AS available \
                 FROM episodes WHERE series_id = ? GROUP BY season_id",
            )
            .bind(series_id.to_string())
            .fetch_all_on(db)
            .await?;
        rows.iter()
            .map(|row| {
                Ok((
                    row.get("season_id")?,
                    (row.get("total")?, row.get("available")?),
                ))
            })
            .collect()
    }

    /// The episode's live files ordered by rel_path.
    pub async fn list_episode_files(&self, episode_id: &str) -> Result<Vec<VideoFile>> {
        let mut db = DbRef::Db(&self.db);
        self.list_episode_files_on(&mut db, episode_id).await
    }

    /// As [`Self::list_episode_files`], on one held connection.
    pub async fn list_episode_files_on(
        &self,
        db: &mut DbRef<'_>,
        episode_id: &str,
    ) -> Result<Vec<VideoFile>> {
        let query = format!(
            "SELECT {OWNED_FILE_COLS} FROM owned_files WHERE owner_kind = ? AND owner_id = ? \
             AND removed_at IS NULL ORDER BY rel_path"
        );
        let rows = db
            .query(&query)
            .bind(OWNER_EPISODE)
            .bind(episode_id.to_string())
            .fetch_all_on(db)
            .await?;
        rows.iter().map(scan_file).collect()
    }

    /// The live files of all episodes in a season.
    pub async fn list_season_episode_files(&self, season_id: &str) -> Result<Vec<VideoFile>> {
        let mut db = DbRef::Db(&self.db);
        self.list_season_episode_files_on(&mut db, season_id).await
    }

    /// As [`Self::list_season_episode_files`], on one held connection.
    pub(crate) async fn list_season_episode_files_on(
        &self,
        db: &mut DbRef<'_>,
        season_id: &str,
    ) -> Result<Vec<VideoFile>> {
        let query = format!(
            "SELECT {OWNED_FILE_COLS} FROM owned_files \
             WHERE owner_kind = ? AND removed_at IS NULL AND owner_id IN \
             (SELECT id FROM episodes WHERE season_id = ?) ORDER BY rel_path"
        );
        let rows = db
            .query(&query)
            .bind(OWNER_EPISODE)
            .bind(season_id.to_string())
            .fetch_all_on(db)
            .await?;
        rows.iter().map(scan_file).collect()
    }

    // --- files and tracks ----------------------------------------------

    /// Points the live file `id` at `new_rel` after its file was renamed on
    /// disk. `old_rel` must still be its path, so a row a scan changed in the
    /// meantime is left alone (`Ok(false)`). A soft-deleted row that holds
    /// `new_rel` is dropped first: its file is gone, and the path is unique.
    pub async fn rename_video_file(&self, id: &str, old_rel: &str, new_rel: &str) -> Result<bool> {
        let mut tx = self.db.begin().await?;
        self.db
            .query(
                "DELETE FROM video_files WHERE library_id = (SELECT library_id FROM video_files WHERE id = ?) \
                 AND rel_path = ? AND removed_at IS NOT NULL AND id <> ?",
            )
            .bind(id.to_string())
            .bind(new_rel.to_string())
            .bind(id.to_string())
            .execute_tx(&mut tx)
            .await?;
        let done = self
            .db
            .query(
                "UPDATE video_files SET rel_path = ? WHERE id = ? AND rel_path = ? AND removed_at IS NULL",
            )
            .bind(new_rel.to_string())
            .bind(id.to_string())
            .bind(old_rel.to_string())
            .execute_tx(&mut tx)
            .await?;
        tx.commit().await?;
        if done > 0 {
            self.tree_changed();
            if let Ok(file) = self.get_video_file(id).await {
                self.apply_file_quality(id, &file.library_id, new_rel).await;
            }
        }
        Ok(done > 0)
    }

    /// Inserts `file` when its id is empty and updates it otherwise, then
    /// replaces the file's tracks.
    pub async fn save_video_file(&self, file: &mut VideoFile, tracks: &mut [Track]) -> Result<()> {
        let insert = file.id.is_empty();
        self.write_video_file(file, tracks, insert).await
    }

    /// Inserts `file` under its own id when it has one (an on-demand file,
    /// whose post list is named by the id its import chose), else a new id.
    pub async fn add_video_file(&self, file: &mut VideoFile, tracks: &mut [Track]) -> Result<()> {
        self.write_video_file(file, tracks, true).await
    }

    async fn write_video_file(
        &self,
        file: &mut VideoFile,
        tracks: &mut [Track],
        insert: bool,
    ) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let mut refs: Vec<IndexRef> = Vec::new();
        let mut old_episode: Option<String> = None;
        // A read by a later episode of the file names that one as the owner.
        if !insert
            && file.later.is_none()
            && later_episodes(&mut tx, &file.id)
                .await?
                .contains(&file.owner_id)
        {
            file.owner_id = tx
                .fetch_one(
                    tx.query("SELECT owner_id FROM video_files WHERE id = ?")
                        .bind(file.id.clone()),
                )
                .await?
                .get("owner_id")?;
        }
        if insert {
            if file.id.is_empty() {
                file.id = new_id();
            }
            file.added_at = Timestamp(self.now());
            let insert = format!(
                "INSERT INTO video_files ({FILE_TABLE_COLS}) VALUES ({})",
                placeholders(14)
            );
            tx.execute(
                tx.query(&insert)
                    .bind(file.id.clone())
                    .bind(file.owner_kind.clone())
                    .bind(file.owner_id.clone())
                    .bind(file.library_id.clone())
                    .bind(file.rel_path.clone())
                    .bind(file.size)
                    .bind(file.mtime.0)
                    .bind(file.version.clone())
                    .bind(str_or_null(&file.edition))
                    .bind(str_or_null(&file.container))
                    .bind(int_or_null(file.duration_ms))
                    .bind(ms_or_null(file.probed_at))
                    .bind(file.added_at.0)
                    .bind(ms_or_null(file.removed_at)),
            )
            .await?;
        } else {
            let previous = tx
                .fetch_optional(
                    tx.query("SELECT owner_kind, owner_id FROM video_files WHERE id = ?")
                        .bind(file.id.clone()),
                )
                .await?;
            let Some(previous) = previous else {
                return Err(Error::NotFound);
            };
            let old_kind: String = previous.get("owner_kind")?;
            let old_id: String = previous.get("owner_id")?;
            if old_kind != file.owner_kind || old_id != file.owner_id {
                refs.extend(file_owner_refs(&old_kind, &old_id));
                if old_kind == OWNER_EPISODE {
                    old_episode = Some(old_id.clone());
                }
            }
            let n = tx
                .execute(
                    tx.query(
                        "UPDATE video_files SET owner_kind = ?, owner_id = ?, rel_path = ?, size = ?, \
                         mtime_ms = ?, version = ?, edition = ?, container = ?, duration_ms = ?, \
                         probed_at = ?, removed_at = ? WHERE id = ?",
                    )
                    .bind(file.owner_kind.clone())
                    .bind(file.owner_id.clone())
                    .bind(file.rel_path.clone())
                    .bind(file.size)
                    .bind(file.mtime.0)
                    .bind(file.version.clone())
                    .bind(str_or_null(&file.edition))
                    .bind(str_or_null(&file.container))
                    .bind(int_or_null(file.duration_ms))
                    .bind(ms_or_null(file.probed_at))
                    .bind(ms_or_null(file.removed_at))
                    .bind(file.id.clone()),
                )
                .await?;
            if n == 0 {
                return Err(Error::NotFound);
            }
        }
        if !file.media_info.is_empty() {
            // An unchanged probe is not written again.
            tx.execute(
                tx.query(
                    "INSERT INTO video_file_media (file_id, media_info) VALUES (?, ?) \
                     ON CONFLICT (file_id) DO UPDATE SET media_info = excluded.media_info \
                     WHERE video_file_media.media_info <> excluded.media_info",
                )
                .bind(file.id.clone())
                .bind(file.media_info.clone()),
            )
            .await?;
        } else if !insert {
            tx.execute(
                tx.query("DELETE FROM video_file_media WHERE file_id = ?")
                    .bind(file.id.clone()),
            )
            .await?;
        }
        tx.execute(
            tx.query("DELETE FROM tracks WHERE video_file_id = ?")
                .bind(file.id.clone()),
        )
        .await?;
        for track in tracks.iter_mut() {
            track.id = new_id();
            track.video_file_id = file.id.clone();
            tx.execute(
                tx.query(
                    "INSERT INTO tracks \
                     (id, video_file_id, type, number, codec, language, title, is_default, is_forced, \
                      channels, width, height, hdr_format, profile) \
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(track.id.clone())
                .bind(track.video_file_id.clone())
                .bind(track.r#type.clone())
                .bind(track.number)
                .bind(str_or_null(&track.codec))
                .bind(str_or_null(&track.language))
                .bind(str_or_null(&track.title))
                .bind(track.default)
                .bind(track.forced)
                .bind(int_or_null(track.channels))
                .bind(int_or_null(track.width))
                .bind(int_or_null(track.height))
                .bind(str_or_null(&track.hdr_format))
                .bind(str_or_null(&track.profile)),
            )
            .await?;
        }
        let later = match &file.later {
            Some(later) => set_later_episodes(&mut tx, &file.id, &file.owner_id, later).await?,
            None => later_episodes(&mut tx, &file.id).await?,
        };
        for id in old_episode.iter().chain(&later) {
            sync_has_file(&mut tx, id).await?;
        }
        refs.extend(episode_refs(&later));
        if file.owner_kind == OWNER_EPISODE {
            sync_has_file(&mut tx, &file.owner_id).await?;
        }
        refs.extend(file_owner_refs(&file.owner_kind, &file.owner_id));
        self.reindex(&mut tx, &refs).await?;
        self.touch_library(&mut tx, &file.library_id).await?;
        tx.commit().await?;
        if !file.removed() {
            self.apply_file_quality(&file.id, &file.library_id, &file.rel_path)
                .await;
        }
        self.tree_changed();
        Ok(())
    }

    /// The file with `id`.
    pub async fn get_video_file(&self, id: &str) -> Result<VideoFile> {
        let query = format!("SELECT {FILE_COLS} FROM video_files WHERE id = ?");
        let row = self
            .db
            .query(&query)
            .bind(id.to_string())
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => scan_file(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The files of every library, not removed, whose stored probe is out of
    /// date and that the current prober did not fail on yet: what is read
    /// again once after an update (see [`crate::probe`]). By path in each
    /// library.
    pub async fn files_to_reread(&self) -> Result<Vec<crate::probe::OldFile>> {
        const PAGE: usize = 500;
        let query = format!(
            "SELECT {FILE_COLS} FROM video_files \
             WHERE id > ? AND removed_at IS NULL AND probed_at IS NOT NULL ORDER BY id LIMIT ?"
        );
        let mut out = Vec::new();
        let mut after = String::new();
        loop {
            let rows = self
                .db
                .query(&query)
                .bind(after.as_str())
                .bind(PAGE as i64)
                .fetch_all(&self.db)
                .await?;
            for row in &rows {
                let file = scan_file(row)?;
                after.clone_from(&file.id);
                if crate::probe::stale(&file) && !crate::probe::tried(&file) {
                    out.push(crate::probe::OldFile {
                        id: file.id,
                        library_id: file.library_id,
                        rel_path: file.rel_path,
                        version: file.version,
                    });
                }
            }
            if rows.len() < PAGE {
                break;
            }
        }
        out.sort_by(|a, b| (&a.library_id, &a.rel_path).cmp(&(&b.library_id, &b.rel_path)));
        Ok(out)
    }

    /// Notes that the current prober failed on `file` (see
    /// [`crate::probe::tried`]). Does nothing when the stored probe is not
    /// the one `file` was read with any more: another probe succeeded, or the
    /// file changed.
    pub async fn note_probe_tried(&self, file: &VideoFile) -> Result<()> {
        let Some(noted) = crate::probe::tried_media_info(file) else {
            return Ok(());
        };
        self.db
            .query(
                "UPDATE video_file_media SET media_info = ? WHERE file_id = ? AND media_info = ?",
            )
            .bind(noted)
            .bind(file.id.as_str())
            .bind(file.media_info.as_str())
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Files whose path contains every whitespace-separated word of `query`,
    /// by path, for the admin file browser's search. Port of `SearchFiles`.
    pub async fn search_files(&self, query: &str, limit: i64) -> Result<Vec<FileMatch>> {
        let terms: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if terms.is_empty() || limit <= 0 {
            return Ok(Vec::new());
        }
        let mut where_parts: Vec<String> = Vec::with_capacity(terms.len());
        let mut args: Vec<db::Value> = Vec::with_capacity(terms.len() + 1);
        for term in &terms {
            where_parts.push(r"LOWER(f.rel_path) LIKE ? ESCAPE '\'".to_string());
            args.push(format!("%{}%", escape_like(term)).into());
        }
        args.push(limit.into());
        let query = format!(
            "SELECT f.id, f.library_id, l.name, l.root_path, f.rel_path,
		f.owner_kind, f.owner_id, f.removed_at IS NOT NULL
		FROM video_files f JOIN libraries l ON l.id = f.library_id
		WHERE {} ORDER BY f.rel_path, f.id LIMIT ?",
            where_parts.join(" AND ")
        );
        let mut builder = self.db.query(&query);
        for arg in args {
            builder = builder.bind(arg);
        }
        let rows = builder
            .fetch_all(&self.db)
            .await
            .map_err(|e| Error::Message(format!("catalog: search files: {e}")))?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            // The last column is an expression, so the row is read by position,
            // as Go scanned it.
            out.push(FileMatch {
                id: row.get_index(0)?,
                library_id: row.get_index(1)?,
                library_name: row.get_index(2)?,
                root_path: row.get_index(3)?,
                rel_path: row.get_index(4)?,
                owner_kind: row.get_index(5)?,
                owner_id: row.get_index(6)?,
                removed: row.get_index(7)?,
            });
        }
        Ok(out)
    }

    /// Every file of the library, removed ones included.
    pub async fn list_video_files(&self, library_id: &str) -> Result<Vec<VideoFile>> {
        let query =
            format!("SELECT {FILE_COLS} FROM video_files WHERE library_id = ? ORDER BY rel_path");
        let rows = self
            .db
            .query(&query)
            .bind(library_id.to_string())
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan_file).collect()
    }

    /// Tracks of one file, ordered by type then number.
    pub async fn list_tracks(&self, video_file_id: &str) -> Result<Vec<Track>> {
        let mut db = DbRef::Db(&self.db);
        self.list_tracks_on(&mut db, video_file_id).await
    }

    /// As [`Self::list_tracks`], on one held connection.
    pub(crate) async fn list_tracks_on(
        &self,
        db: &mut DbRef<'_>,
        video_file_id: &str,
    ) -> Result<Vec<Track>> {
        let rows = db
            .query(
                "SELECT id, video_file_id, type, number, codec, language, title, is_default, is_forced, \
                 channels, width, height, hdr_format, profile FROM tracks \
                 WHERE video_file_id = ? ORDER BY type, number",
            )
            .bind(video_file_id.to_string())
            .fetch_all_on(db)
            .await?;
        read_tracks(&rows)
    }

    /// Tracks for all live episode files in a season.
    pub async fn list_season_tracks(&self, season_id: &str) -> Result<Vec<Track>> {
        let mut db = DbRef::Db(&self.db);
        self.list_season_tracks_on(&mut db, season_id).await
    }

    /// As [`Self::list_season_tracks`], on one held connection.
    pub(crate) async fn list_season_tracks_on(
        &self,
        db: &mut DbRef<'_>,
        season_id: &str,
    ) -> Result<Vec<Track>> {
        let rows = db
            .query(
                "SELECT id, video_file_id, type, number, codec, language, title, is_default, is_forced, \
                 channels, width, height, hdr_format, profile FROM tracks \
                 WHERE video_file_id IN (SELECT id FROM owned_files WHERE owner_kind = ? AND removed_at IS NULL \
                 AND owner_id IN (SELECT id FROM episodes WHERE season_id = ?)) ORDER BY type, number",
            )
            .bind(OWNER_EPISODE)
            .bind(season_id.to_string())
            .fetch_all_on(db)
            .await?;
        read_tracks(&rows)
    }

    /// Raw language tags on live, probed episode files, per track type.
    pub async fn list_series_track_languages(
        &self,
        series_id: &str,
    ) -> Result<std::collections::BTreeMap<String, Vec<String>>> {
        let rows = self
            .db
            .query(
                "SELECT DISTINCT t.type, t.language FROM tracks t \
                 JOIN video_files f ON f.id = t.video_file_id \
                 WHERE f.id IN (SELECT o.id FROM owned_files o WHERE o.owner_kind = ? \
                 AND o.owner_id IN (SELECT id FROM episodes WHERE series_id = ?)) AND f.removed_at IS NULL AND f.probed_at IS NOT NULL \
                 AND t.type IN ('audio', 'subtitle') AND t.language IS NOT NULL AND t.language <> ''",
            )
            .bind(OWNER_EPISODE)
            .bind(series_id.to_string())
            .fetch_all(&self.db)
            .await?;
        let mut out = std::collections::BTreeMap::new();
        out.insert("audio".to_string(), Vec::new());
        out.insert("subtitle".to_string(), Vec::new());
        for row in &rows {
            let kind: String = row.get("type")?;
            let language: String = row.get("language")?;
            out.entry(kind).or_default().push(language);
        }
        Ok(out)
    }

    /// Marks file `id` removed at `at`.
    pub async fn mark_file_removed(&self, id: &str, at: Timestamp) -> Result<()> {
        self.update_file(id, "removed_at = ?", vec![at.0.into()])
            .await?;
        self.tree_changed();
        Ok(())
    }

    /// Marks file `id` present again.
    pub async fn mark_file_restored(&self, id: &str) -> Result<()> {
        self.update_file(id, "removed_at = NULL", Vec::new())
            .await?;
        self.tree_changed();
        Ok(())
    }

    /// Rewrites a file's version string and nothing else: the scan uses it to
    /// move a row from the old `{size}-{mtime}-{dev}-{ino}` form to the
    /// current one without treating the file as changed.
    pub async fn set_file_version(&self, id: &str, version: &str) -> Result<()> {
        self.update_file(id, "version = ?", vec![version.to_string().into()])
            .await
    }

    async fn update_file(&self, id: &str, set: &str, args: Vec<db::Value>) -> Result<()> {
        let query = format!("UPDATE video_files SET {set} WHERE id = ?");
        let mut tx = self.db.begin().await?;
        let mut q = tx.query(&query);
        for arg in args {
            q = q.bind(arg);
        }
        let n = tx.execute(q.bind(id.to_string())).await?;
        if n == 0 {
            return Err(Error::NotFound);
        }
        self.touch_row_library(&mut tx, LibraryRowTable::VideoFiles, id)
            .await?;
        let owner = tx
            .fetch_one(
                tx.query("SELECT owner_kind, owner_id FROM video_files WHERE id = ?")
                    .bind(id.to_string()),
            )
            .await?;
        let mut refs = vec![IndexRef {
            kind: owner.get::<String>("owner_kind")?,
            id: owner.get::<String>("owner_id")?,
            tree: false,
        }];
        refs.extend(episode_refs(&later_episodes(&mut tx, id).await?));
        for episode in refs.iter().filter(|r| r.kind == OWNER_EPISODE) {
            sync_has_file(&mut tx, &episode.id).await?;
        }
        self.reindex(&mut tx, &refs).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records `scan_id` as the last scan that saw each of `ids`.
    pub async fn stamp_files(&self, ids: &[String], scan_id: &str) -> Result<()> {
        for batch in ids.chunks(FILE_BATCH) {
            let marks = std::iter::repeat_n("?", batch.len())
                .collect::<Vec<_>>()
                .join(",");
            let query = format!("UPDATE video_files SET scan_id = ? WHERE id IN ({marks})");
            let mut builder = self.db.query(&query).bind(scan_id.to_string());
            for id in batch {
                builder = builder.bind(id.clone());
            }
            builder.execute(&self.db).await?;
        }
        Ok(())
    }

    /// The library's live files on disk that `scan_id` did not stamp: the files
    /// a finished walk did not see. On-demand files (nothing on disk) are not
    /// walked and never listed. Only id and rel_path are filled.
    pub async fn unstamped_files(&self, library_id: &str, scan_id: &str) -> Result<Vec<VideoFile>> {
        let rows = self
            .db
            .query(
                "SELECT id, rel_path FROM video_files WHERE library_id = ? AND removed_at IS NULL \
                 AND (scan_id IS NULL OR scan_id <> ?) \
                 AND NOT EXISTS (SELECT 1 FROM stream_sources s WHERE s.file_id = video_files.id) \
                 ORDER BY rel_path",
            )
            .bind(library_id.to_string())
            .bind(scan_id.to_string())
            .fetch_all(&self.db)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(VideoFile {
                id: row.get("id")?,
                rel_path: row.get("rel_path")?,
                ..VideoFile::default()
            });
        }
        Ok(out)
    }

    // --- images, external ids and credits ------------------------------

    /// The libraries that some enabled user who is not an administrator has
    /// no grant for, in id order.
    pub async fn restricted_libraries(&self) -> Result<Vec<String>> {
        let mut db = DbRef::Db(&self.db);
        let rows = db
            .query(&format!(
                "SELECT DISTINCT id FROM ({RESTRICTED}) r ORDER BY id"
            ))
            .bind(false)
            .bind(false)
            .fetch_all_on(&mut db)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(row.get("id")?);
        }
        Ok(out)
    }

    /// Up to `limit` movies and series that have a poster, in random order,
    /// as `(owner_kind, owner_id)`. The sign-in page shows them to anyone,
    /// so they come only from libraries that every enabled user may see: a
    /// library that some user is not granted stays out, and a visitor
    /// learns nothing about it.
    pub async fn random_poster_owners(&self, limit: i64) -> Result<Vec<(String, String)>> {
        let mut db = DbRef::Db(&self.db);
        let has_poster = |alias| super::image_owner::has_image_sql(alias);
        let mut query = db.query(&format!(
            "SELECT owner_kind, owner_id FROM ( \
               SELECT ? AS owner_kind, m.id AS owner_id FROM movies m \
               WHERE {} AND m.library_id NOT IN ({RESTRICTED}) \
               UNION ALL \
               SELECT ? AS owner_kind, s.id AS owner_id FROM series s \
               WHERE {} AND s.library_id NOT IN ({RESTRICTED})) art \
             ORDER BY RANDOM() LIMIT ?",
            has_poster("m"),
            has_poster("s"),
        ));
        for owner_kind in [OWNER_MOVIE, OWNER_SERIES] {
            query = query.bind(owner_kind);
            for value in super::image_owner::has_image_args(owner_kind, IMAGE_POSTER) {
                query = query.bind(value);
            }
            query = query.bind(false).bind(false);
        }
        let rows = query.bind(limit).fetch_all_on(&mut db).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push((row.get("owner_kind")?, row.get("owner_id")?));
        }
        Ok(out)
    }

    /// The image kinds stored on each of the titles_metadata rows `ids`
    /// (owner kind `metadata`), among `kinds`, in one query. A row with
    /// none is absent from the map.
    pub async fn metadata_image_kinds(
        &self,
        ids: &[&str],
        kinds: &[&str],
    ) -> Result<std::collections::HashMap<String, Vec<String>>> {
        let mut out: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        if ids.is_empty() || kinds.is_empty() {
            return Ok(out);
        }
        let sql = format!(
            "SELECT DISTINCT owner_id, kind FROM images WHERE owner_kind = ? \
             AND owner_id IN ({}) AND kind IN ({}) AND file_path != '' \
             ORDER BY owner_id, kind",
            placeholders(ids.len()),
            placeholders(kinds.len())
        );
        let mut q = self.db.query(&sql).bind(OWNER_METADATA);
        for id in ids {
            q = q.bind(id.to_string());
        }
        for kind in kinds {
            q = q.bind(kind.to_string());
        }
        for row in q.fetch_all(&self.db).await? {
            out.entry(row.get("owner_id")?)
                .or_default()
                .push(row.get("kind")?);
        }
        Ok(out)
    }

    /// Images of one owner ordered by kind, creation time, id.
    pub async fn list_images(&self, owner_kind: &str, owner_id: &str) -> Result<Vec<Image>> {
        let mut db = DbRef::Db(&self.db);
        self.list_images_on(&mut db, owner_kind, owner_id).await
    }

    /// As [`Self::list_images`], on one held connection.
    pub(crate) async fn list_images_on(
        &self,
        db: &mut DbRef<'_>,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<Vec<Image>> {
        let rows = db
            .query(
                "SELECT id, owner_kind, owner_id, kind, file_path, source_url, created_at, last_viewed_at, size_bytes \
                 FROM images WHERE owner_kind = ? AND owner_id = ? ORDER BY kind, created_at, id",
            )
            .bind(owner_kind)
            .bind(owner_id.to_string())
            .fetch_all_on(db)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(Image {
                id: row.get("id")?,
                owner_kind: row.get("owner_kind")?,
                owner_id: row.get("owner_id")?,
                kind: row.get("kind")?,
                file_path: row.get("file_path")?,
                source_url: row.get::<Option<String>>("source_url")?.unwrap_or_default(),
                created_at: Timestamp(row.get("created_at")?),
                last_viewed_at: row.get::<Option<i64>>("last_viewed_at")?.map(Timestamp),
                size_bytes: row.get("size_bytes")?,
            });
        }
        Ok(out)
    }

    /// The image kinds of many rows `(owner_kind, row_id)` at once, counted as
    /// [`Self::list_art`] counts them: a title row has the kinds of its own
    /// images and of its metadata row's. One query, so a list of cards costs
    /// one round trip. A row without art is absent.
    pub async fn art_kinds(
        &self,
        owners: &[(&str, &str)],
    ) -> Result<std::collections::HashMap<(String, String), std::collections::HashSet<String>>>
    {
        let mut db = DbRef::Db(&self.db);
        self.art_kinds_on(&mut db, owners).await
    }

    /// As [`Self::art_kinds`], on one held connection.
    pub(crate) async fn art_kinds_on(
        &self,
        db: &mut DbRef<'_>,
        owners: &[(&str, &str)],
    ) -> Result<std::collections::HashMap<(String, String), std::collections::HashSet<String>>>
    {
        let mut by_kind: std::collections::BTreeMap<&str, Vec<&str>> =
            std::collections::BTreeMap::new();
        for &(owner_kind, row_id) in owners {
            by_kind.entry(owner_kind).or_default().push(row_id);
        }
        let mut out: std::collections::HashMap<_, std::collections::HashSet<String>> =
            std::collections::HashMap::new();
        if by_kind.is_empty() {
            return Ok(out);
        }
        let mut parts = Vec::new();
        let mut binds: Vec<String> = Vec::new();
        for (owner_kind, ids) in &by_kind {
            let marks = placeholders(ids.len());
            parts.push(format!(
                "SELECT owner_kind, owner_id AS row_id, kind FROM images \
                 WHERE owner_kind = ? AND owner_id IN ({marks})"
            ));
            binds.push((*owner_kind).to_string());
            binds.extend(ids.iter().map(|id| (*id).to_string()));
            if let Some(table) = TitleTable::of_owner(owner_kind) {
                // `owner_kind` is one of the title owner constants here (that is
                // what `of_owner` matched), so it is safe as a literal; a bound
                // parameter in a select list has no type on Postgres.
                parts.push(format!(
                    "SELECT '{owner_kind}' AS owner_kind, t.id AS row_id, i.kind FROM {} t \
                     JOIN images i ON i.owner_kind = ? AND i.owner_id = t.metadata_id \
                     WHERE t.id IN ({marks})",
                    table.as_sql()
                ));
                binds.push(OWNER_METADATA.to_string());
                binds.extend(ids.iter().map(|id| (*id).to_string()));
            }
        }
        let sql = parts.join(" UNION ALL ");
        let mut query = db.query(&sql);
        for value in binds {
            query = query.bind(value);
        }
        let rows = query.fetch_all_on(db).await?;
        for row in &rows {
            out.entry((row.get("owner_kind")?, row.get("row_id")?))
                .or_default()
                .insert(row.get("kind")?);
        }
        Ok(out)
    }

    /// The art of the library row `(owner_kind, row_id)`: for each image kind,
    /// the images of its metadata row when that has one, else the row's own
    /// (see [`super::image_owner`]). Other owners list their own images.
    /// Ordered by kind, creation time, id.
    pub async fn list_art(&self, owner_kind: &str, row_id: &str) -> Result<Vec<Image>> {
        let mut db = DbRef::Db(&self.db);
        self.list_art_on(&mut db, owner_kind, row_id).await
    }

    /// As [`Self::list_art`], on one held connection.
    pub(crate) async fn list_art_on(
        &self,
        db: &mut DbRef<'_>,
        owner_kind: &str,
        row_id: &str,
    ) -> Result<Vec<Image>> {
        let Some(table) = TitleTable::of_owner(owner_kind) else {
            return self.list_images_on(db, owner_kind, row_id).await;
        };
        let rows = db
            .query(&format!(
                "SELECT id, owner_kind, owner_id, kind, file_path, source_url, created_at, last_viewed_at, size_bytes \
                 FROM images WHERE (owner_kind = ? AND owner_id = (SELECT metadata_id FROM {} WHERE id = ?)) \
                 OR (owner_kind = ? AND owner_id = ?) \
                 ORDER BY kind, CASE WHEN owner_kind = ? THEN 0 ELSE 1 END, created_at, id",
                table.as_sql()
            ))
            .bind(OWNER_METADATA)
            .bind(row_id.to_string())
            .bind(owner_kind.to_string())
            .bind(row_id.to_string())
            .bind(OWNER_METADATA)
            .fetch_all_on(db)
            .await?;
        let mut out: Vec<Image> = Vec::with_capacity(rows.len());
        for row in &rows {
            let image = Image {
                id: row.get("id")?,
                owner_kind: row.get("owner_kind")?,
                owner_id: row.get("owner_id")?,
                kind: row.get("kind")?,
                file_path: row.get("file_path")?,
                source_url: row.get::<Option<String>>("source_url")?.unwrap_or_default(),
                created_at: Timestamp(row.get("created_at")?),
                last_viewed_at: row.get::<Option<i64>>("last_viewed_at")?.map(Timestamp),
                size_bytes: row.get("size_bytes")?,
            };
            // Rows come metadata owner first within a kind; the row's own
            // images of a kind its metadata row has are shadowed.
            let shadowed = out
                .iter()
                .any(|kept| kept.kind == image.kind && kept.owner_kind != image.owner_kind);
            if !shadowed {
                out.push(image);
            }
        }
        Ok(out)
    }

    /// Records a still view at most once per day.
    pub async fn touch_still_view(&self, id: &str) -> Result<()> {
        let now = self.now();
        self.db.query(&self.q("UPDATE images SET last_viewed_at = ? WHERE id = ? AND kind = ? AND (last_viewed_at IS NULL OR last_viewed_at < ?)"))
            .bind(now).bind(id.to_string()).bind(super::IMAGE_STILL).bind(now.saturating_sub(86_400_000))
            .execute(&self.db).await?;
        Ok(())
    }

    /// The provider ids of one owner.
    pub async fn external_ids(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let mut db = DbRef::Db(&self.db);
        self.external_ids_on(&mut db, owner_kind, owner_id).await
    }

    /// As [`Self::external_ids`], on one held connection.
    pub(crate) async fn external_ids_on(
        &self,
        db: &mut DbRef<'_>,
        owner_kind: &str,
        owner_id: &str,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let rows = db
            .query("SELECT provider, external_id FROM external_ids WHERE owner_kind = ? AND owner_id = ?")
            .bind(owner_kind)
            .bind(owner_id.to_string())
            .fetch_all_on(db)
            .await?;
        let mut out = std::collections::BTreeMap::new();
        for row in &rows {
            out.insert(row.get("provider")?, row.get("external_id")?);
        }
        Ok(out)
    }

    /// A bounded, deterministic credit list for one owner and kind.
    pub async fn list_credits(
        &self,
        owner_kind: &str,
        owner_id: &str,
        kind: &str,
        limit: i64,
    ) -> Result<Vec<StoredCredit>> {
        let mut db = DbRef::Db(&self.db);
        self.list_credits_on(&mut db, owner_kind, owner_id, kind, limit)
            .await
    }

    /// As [`Self::list_credits`], on one held connection.
    pub(crate) async fn list_credits_on(
        &self,
        db: &mut DbRef<'_>,
        owner_kind: &str,
        owner_id: &str,
        kind: &str,
        limit: i64,
    ) -> Result<Vec<StoredCredit>> {
        let rows = db
            .query(
                "SELECT p.id AS person_id, p.provider, p.provider_id, c.provider_credit_id, p.name, \
                 p.original_name, p.gender, p.known_for_department, p.popularity, p.profile_url, \
                 c.kind, c.character_name, c.department, c.job, c.billing_order, c.episode_count, \
                 CASE WHEN EXISTS (SELECT 1 FROM images i WHERE i.owner_kind = ? \
                 AND i.owner_id = p.id AND i.kind = ? AND i.file_path <> '') THEN 1 ELSE 0 END AS has_photo \
                 FROM credits c JOIN people p ON p.id = c.person_id \
                 WHERE c.owner_kind = ? AND c.owner_id = ? AND c.kind = ? \
                 ORDER BY CASE WHEN c.billing_order IS NULL THEN 1 ELSE 0 END, c.billing_order, p.name, \
                 p.provider, p.provider_id, c.provider_credit_id, c.character_name, c.department, c.job \
                 LIMIT ?",
            )
            .bind(super::OWNER_PERSON)
            .bind(super::IMAGE_PROFILE)
            .bind(owner_kind)
            .bind(owner_id.to_string())
            .bind(kind)
            .bind(limit)
            .fetch_all_on(db)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            let credit = Credit {
                provider: row.get("provider")?,
                provider_id: row.get("provider_id")?,
                credit_id: row.get("provider_credit_id")?,
                name: row.get("name")?,
                original_name: row.get("original_name")?,
                gender: row.get("gender")?,
                known_for_department: row.get("known_for_department")?,
                popularity: row.get("popularity")?,
                profile_url: row.get("profile_url")?,
                kind: row.get("kind")?,
                character: row.get("character_name")?,
                department: row.get("department")?,
                job: row.get("job")?,
                order: row.get::<Option<i64>>("billing_order")?,
                episode_count: row.get("episode_count")?,
            };
            out.push(StoredCredit {
                person_id: row.get("person_id")?,
                has_photo: row.get::<i64>("has_photo")? != 0,
                credit,
            });
        }
        Ok(out)
    }

    // --- stamps and counts ---------------------------------------------

    /// The stamps of the libraries in `ids`, or of every library when `all` is
    /// true, ordered by id.
    pub async fn library_stamps(&self, all: bool, ids: &[String]) -> Result<Vec<LibraryStamp>> {
        let mut db = DbRef::Db(&self.db);
        self.library_stamps_on(&mut db, all, ids).await
    }

    /// As [`Self::library_stamps`], on one held connection.
    pub(crate) async fn library_stamps_on(
        &self,
        db: &mut DbRef<'_>,
        all: bool,
        ids: &[String],
    ) -> Result<Vec<LibraryStamp>> {
        let mut query = "SELECT id, updated_at FROM libraries".to_string();
        let mut args: Vec<db::Value> = Vec::new();
        if !all {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            let marks = std::iter::repeat_n("?", ids.len())
                .collect::<Vec<_>>()
                .join(", ");
            query.push_str(&format!(" WHERE id IN ({marks})"));
            args.extend(ids.iter().cloned().map(db::Value::Text));
        }
        query.push_str(" ORDER BY id");
        let mut builder = db.query(&query);
        for arg in args {
            builder = builder.bind(arg);
        }
        let rows = builder.fetch_all_on(db).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(LibraryStamp {
                id: row.get("id")?,
                updated_at: row.get("updated_at")?,
            });
        }
        Ok(out)
    }

    /// One counts row per library, in name order, including empty libraries.
    pub async fn library_counts(&self) -> Result<Vec<LibraryCounts>> {
        self.library_counts_where("", Vec::new()).await
    }

    /// The counts row for one library, or [`Error::NotFound`].
    pub async fn library_counts_for(&self, id: &str) -> Result<LibraryCounts> {
        let rows = self
            .library_counts_where(" WHERE l.id = ?", vec![id.to_string().into()])
            .await?;
        rows.into_iter().next().ok_or(Error::NotFound)
    }

    async fn library_counts_where(
        &self,
        where_clause: &str,
        args: Vec<db::Value>,
    ) -> Result<Vec<LibraryCounts>> {
        let mut query = format!("{}{where_clause} ORDER BY l.name", library_counts_sql());
        query = self.q(&query);
        let mut builder = self.db.query(&query);
        for arg in args {
            builder = builder.bind(arg);
        }
        let rows = builder.fetch_all(&self.db).await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(LibraryCounts {
                library_id: row.get("id")?,
                movies: row.get("movies")?,
                series: row.get("series")?,
                seasons: row.get("seasons")?,
                episodes: row.get("episodes")?,
                files: row.get("files")?,
                unprobed: row.get("unprobed")?,
                unmatched: row.get("unmatched")?,
                size_bytes: row.get("size_bytes")?,
            });
        }
        Ok(out)
    }

    // --- collections ---------------------------------------------------

    /// The collection with `id`, or [`Error::NotFound`].
    pub async fn collection_by_id(&self, id: &str) -> Result<Collection> {
        let query = format!("SELECT {COLLECTION_COLS} FROM collections c WHERE c.id = ?");
        let row = self
            .db
            .query(&query)
            .bind(id.to_string())
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => scan_collection(&row),
            None => Err(Error::NotFound),
        }
    }

    /// The movies of collection `id` in release-date order, oldest first.
    pub async fn collection_members(&self, id: &str) -> Result<Vec<CollectionMember>> {
        let rows = self
            .db
            .query(
                "SELECT m.id, m.title, m.year, m.release_date FROM movies m \
                 WHERE m.collection_id = ? ORDER BY (m.release_date IS NULL), m.release_date, m.year, m.id",
            )
            .bind(id.to_string())
            .fetch_all(&self.db)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in &rows {
            out.push(CollectionMember {
                id: row.get("id")?,
                title: row.get("title")?,
                year: row.get::<Option<i64>>("year")?.unwrap_or(0),
                release_date: row
                    .get::<Option<String>>("release_date")?
                    .unwrap_or_default(),
            });
        }
        Ok(out)
    }

    /// Up to `limit` collections of `library_id` that hold at least `min_items`
    /// movies, ordered by name then id.
    pub async fn collections_page(
        &self,
        library_id: &str,
        min_items: i64,
        after_name: &str,
        after_id: &str,
        limit: i64,
    ) -> Result<Vec<Collection>> {
        let query = format!(
            "SELECT {COLLECTION_COLS} FROM collections c \
             WHERE c.library_id = ? AND (SELECT COUNT(*) FROM movies m WHERE m.collection_id = c.id) >= ? \
             AND (c.name > ? OR (c.name = ? AND c.id > ?)) \
             ORDER BY c.name, c.id LIMIT ?"
        );
        let rows = self
            .db
            .query(&query)
            .bind(library_id.to_string())
            .bind(min_items)
            .bind(after_name.to_string())
            .bind(after_name.to_string())
            .bind(after_id.to_string())
            .bind(limit)
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan_collection).collect()
    }

    /// [`collections_page`](Self::collections_page) over several libraries.
    pub async fn collections_across(
        &self,
        library_ids: &[String],
        all: bool,
        min_items: i64,
        after_name: &str,
        after_id: &str,
        limit: i64,
    ) -> Result<Vec<Collection>> {
        let mut args: Vec<db::Value> = Vec::new();
        let where_clause = if all {
            "1 = 1".to_string()
        } else {
            if library_ids.is_empty() {
                return Ok(Vec::new());
            }
            let marks = std::iter::repeat_n("?", library_ids.len())
                .collect::<Vec<_>>()
                .join(", ");
            args.extend(library_ids.iter().cloned().map(db::Value::Text));
            format!("c.library_id IN ({marks})")
        };
        args.push(min_items.into());
        args.push(after_name.to_string().into());
        args.push(after_name.to_string().into());
        args.push(after_id.to_string().into());
        args.push(limit.into());
        let query = format!(
            "SELECT {COLLECTION_COLS} FROM collections c \
             WHERE {where_clause} AND (SELECT COUNT(*) FROM movies m WHERE m.collection_id = c.id) >= ? \
             AND (c.name > ? OR (c.name = ? AND c.id > ?)) \
             ORDER BY c.name, c.id LIMIT ?"
        );
        let mut builder = self.db.query(&query);
        for arg in args {
            builder = builder.bind(arg);
        }
        let rows = builder.fetch_all(&self.db).await?;
        rows.iter().map(scan_collection).collect()
    }

    // --- shortcuts -----------------------------------------------------

    /// The user's shortcuts in position order, then id.
    pub async fn list_shortcuts(&self, user_id: &str) -> Result<Vec<Shortcut>> {
        let query = format!(
            "SELECT {SHORTCUT_COLS} FROM shortcuts WHERE user_id = ? ORDER BY position, id"
        );
        let rows = self
            .db
            .query(&query)
            .bind(user_id.to_string())
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan_shortcut).collect()
    }

    /// The user's shortcut `id`, or [`Error::NotFound`].
    pub async fn get_shortcut(&self, user_id: &str, id: &str) -> Result<Shortcut> {
        let query = format!("SELECT {SHORTCUT_COLS} FROM shortcuts WHERE id = ? AND user_id = ?");
        let row = self
            .db
            .query(&query)
            .bind(id.to_string())
            .bind(user_id.to_string())
            .fetch_optional(&self.db)
            .await?;
        match row {
            Some(row) => scan_shortcut(&row),
            None => Err(Error::NotFound),
        }
    }

    /// Inserts `shortcut` for its user, filling id and the timestamps.
    pub async fn create_shortcut(&self, shortcut: &mut Shortcut) -> Result<()> {
        shortcut.id = new_id();
        shortcut.created_at = Timestamp(self.now());
        shortcut.updated_at = shortcut.created_at;
        let insert = format!(
            "INSERT INTO shortcuts ({SHORTCUT_COLS}) VALUES ({})",
            placeholders(8)
        );
        self.db
            .query(&insert)
            .bind(shortcut.id.clone())
            .bind(shortcut.user_id.clone())
            .bind(shortcut.name.clone())
            .bind(shortcut.filter.clone())
            .bind(shortcut.pinned)
            .bind(shortcut.position)
            .bind(shortcut.created_at.0)
            .bind(shortcut.updated_at.0)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Writes the name, filter, pin and position of `shortcut`.
    pub async fn save_shortcut(&self, shortcut: &mut Shortcut) -> Result<()> {
        shortcut.updated_at = Timestamp(self.now());
        let n = self
            .db
            .query(
                "UPDATE shortcuts SET name = ?, filter = ?, pinned = ?, position = ?, updated_at = ? \
                 WHERE id = ? AND user_id = ?",
            )
            .bind(shortcut.name.clone())
            .bind(shortcut.filter.clone())
            .bind(shortcut.pinned)
            .bind(shortcut.position)
            .bind(shortcut.updated_at.0)
            .bind(shortcut.id.clone())
            .bind(shortcut.user_id.clone())
            .execute(&self.db)
            .await?;
        if n == 0 {
            return Err(Error::NotFound);
        }
        Ok(())
    }

    /// Removes the user's shortcut `id`, or [`Error::NotFound`].
    pub async fn delete_shortcut(&self, user_id: &str, id: &str) -> Result<()> {
        let n = self
            .db
            .query("DELETE FROM shortcuts WHERE id = ? AND user_id = ?")
            .bind(id.to_string())
            .bind(user_id.to_string())
            .execute(&self.db)
            .await?;
        if n == 0 {
            return Err(Error::NotFound);
        }
        Ok(())
    }
}

// --- row scans ---------------------------------------------------------

fn scan_library(row: &db::Row) -> Result<Library> {
    Ok(Library {
        id: row.get("id")?,
        name: row.get("name")?,
        kind: row.get("kind")?,
        storage_type: row.get("storage_type")?,
        root_path: row.get("root_path")?,
        scan_interval_s: row.get("scan_interval_s")?,
        scan_schedule: row.get("scan_schedule")?,
        auto_metadata: row.get("auto_metadata")?,
        watch_party_sharing: row.get("watch_party_sharing")?,
        last_scan_at: Timestamp(row.get::<Option<i64>>("last_scan_at")?.unwrap_or(0)),
        created_at: Timestamp(row.get("created_at")?),
    })
}

pub(crate) fn scan_movie_row(row: &db::Row) -> Result<Movie> {
    scan_movie(row)
}

pub(crate) fn scan_series_row(row: &db::Row) -> Result<Series> {
    scan_series(row)
}

fn scan_movie(row: &db::Row) -> Result<Movie> {
    Ok(Movie {
        id: row.get("id")?,
        library_id: row.get("library_id")?,
        title: row.get("title")?,
        sort_title: row.get("sort_title")?,
        year: row.get::<Option<i64>>("year")?.unwrap_or(0),
        match_status: row.get("match_status")?,
        added_at: Timestamp(row.get("added_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
        original_title: nullable(row, "original_title")?,
        original_language: nullable(row, "original_language")?,
        release_date: nullable(row, "release_date")?,
        runtime_s: row.get::<Option<i64>>("runtime_s")?.unwrap_or(0),
        status: nullable(row, "status")?,
        overview: nullable(row, "overview")?,
        tagline: nullable(row, "tagline")?,
        homepage: nullable(row, "homepage")?,
        content_rating: nullable(row, "content_rating")?,
        adult: row.get("adult")?,
        ratings: nullable(row, "ratings")?,
        genres: parse_list(row, "genres")?,
        keywords: parse_list(row, "keywords")?,
        production_companies: parse_list(row, "production_companies")?,
        production_countries: parse_list(row, "production_countries")?,
        spoken_languages: parse_list(row, "spoken_languages")?,
        collection_name: nullable(row, "collection_name")?,
        collection_id: nullable(row, "collection_id")?,
        locked_fields: parse_list(row, "locked_fields")?,
        metadata_updated_at: Timestamp(row.get::<Option<i64>>("metadata_updated_at")?.unwrap_or(0)),
        metadata_id: nullable(row, "metadata_id")?,
    })
}

fn scan_series(row: &db::Row) -> Result<Series> {
    Ok(Series {
        id: row.get("id")?,
        library_id: row.get("library_id")?,
        title: row.get("title")?,
        sort_title: row.get("sort_title")?,
        year: row.get::<Option<i64>>("year")?.unwrap_or(0),
        match_status: row.get("match_status")?,
        added_at: Timestamp(row.get("added_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
        original_title: nullable(row, "original_title")?,
        original_language: nullable(row, "original_language")?,
        first_air_date: nullable(row, "first_air_date")?,
        status: nullable(row, "status")?,
        overview: nullable(row, "overview")?,
        tagline: nullable(row, "tagline")?,
        homepage: nullable(row, "homepage")?,
        content_rating: nullable(row, "content_rating")?,
        adult: row.get("adult")?,
        ratings: nullable(row, "ratings")?,
        genres: parse_list(row, "genres")?,
        keywords: parse_list(row, "keywords")?,
        production_companies: parse_list(row, "production_companies")?,
        production_countries: parse_list(row, "production_countries")?,
        spoken_languages: parse_list(row, "spoken_languages")?,
        networks: parse_list(row, "networks")?,
        locked_fields: parse_list(row, "locked_fields")?,
        metadata_updated_at: Timestamp(row.get::<Option<i64>>("metadata_updated_at")?.unwrap_or(0)),
        metadata_id: nullable(row, "metadata_id")?,
    })
}

fn scan_season(row: &db::Row) -> Result<Season> {
    Ok(Season {
        id: row.get("id")?,
        series_id: row.get("series_id")?,
        number: row.get("number")?,
        title: nullable(row, "title")?,
        overview: nullable(row, "overview")?,
        air_date: nullable(row, "air_date")?,
        added_at: Timestamp(row.get("added_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
    })
}

/// The query for the library that holds the movie, series, season or episode
/// bound to it; `None` for another owner kind.
fn owner_library_sql(owner_kind: &str) -> Option<&'static str> {
    Some(match owner_kind {
        OWNER_MOVIE => "SELECT library_id FROM movies WHERE id = ?",
        OWNER_SERIES => "SELECT library_id FROM series WHERE id = ?",
        OWNER_SEASON => {
            "SELECT s.library_id FROM seasons n JOIN series s ON s.id = n.series_id WHERE n.id = ?"
        }
        OWNER_EPISODE => {
            "SELECT s.library_id FROM episodes e JOIN series s ON s.id = e.series_id WHERE e.id = ?"
        }
        _ => return None,
    })
}

/// Sets `episodes.has_file` of episode `id` from its live files. Every write
/// that adds, moves, removes or restores an episode file calls it in the same
/// transaction.
pub(crate) async fn sync_has_file(tx: &mut Tx, id: &str) -> Result<()> {
    tx.execute(
        tx.query(&format!(
            "UPDATE episodes SET has_file = {} WHERE id = ?",
            super::episode_has_live_file_sql("episodes.id")
        ))
        .bind(id.to_string()),
    )
    .await?;
    Ok(())
}

fn scan_episode(row: &db::Row) -> Result<Episode> {
    Ok(Episode {
        id: row.get("id")?,
        season_id: row.get("season_id")?,
        series_id: row.get("series_id")?,
        number: row.get("number")?,
        absolute_number: row.get::<Option<i64>>("absolute_number")?.unwrap_or(0),
        title: row.get("title")?,
        overview: nullable(row, "overview")?,
        air_date: nullable(row, "air_date")?,
        runtime_s: row.get::<Option<i64>>("runtime_s")?.unwrap_or(0),
        match_status: row.get("match_status")?,
        locked_fields: parse_list(row, "locked_fields")?,
        metadata_updated_at: Timestamp(row.get::<Option<i64>>("metadata_updated_at")?.unwrap_or(0)),
        has_file: row.get("has_file")?,
        added_at: Timestamp(row.get("added_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
    })
}

pub(crate) fn scan_file(row: &db::Row) -> Result<VideoFile> {
    Ok(VideoFile {
        id: row.get("id")?,
        owner_kind: row.get("owner_kind")?,
        owner_id: row.get("owner_id")?,
        library_id: row.get("library_id")?,
        rel_path: row.get("rel_path")?,
        size: row.get("size")?,
        mtime: Timestamp(row.get("mtime_ms")?),
        version: row.get("version")?,
        edition: nullable(row, "edition")?,
        container: nullable(row, "container")?,
        duration_ms: row.get::<Option<i64>>("duration_ms")?.unwrap_or(0),
        media_info: nullable(row, "media_info")?,
        probed_at: Timestamp(row.get::<Option<i64>>("probed_at")?.unwrap_or(0)),
        added_at: Timestamp(row.get("added_at")?),
        removed_at: Timestamp(row.get::<Option<i64>>("removed_at")?.unwrap_or(0)),
        later: None,
    })
}

fn scan_collection(row: &db::Row) -> Result<Collection> {
    Ok(Collection {
        id: row.get("id")?,
        library_id: row.get("library_id")?,
        provider: row.get("provider")?,
        provider_id: row.get("provider_id")?,
        name: row.get("name")?,
        overview: nullable(row, "overview")?,
        poster_url: nullable(row, "poster_url")?,
        backdrop_url: nullable(row, "backdrop_url")?,
        item_count: row.get_index(8)?,
    })
}

fn scan_shortcut(row: &db::Row) -> Result<Shortcut> {
    Ok(Shortcut {
        id: row.get("id")?,
        user_id: row.get("user_id")?,
        name: row.get("name")?,
        filter: row.get("filter")?,
        pinned: row.get("pinned")?,
        position: row.get("position")?,
        created_at: Timestamp(row.get("created_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
    })
}

fn read_tracks(rows: &[db::Row]) -> Result<Vec<Track>> {
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(Track {
            id: row.get("id")?,
            video_file_id: row.get("video_file_id")?,
            r#type: row.get("type")?,
            number: row.get("number")?,
            codec: nullable(row, "codec")?,
            language: nullable(row, "language")?,
            title: nullable(row, "title")?,
            default: row.get("is_default")?,
            forced: row.get("is_forced")?,
            channels: row.get::<Option<i64>>("channels")?.unwrap_or(0),
            width: row.get::<Option<i64>>("width")?.unwrap_or(0),
            height: row.get::<Option<i64>>("height")?.unwrap_or(0),
            hdr_format: nullable(row, "hdr_format")?,
            profile: nullable(row, "profile")?,
        });
    }
    Ok(out)
}

pub(crate) fn nullable(row: &db::Row, column: &str) -> Result<String> {
    Ok(row.get::<Option<String>>(column)?.unwrap_or_default())
}

pub(crate) fn parse_list(row: &db::Row, column: &str) -> Result<Vec<String>> {
    let raw = nullable(row, column)?;
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&raw).map_err(|e| Error::Message(format!("decode list: {e}")))
}

// --- helpers -----------------------------------------------------------

/// How many ids or paths one statement of the scan helpers writes.
pub(crate) const FILE_BATCH: usize = 500;

/// A random UUID version 4.
pub fn new_id() -> String {
    moss_platform::random::uuid_v4()
}

pub(crate) fn ms_or_null(time: Timestamp) -> db::Value {
    if time.is_zero() {
        db::Value::NullI64
    } else {
        db::Value::I64(time.0)
    }
}

pub(crate) fn str_or_null(value: &str) -> db::Value {
    if value.is_empty() {
        db::Value::NullText
    } else {
        db::Value::Text(value.to_string())
    }
}

pub(crate) fn int_or_null(value: i64) -> db::Value {
    if value == 0 {
        db::Value::NullI64
    } else {
        db::Value::I64(value)
    }
}

/// Encodes a list for a TEXT column; an empty list is NULL.
pub(crate) fn list_json(list: &[String]) -> db::Value {
    if list.is_empty() {
        return db::Value::NullText;
    }
    match serde_json::to_string(list) {
        Ok(text) => db::Value::Text(text),
        Err(_) => db::Value::NullText,
    }
}

impl Store {}

/// The number a title sorts by: the TMDB value when the list has one, else the
/// first value.
pub(crate) fn rating_score(raw: &str) -> db::Value {
    #[derive(serde::Deserialize)]
    struct Rating {
        source: String,
        value: f64,
    }
    let Ok(ratings) = serde_json::from_str::<Vec<Rating>>(raw) else {
        return db::Value::NullF64;
    };
    if ratings.is_empty() {
        return db::Value::NullF64;
    }
    let chosen = ratings
        .iter()
        .find(|r| r.source == "tmdb")
        .unwrap_or(&ratings[0]);
    db::Value::F64(chosen.value)
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 8);
    for c in value.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(crate) fn placeholders(n: usize) -> String {
    std::iter::repeat_n("?", n).collect::<Vec<_>>().join(", ")
}

fn file_owner_refs(owner_kind: &str, owner_id: &str) -> Vec<IndexRef> {
    if owner_kind.is_empty() || owner_id.is_empty() {
        return Vec::new();
    }
    vec![IndexRef {
        kind: owner_kind.to_string(),
        id: owner_id.to_string(),
        tree: false,
    }]
}

/// The counts of every library. `movies` and `series` count what the library's
/// own list shows.
fn library_counts_sql() -> String {
    let movies = super::titles::listed_sql(TitleTable::Movies, true);
    let series = super::titles::listed_sql(TitleTable::Series, true);
    format!(
        "SELECT l.id, \
    (SELECT COUNT(*) FROM movies WHERE movies.library_id = l.id AND {movies}) AS movies, \
    (SELECT COUNT(*) FROM series WHERE series.library_id = l.id AND {series}) AS series, \
    (SELECT COUNT(*) FROM seasons se JOIN series sr ON sr.id = se.series_id \
        WHERE sr.library_id = l.id AND se.number > 0 \
        AND EXISTS (SELECT 1 FROM episodes e WHERE e.season_id = se.id AND e.has_file)) AS seasons, \
    (SELECT COUNT(*) FROM episodes e JOIN series sr ON sr.id = e.series_id \
        WHERE sr.library_id = l.id AND e.has_file) AS episodes, \
    (SELECT COUNT(*) FROM video_files f \
        WHERE f.library_id = l.id AND f.removed_at IS NULL) AS files, \
    (SELECT COUNT(*) FROM video_files f \
        WHERE f.library_id = l.id AND f.removed_at IS NULL AND f.probed_at IS NULL) AS unprobed, \
    (SELECT COUNT(*) FROM movies m \
        WHERE m.library_id = l.id AND m.match_status = 'unmatched') \
    + (SELECT COUNT(*) FROM series sr \
        WHERE sr.library_id = l.id AND sr.match_status = 'unmatched') AS unmatched, \
    (SELECT COALESCE(SUM(f.size), 0) FROM video_files f \
        WHERE f.library_id = l.id AND f.removed_at IS NULL) AS size_bytes \
    FROM libraries l"
    )
}

/// A movie page query.
#[derive(Debug, Clone, Default)]
pub struct MovieQuery {
    /// The library to read.
    pub library_id: String,
    /// A title search; empty means no filter.
    pub search: String,
    /// Where the page starts.
    pub after: Option<MovieCursor>,
    /// Rows returned at most.
    pub limit: i64,
}

/// One file the admin search found by path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileMatch {
    /// The video-file id.
    pub id: String,
    /// The library it belongs to.
    pub library_id: String,
    /// The library's name.
    pub library_name: String,
    /// The library's root path.
    pub root_path: String,
    /// The path relative to the root.
    pub rel_path: String,
    /// The owner kind.
    pub owner_kind: String,
    /// The owner id.
    pub owner_id: String,
    /// Whether the file is gone from disk.
    pub removed: bool,
}

/// A movie's position in the `(sort_title, id)` order.
#[derive(Debug, Clone, Default)]
pub struct MovieCursor {
    /// The sort title of the last row.
    pub sort_title: String,
    /// Its id.
    pub id: String,
}

/// A series page query.
#[derive(Debug, Clone, Default)]
pub struct SeriesQuery {
    /// The library to read.
    pub library_id: String,
    /// A title search; empty means no filter.
    pub search: String,
    /// Where the page starts.
    pub after: Option<SeriesCursor>,
    /// Rows returned at most.
    pub limit: i64,
}

/// A series' position in the `(sort_title, id)` order.
#[derive(Debug, Clone, Default)]
pub struct SeriesCursor {
    /// The sort title of the last row.
    pub sort_title: String,
    /// Its id.
    pub id: String,
}

/// The library fields to change; `None` leaves a field alone.
#[derive(Debug, Clone, Default)]
pub struct LibraryPatch {
    /// A new name.
    pub name: Option<String>,
    /// A new scan interval in seconds.
    pub scan_interval_s: Option<i64>,
    /// A new scan schedule text.
    pub scan_schedule: Option<String>,
    /// A new automatic-lookup switch.
    pub auto_metadata: Option<bool>,
    /// A new Watch Party sharing switch.
    pub watch_party_sharing: Option<bool>,
}

/// What [`Store::delete_library`] removed.
#[derive(Debug, Clone, Default)]
pub struct DeletedLibrary {
    /// The removed files' ids, to invalidate caches.
    pub file_ids: Vec<String>,
    /// The removed image paths, relative to the data directory.
    pub image_paths: Vec<String>,
    /// The removed video files, relative to the library root.
    pub file_paths: Vec<String>,
}

/// One person's credit on a title.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Credit {
    /// The provider.
    pub provider: String,
    /// The provider's person id.
    pub provider_id: String,
    /// The provider's credit id.
    pub credit_id: String,
    /// The person's name.
    pub name: String,
    /// The person's original name.
    pub original_name: String,
    /// The person's gender.
    pub gender: i64,
    /// The department the person is known for.
    pub known_for_department: String,
    /// The person's popularity.
    pub popularity: f64,
    /// The absolute URL of the person's photo at the provider; empty when
    /// the provider has none.
    pub profile_url: String,
    /// `cast` or `crew`.
    pub kind: String,
    /// The character played.
    pub character: String,
    /// The department credited.
    pub department: String,
    /// The job credited.
    pub job: String,
    /// The billing order, when the provider gives one.
    pub order: Option<i64>,
    /// Episodes the credit covers.
    pub episode_count: i64,
}

/// A stored credit as read back: the provider's credit, the moss person it
/// belongs to, and whether that person has a stored photo.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoredCredit {
    /// The moss `people.id`.
    pub person_id: String,
    /// Whether the person has a stored profile photo.
    pub has_photo: bool,
    /// The credit.
    pub credit: Credit,
}

/// A credited person's photo source, as [`Store::replace_credits`] wrote it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PersonPhoto {
    /// The moss `people.id`.
    pub person_id: String,
    /// The provider's photo URL; empty when the person has none.
    pub profile_url: String,
}
