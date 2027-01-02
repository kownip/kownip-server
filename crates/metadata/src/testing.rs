//! The fakes and fixtures the metadata tests share, for the tests of this
//! crate and of the crates above it (feature `testing`): the in-memory fakes
//! the Go metadata tests use, `fakeStore` (an in-memory catalog with failure
//! injection) and `fakeProvider` (scripted answers that record calls); a
//! fixture over the real catalog store with a fake provider; and the image
//! helpers for the art tests.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::store::Store;
use super::{
    service, Candidate, CollectionRef, EpisodeInfo, Error, ImageRef, MovieInfo, Outcome, Provider,
    Query, Rating, Result, SeasonInfo, SeriesInfo, SeriesProvider, Service,
};
use moss_catalog::Store as CatalogStore;
use moss_catalog::{
    Credit, Episode, EpisodeUpdate, Image, Library, Movie, MovieUpdate, Season, Series,
    SeriesUpdate,
};
use moss_platform::timestamp::Timestamp;

/// Everything a fake store remembers.
#[derive(Default)]
pub struct FakeState {
    pub libraries: BTreeMap<String, Library>,
    pub movies: BTreeMap<String, Movie>,
    pub order: Vec<String>,
    pub ids: BTreeMap<String, BTreeMap<String, String>>,
    pub images: BTreeMap<String, Vec<Image>>,
    pub applied: Vec<MovieUpdate>,
    pub writes: i64,
    pub fail_get: BTreeMap<String, String>,
    pub replaced: i64,
    pub series: BTreeMap<String, Series>,
    pub series_order: Vec<String>,
    pub seasons: BTreeMap<String, Vec<Season>>,
    pub episodes: BTreeMap<String, Vec<Episode>>,
    pub series_applied: Vec<SeriesUpdate>,
    pub episode_applied: Vec<EpisodeUpdate>,
    pub sync: BTreeMap<String, Timestamp>,
    /// `(owner_kind, id)` of every [`Store::mark_match_tried`], in order.
    pub tried: Vec<(String, String)>,
}

/// An in-memory `metadata::Store`, following the documented semantics of the
/// catalog methods it stands in for.
#[derive(Default)]
pub struct FakeStore {
    state: Mutex<FakeState>,
    /// Cancels this token once the metadata is applied, as Go's `cancelStore`
    /// did to test a refresh cancelled between its writes and its images.
    pub cancel_on_apply: Mutex<Option<tokio_util::sync::CancellationToken>>,
}

impl FakeStore {
    pub fn new(movies: Vec<Movie>) -> FakeStore {
        let store = FakeStore::default();
        store.with(|state| {
            for movie in movies {
                state.order.push(movie.id.clone());
                state.movies.insert(movie.id.clone(), movie);
            }
        });
        store
    }

    /// Runs `f` on the state, panicking if a previous test faulted while
    /// holding the lock.
    pub fn with<R>(&self, f: impl FnOnce(&mut FakeState) -> R) -> R {
        let mut state = self.state.lock().expect("fake store");
        f(&mut state)
    }
}

#[async_trait]
impl Store for FakeStore {
    async fn get_library(&self, id: &str) -> moss_catalog::Result<Library> {
        self.with(|state| match state.libraries.get(id) {
            Some(library) => Ok(library.clone()),
            None => Err(moss_catalog::Error::NotFound),
        })
    }

    async fn find_by_external_id(
        &self,
        owner_kind: &str,
        provider: &str,
        external_id: &str,
    ) -> moss_catalog::Result<String> {
        self.with(|state| {
            let mut found: Vec<String> = Vec::new();
            for (owner, ids) in &state.ids {
                if ids.get(provider).map(|id| id.as_str()) != Some(external_id) {
                    continue;
                }
                let is_movie = state.movies.contains_key(owner);
                if (owner_kind == moss_catalog::OWNER_MOVIE) == is_movie {
                    found.push(owner.clone());
                }
            }
            match found.into_iter().next() {
                Some(owner) => Ok(owner),
                None => Err(moss_catalog::Error::NotFound),
            }
        })
    }

    async fn provider_sync_at(
        &self,
        provider: &str,
        scope: &str,
    ) -> moss_catalog::Result<Option<Timestamp>> {
        self.with(|state| Ok(state.sync.get(&format!("{provider}/{scope}")).copied()))
    }

    async fn set_provider_sync_at(
        &self,
        provider: &str,
        scope: &str,
        at: Timestamp,
    ) -> moss_catalog::Result<()> {
        self.with(|state| {
            state.sync.insert(format!("{provider}/{scope}"), at);
        });
        Ok(())
    }

    async fn get_movie(&self, id: &str) -> moss_catalog::Result<Movie> {
        self.with(|state| {
            if let Some(message) = state.fail_get.get(id) {
                return Err(moss_catalog::Error::Message(message.clone()));
            }
            state
                .movies
                .get(id)
                .cloned()
                .ok_or(moss_catalog::Error::NotFound)
        })
    }

    async fn list_movies(&self, library_id: &str) -> moss_catalog::Result<Vec<Movie>> {
        self.with(|state| {
            Ok(state
                .order
                .iter()
                .filter_map(|id| state.movies.get(id))
                .filter(|movie| movie.library_id == library_id)
                .cloned()
                .collect())
        })
    }

    async fn mark_match_tried(&self, owner_kind: &str, id: &str) -> moss_catalog::Result<()> {
        self.with(|state| state.tried.push((owner_kind.to_string(), id.to_string())));
        Ok(())
    }

    async fn apply_movie_metadata(
        &self,
        movie_id: &str,
        u: &MovieUpdate,
    ) -> moss_catalog::Result<()> {
        self.with(|state| {
            let Some(mut movie) = state.movies.get(movie_id).cloned() else {
                return Err(moss_catalog::Error::NotFound);
            };
            state.writes += 1;
            state.applied.push(u.clone());
            let locked = |field: &str| movie.locked_fields.iter().any(|f| f == field);
            if !locked("title") {
                movie.title = u.title.clone();
            }
            if !locked("overview") {
                movie.overview = u.overview.clone();
            }
            if !locked("year") {
                movie.year = u.year;
            }
            movie.sort_title = u.sort_title.clone();
            movie.match_status = u.match_status.clone();
            state.movies.insert(movie_id.to_string(), movie);
            Ok(())
        })?;
        let cancel = self
            .cancel_on_apply
            .lock()
            .ok()
            .and_then(|cancel| cancel.clone());
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
        Ok(())
    }

    async fn set_external_id(
        &self,
        _owner_kind: &str,
        owner_id: &str,
        provider: &str,
        external_id: &str,
    ) -> moss_catalog::Result<()> {
        self.with(|state| {
            state.writes += 1;
            state
                .ids
                .entry(owner_id.to_string())
                .or_default()
                .insert(provider.to_string(), external_id.to_string());
        });
        Ok(())
    }

    async fn external_ids(
        &self,
        _owner_kind: &str,
        owner_id: &str,
    ) -> moss_catalog::Result<BTreeMap<String, String>> {
        self.with(|state| Ok(state.ids.get(owner_id).cloned().unwrap_or_default()))
    }

    async fn replace_images(
        &self,
        _owner_kind: &str,
        owner_id: &str,
        image_kind: &str,
        images: &[Image],
    ) -> moss_catalog::Result<()> {
        self.with(|state| {
            state.writes += 1;
            state.replaced += 1;
            let kept: Vec<Image> = state
                .images
                .get(owner_id)
                .map(|list| {
                    list.iter()
                        .filter(|image| image.kind != image_kind)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let mut all = kept;
            all.extend_from_slice(images);
            state.images.insert(owner_id.to_string(), all);
        });
        Ok(())
    }

    async fn list_images(
        &self,
        _owner_kind: &str,
        owner_id: &str,
    ) -> moss_catalog::Result<Vec<Image>> {
        self.with(|state| {
            let mut images = state.images.get(owner_id).cloned().unwrap_or_default();
            images.sort_by(|a, b| a.kind.cmp(&b.kind));
            Ok(images)
        })
    }

    async fn stored_stills(&self) -> moss_catalog::Result<Vec<Image>> {
        self.with(|s| {
            Ok(s.images
                .values()
                .flatten()
                .filter(|i| i.kind == moss_catalog::IMAGE_STILL && !i.file_path.is_empty())
                .cloned()
                .collect())
        })
    }
    async fn evict_image(&self, id: &str) -> moss_catalog::Result<()> {
        self.with(|s| {
            for image in s.images.values_mut().flatten().filter(|i| i.id == id) {
                image.file_path.clear();
                image.size_bytes = None;
            }
        });
        Ok(())
    }
    async fn delete_images_of_kind(&self, kind: &str) -> moss_catalog::Result<Vec<String>> {
        self.with(|s| {
            let mut paths = Vec::new();
            for images in s.images.values_mut() {
                images.retain(|i| {
                    if i.kind == kind {
                        paths.push(i.file_path.clone());
                        false
                    } else {
                        true
                    }
                });
            }
            Ok(paths)
        })
    }

    async fn replace_credits(
        &self,
        _owner_kind: &str,
        _owner_id: &str,
        _provider: &str,
        _credits: &[Credit],
    ) -> moss_catalog::Result<Vec<moss_catalog::PersonPhoto>> {
        Ok(Vec::new())
    }

    async fn replace_series_guide(
        &self,
        _series_id: &str,
        _provider: &str,
        _external_id: &str,
        _seasons: &[moss_catalog::GuideSeason],
    ) -> moss_catalog::Result<moss_catalog::GuideStored> {
        Ok(moss_catalog::GuideStored::default())
    }

    /// Finds the stored rows of the episodes the guide lists. The fake does
    /// not create rows: tests seed the episodes they need.
    async fn ensure_guide_episodes(
        &self,
        series_id: &str,
        seasons: &[moss_catalog::GuideSeason],
        _create: bool,
    ) -> moss_catalog::Result<Vec<moss_catalog::GuideEpisodeRow>> {
        self.with(|state| {
            let mut rows = Vec::new();
            for listed in seasons {
                let Some(season) = state
                    .seasons
                    .get(series_id)
                    .and_then(|all| all.iter().find(|s| s.number == listed.number))
                else {
                    continue;
                };
                let stored = state.episodes.get(&season.id);
                for episode in &listed.episodes {
                    if let Some(row) =
                        stored.and_then(|all| all.iter().find(|e| e.number == episode.number))
                    {
                        rows.push(moss_catalog::GuideEpisodeRow {
                            episode: row.clone(),
                            season_number: listed.number,
                            created: false,
                        });
                    }
                }
            }
            Ok(rows)
        })
    }

    async fn drop_unlisted_episodes(
        &self,
        _series_id: &str,
        _seasons: &[moss_catalog::GuideSeason],
    ) -> moss_catalog::Result<Vec<String>> {
        Ok(Vec::new())
    }

    async fn regroup_episodes(
        &self,
        _series_id: &str,
        _plan: &moss_catalog::Regroup,
        _hook: Option<&dyn moss_catalog::RegroupHook>,
    ) -> moss_catalog::Result<moss_catalog::Regrouped> {
        Ok(moss_catalog::Regrouped::default())
    }

    async fn episode_order(&self, _series_id: &str) -> moss_catalog::Result<String> {
        Ok("seasons".to_string())
    }

    async fn link_guide_episodes(
        &self,
        _series_id: &str,
    ) -> moss_catalog::Result<moss_catalog::GuideLinks> {
        Ok(moss_catalog::GuideLinks::default())
    }

    async fn delete_episodes_without_files(&self) -> moss_catalog::Result<Vec<String>> {
        Ok(Vec::new())
    }

    async fn get_series(&self, id: &str) -> moss_catalog::Result<Series> {
        self.with(|state| {
            if let Some(message) = state.fail_get.get(id) {
                return Err(moss_catalog::Error::Message(message.clone()));
            }
            state
                .series
                .get(id)
                .cloned()
                .ok_or(moss_catalog::Error::NotFound)
        })
    }

    async fn list_series(&self, library_id: &str) -> moss_catalog::Result<Vec<Series>> {
        self.with(|state| {
            Ok(state
                .series_order
                .iter()
                .filter_map(|id| state.series.get(id))
                .filter(|series| series.library_id == library_id)
                .cloned()
                .collect())
        })
    }

    async fn apply_series_metadata(
        &self,
        series_id: &str,
        u: &SeriesUpdate,
    ) -> moss_catalog::Result<()> {
        self.with(|state| {
            let Some(mut series) = state.series.get(series_id).cloned() else {
                return Err(moss_catalog::Error::NotFound);
            };
            state.writes += 1;
            state.series_applied.push(u.clone());
            let locked = |field: &str| series.locked_fields.iter().any(|f| f == field);
            if !locked("title") {
                series.title = u.title.clone();
            }
            if !locked("overview") {
                series.overview = u.overview.clone();
            }
            if !locked("year") {
                series.year = u.year;
            }
            if !locked("tagline") {
                series.tagline = u.tagline.clone();
            }
            series.sort_title = u.sort_title.clone();
            series.match_status = u.match_status.clone();
            state.series.insert(series_id.to_string(), series);
            Ok(())
        })
    }

    async fn list_seasons(&self, series_id: &str) -> moss_catalog::Result<Vec<Season>> {
        self.with(|state| Ok(state.seasons.get(series_id).cloned().unwrap_or_default()))
    }

    async fn list_episodes(&self, season_id: &str) -> moss_catalog::Result<Vec<Episode>> {
        self.with(|state| Ok(state.episodes.get(season_id).cloned().unwrap_or_default()))
    }

    async fn apply_episode_metadata(
        &self,
        episode_id: &str,
        u: &EpisodeUpdate,
    ) -> moss_catalog::Result<()> {
        self.with(|state| {
            for (season_id, episodes) in state.episodes.iter_mut() {
                for episode in episodes.iter_mut() {
                    if episode.id != episode_id {
                        continue;
                    }
                    state.writes += 1;
                    state.episode_applied.push(u.clone());
                    let locked = |field: &str| episode.locked_fields.iter().any(|f| f == field);
                    if !locked("title") {
                        episode.title = u.title.clone();
                    }
                    if !locked("overview") {
                        episode.overview = u.overview.clone();
                    }
                    if !locked("air_date") {
                        episode.air_date = u.air_date.clone();
                    }
                    if !locked("runtime_s") {
                        episode.runtime_s = u.runtime_s;
                    }
                    if !locked("absolute_number") {
                        episode.absolute_number = u.absolute_number;
                    }
                    episode.match_status = u.match_status.clone();
                    let _ = season_id;
                    return Ok(());
                }
            }
            Err(moss_catalog::Error::NotFound)
        })
    }
}

/// A local HTTP server for image tests, serving `/poster` and `/backdrop`
/// (JPEG), `/png`, `/text` (HTML), `/missing` (404) and `/big` (21 MiB), and
/// counting hits, as Go's `httptest` fixture did.
pub struct MediaServer {
    /// `http://127.0.0.1:<port>`.
    pub url: String,
    hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    asked: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl MediaServer {
    pub async fn start() -> MediaServer {
        use axum::extract::State;
        use axum::routing::get;
        use axum::Router;

        type Count = std::sync::Arc<std::sync::atomic::AtomicUsize>;
        async fn poster(State(hits): State<Count>) -> impl axum::response::IntoResponse {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (
                [(http::header::CONTENT_TYPE, "image/jpeg")],
                "POSTER".as_bytes(),
            )
        }
        async fn backdrop(State(hits): State<Count>) -> impl axum::response::IntoResponse {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (
                [(http::header::CONTENT_TYPE, "image/jpeg; charset=binary")],
                "BACKDROP".as_bytes(),
            )
        }
        async fn png(State(hits): State<Count>) -> impl axum::response::IntoResponse {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (
                [(http::header::CONTENT_TYPE, "image/png")],
                "PNG".as_bytes(),
            )
        }
        async fn text(State(hits): State<Count>) -> impl axum::response::IntoResponse {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (
                [(http::header::CONTENT_TYPE, "text/html")],
                "<html>".as_bytes(),
            )
        }
        async fn missing(State(hits): State<Count>) -> impl axum::response::IntoResponse {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (
                http::StatusCode::NOT_FOUND,
                [(http::header::CONTENT_TYPE, "image/jpeg")],
                Vec::new(),
            )
        }
        async fn big(State(hits): State<Count>) -> impl axum::response::IntoResponse {
            hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            (
                [(http::header::CONTENT_TYPE, "image/jpeg")],
                vec![0u8; 21 << 20],
            )
        }

        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let app = Router::new()
            .route("/poster", get(poster))
            .route("/backdrop", get(backdrop))
            .route("/png", get(png))
            .route("/text", get(text))
            .route("/missing", get(missing))
            .route("/big", get(big))
            .with_state(std::sync::Arc::clone(&hits));
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = std::sync::Arc::clone(&asked);
        let app = app.layer(axum::middleware::map_request(
            move |request: axum::extract::Request| {
                log.lock().expect("log").push(request.uri().to_string());
                std::future::ready(request)
            },
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        MediaServer {
            url: format!("http://{addr}"),
            hits,
            asked,
            handle,
        }
    }

    /// The path and query of every request, in order.
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().expect("log").clone()
    }

    pub fn hits(&self) -> usize {
        self.hits.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl Drop for MediaServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

/// Why a scripted provider call fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    NotConfigured,
    Other,
}

impl Failure {
    pub fn error(self) -> Error {
        match self {
            Failure::Unavailable => Error::Unavailable("boom".to_string()),
            Failure::NotConfigured => Error::NotConfigured,
            Failure::Other => Error::message("boom"),
        }
    }
}

/// A provider returning scripted answers and recording calls, as Go's
/// `fakeProvider`; it implements `SeriesProvider` too.
#[derive(Default)]
pub struct ScriptedProvider {
    pub name: String,
    pub search: Vec<Candidate>,
    pub search_fail: Option<Failure>,
    pub infos: BTreeMap<String, MovieInfo>,
    pub movie_fail: Option<Failure>,
    /// Cancels this token when `movie` is called, to drive a refresh that is
    /// cancelled after it has begun.
    pub cancel_on_movie: Option<tokio_util::sync::CancellationToken>,
    pub not_found: Vec<String>,
    pub series_search: Vec<Candidate>,
    pub series_search_fail: Option<Failure>,
    pub series: BTreeMap<String, SeriesInfo>,
    pub series_fail: Option<Failure>,
    pub series_not_found: Vec<String>,
    pub seasons: BTreeMap<(String, i64), SeasonInfo>,
    pub season_fail: Option<Failure>,
    /// The aired-order seasons the provider's episode groups give; `None` means
    /// no group fits.
    pub groups: Option<Vec<moss_catalog::GuideSeason>>,
    /// The season counts the groups were asked for.
    pub group_requests: Mutex<Vec<i64>>,
    /// Fails every call while set, as Go's `lockedProvider.setFail`.
    pub fail: Mutex<Option<Failure>>,
    /// Every call made, across methods.
    pub calls: std::sync::atomic::AtomicUsize,
    pub searches: Mutex<Vec<Query>>,
    pub series_searches: Mutex<Vec<Query>>,
    pub fetches: Mutex<Vec<String>>,
    pub series_fetches: Mutex<Vec<String>>,
    pub season_fetches: Mutex<Vec<String>>,
    /// Episode credits by (season, episode); `None` means the provider has
    /// no per-episode credits, and an unlisted episode is not found.
    pub episode_credits: Option<BTreeMap<(i64, i64), Vec<moss_catalog::Credit>>>,
}

impl ScriptedProvider {
    pub fn new(name: &str) -> ScriptedProvider {
        ScriptedProvider {
            name: name.to_string(),
            ..ScriptedProvider::default()
        }
    }

    /// Makes every call fail (or stops doing so), for a test that changes the
    /// provider while jobs run.
    pub fn set_fail(&self, failure: Option<Failure>) {
        if let Ok(mut fail) = self.fail.lock() {
            *fail = failure;
        }
    }

    /// How many calls the provider answered, across methods.
    pub fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn enter(&self) -> Option<Failure> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.fail.lock().ok().and_then(|fail| *fail)
    }

    pub fn searches(&self) -> Vec<Query> {
        self.searches.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn fetches(&self) -> Vec<String> {
        self.fetches.lock().map(|f| f.clone()).unwrap_or_default()
    }

    pub fn series_fetches(&self) -> Vec<String> {
        self.series_fetches
            .lock()
            .map(|f| f.clone())
            .unwrap_or_default()
    }
}

#[async_trait]
impl super::Provider for ScriptedProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn search_movie(&self, q: &Query) -> Result<Vec<Candidate>> {
        if let Some(failure) = self.enter() {
            return Err(failure.error());
        }
        if let Ok(mut searches) = self.searches.lock() {
            searches.push(q.clone());
        }
        if let Some(failure) = self.search_fail {
            return Err(failure.error());
        }
        Ok(self.search.clone())
    }

    async fn movie(&self, external_id: &str) -> Result<MovieInfo> {
        if let Some(failure) = self.enter() {
            return Err(failure.error());
        }
        if let Ok(mut fetches) = self.fetches.lock() {
            fetches.push(external_id.to_string());
        }
        if let Some(cancel) = &self.cancel_on_movie {
            cancel.cancel();
        }
        if let Some(failure) = self.movie_fail {
            return Err(failure.error());
        }
        if self.not_found.iter().any(|id| id == external_id) {
            return Err(Error::not_found("not found"));
        }
        self.infos
            .get(external_id)
            .cloned()
            .ok_or_else(|| Error::not_found("not found"))
    }

    fn as_series(&self) -> Option<&dyn SeriesProvider> {
        Some(self)
    }
}

#[async_trait]
impl SeriesProvider for ScriptedProvider {
    fn as_episode_credits(&self) -> Option<&dyn super::EpisodeCreditsProvider> {
        self.episode_credits.as_ref().map(|_| self as _)
    }

    fn as_season_groups(&self) -> Option<&dyn super::SeasonGroupsProvider> {
        Some(self)
    }

    async fn search_series(&self, q: &Query) -> Result<Vec<Candidate>> {
        if let Some(failure) = self.enter() {
            return Err(failure.error());
        }
        if let Ok(mut searches) = self.series_searches.lock() {
            searches.push(q.clone());
        }
        if let Some(failure) = self.series_search_fail {
            return Err(failure.error());
        }
        Ok(self.series_search.clone())
    }

    async fn series(&self, external_id: &str) -> Result<SeriesInfo> {
        if let Some(failure) = self.enter() {
            return Err(failure.error());
        }
        if let Ok(mut fetches) = self.series_fetches.lock() {
            fetches.push(external_id.to_string());
        }
        if let Some(failure) = self.series_fail {
            return Err(failure.error());
        }
        if self.series_not_found.iter().any(|id| id == external_id) {
            return Err(Error::not_found("not found"));
        }
        self.series
            .get(external_id)
            .cloned()
            .ok_or_else(|| Error::not_found("not found"))
    }

    async fn season(&self, external_id: &str, season_number: i64) -> Result<SeasonInfo> {
        if let Some(failure) = self.enter() {
            return Err(failure.error());
        }
        if let Ok(mut fetches) = self.season_fetches.lock() {
            fetches.push(format!("{external_id}/{season_number}"));
        }
        if let Some(failure) = self.season_fail {
            return Err(failure.error());
        }
        self.seasons
            .get(&(external_id.to_string(), season_number))
            .cloned()
            .ok_or_else(|| Error::not_found("not found"))
    }
}

#[async_trait]
impl super::EpisodeCreditsProvider for ScriptedProvider {
    async fn episode_credits(
        &self,
        _series_id: &str,
        season: i64,
        episode: i64,
    ) -> Result<Vec<moss_catalog::Credit>> {
        self.episode_credits
            .as_ref()
            .and_then(|credits| credits.get(&(season, episode)))
            .cloned()
            .ok_or_else(|| Error::not_found("not found"))
    }
}

#[async_trait]
impl super::SeasonGroupsProvider for ScriptedProvider {
    async fn season_groups(
        &self,
        _series_id: &str,
        seasons: i64,
    ) -> Result<Option<Vec<moss_catalog::GuideSeason>>> {
        if let Ok(mut requests) = self.group_requests.lock() {
            requests.push(seasons);
        }
        Ok(self.groups.clone())
    }
}

/// A guide provider with a scripted answer that records the ids it was asked for.
pub struct ScriptedGuide {
    pub name: String,
    pub seasons: Vec<moss_catalog::GuideSeason>,
    pub failure: Option<Failure>,
    pub asked: Mutex<Vec<String>>,
}

impl ScriptedGuide {
    pub fn new(name: &str, seasons: Vec<moss_catalog::GuideSeason>) -> ScriptedGuide {
        ScriptedGuide {
            name: name.to_string(),
            seasons,
            failure: None,
            asked: Mutex::new(Vec::new()),
        }
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().map(|a| a.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl super::GuideProvider for ScriptedGuide {
    fn name(&self) -> &str {
        &self.name
    }

    async fn guide(&self, external_id: &str) -> Result<Vec<moss_catalog::GuideSeason>> {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(external_id.to_string());
        }
        match self.failure {
            Some(failure) => Err(failure.error()),
            None => Ok(self.seasons.clone()),
        }
    }
}

// --- a catalog store with a library and a fake provider -------------------

/// A refresh token that is never cancelled.
pub fn token() -> tokio_util::sync::CancellationToken {
    tokio_util::sync::CancellationToken::new()
}

/// Runs a movie or series refresh and folds Go's `(Outcome, error)` pair back
/// into a `Result`, for the tests whose subject is not the pair itself.
pub async fn outcome_of(service: &Service, id: &str, series: bool) -> Result<Outcome> {
    let (outcome, error) = if series {
        service.refresh_series(id, &token()).await
    } else {
        service.refresh_movie(id, &token()).await
    };
    match error {
        Some(error) => Err(error),
        None => outcome.ok_or_else(|| Error::message("metadata: no outcome")),
    }
}

// --- a fake provider ------------------------------------------------------

#[derive(Clone, Default)]
pub struct FakeProvider {
    pub name: String,
    pub movies: BTreeMap<String, MovieInfo>,
    pub series: BTreeMap<String, SeriesInfo>,
    pub seasons: BTreeMap<(String, i64), SeasonInfo>,
    pub candidates: Vec<Candidate>,
    pub series_candidates: Vec<Candidate>,
    pub not_configured: bool,
    pub unavailable: bool,
    pub searches: Arc<Mutex<Vec<String>>>,
    pub fetches: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl Provider for FakeProvider {
    fn name(&self) -> &str {
        &self.name
    }

    async fn search_movie(&self, q: &Query) -> Result<Vec<Candidate>> {
        if let Ok(mut searches) = self.searches.lock() {
            searches.push(q.title.clone());
        }
        if self.not_configured {
            return Err(Error::NotConfigured);
        }
        if self.unavailable {
            return Err(Error::Unavailable("boom".into()));
        }
        Ok(self.candidates.clone())
    }

    async fn movie(&self, external_id: &str) -> Result<MovieInfo> {
        if let Ok(mut fetches) = self.fetches.lock() {
            fetches.push(external_id.to_string());
        }
        if self.not_configured {
            return Err(Error::NotConfigured);
        }
        if self.unavailable {
            return Err(Error::Unavailable("boom".into()));
        }
        self.movies
            .get(external_id)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("metadata: not found: {external_id}")))
    }

    fn as_series(&self) -> Option<&dyn SeriesProvider> {
        Some(self)
    }
}

#[async_trait]
impl SeriesProvider for FakeProvider {
    async fn search_series(&self, q: &Query) -> Result<Vec<Candidate>> {
        if let Ok(mut searches) = self.searches.lock() {
            searches.push(q.title.clone());
        }
        if self.not_configured {
            return Err(Error::NotConfigured);
        }
        Ok(self.series_candidates.clone())
    }

    async fn series(&self, external_id: &str) -> Result<SeriesInfo> {
        if let Ok(mut fetches) = self.fetches.lock() {
            fetches.push(external_id.to_string());
        }
        if self.not_configured {
            return Err(Error::NotConfigured);
        }
        self.series
            .get(external_id)
            .cloned()
            .ok_or_else(|| Error::not_found(format!("metadata: not found: {external_id}")))
    }

    async fn season(&self, external_id: &str, season_number: i64) -> Result<SeasonInfo> {
        if self.not_configured {
            return Err(Error::NotConfigured);
        }
        if self.unavailable {
            return Err(Error::Unavailable("boom".into()));
        }
        self.seasons
            .get(&(external_id.to_string(), season_number))
            .cloned()
            .ok_or_else(|| Error::not_found("metadata: not found"))
    }
}

// --- a store with a library, a movie and a file --------------------------

pub struct Fixture {
    pub db: moss_platform::db::dbtest::TestDb,
    pub store: Arc<CatalogStore>,
    pub lib: moss_catalog::Library,
    pub dir: tempfile::TempDir,
}

impl Fixture {
    pub async fn new(kind: &str) -> Fixture {
        let db = moss_platform::db::dbtest::open_test_db().await;
        let store = Arc::new(CatalogStore::new(db.db().clone()));
        let dir = tempfile::tempdir().expect("temp dir");
        let mut lib = moss_catalog::Library {
            name: "Films".to_string(),
            kind: kind.to_string(),
            storage_type: "local".to_string(),
            root_path: dir.path().to_string_lossy().into_owned(),
            auto_metadata: true,
            ..moss_catalog::Library::default()
        };
        store.create_library(&mut lib).await.expect("library");
        Fixture {
            db,
            store,
            lib,
            dir,
        }
    }

    pub async fn movie(&self, title: &str, year: i64) -> moss_catalog::Movie {
        let mut movie = moss_catalog::Movie {
            library_id: self.lib.id.clone(),
            title: title.to_string(),
            sort_title: title.to_lowercase(),
            year,
            ..moss_catalog::Movie::default()
        };
        self.store.create_movie(&mut movie).await.expect("movie");
        movie
    }

    pub fn service(&self, provider: FakeProvider) -> Service {
        Service::new(
            Arc::clone(&self.store) as Arc<dyn Store>,
            vec![Arc::new(provider) as Arc<dyn Provider>],
            service::Config {
                data_dir: self.dir.path().to_string_lossy().into_owned(),
                ..service::Config::default()
            },
        )
        .expect("service")
    }
}

pub fn movie_info(id: &str) -> MovieInfo {
    MovieInfo {
        provider: "fake".into(),
        external_id: id.into(),
        title: "Dune".into(),
        original_title: "Dune".into(),
        original_language: "en".into(),
        year: 2021,
        release_date: "2021-09-15".into(),
        runtime_s: 9_600,
        status: "Released".into(),
        overview: "Paul Atreides travels to the most dangerous planet.".into(),
        tagline: "Beyond fear, destiny awaits.".into(),
        homepage: "https://example.test/dune".into(),
        content_rating: "PG-13".into(),
        ratings: vec![Rating {
            source: "tmdb".into(),
            value: 8.2,
            votes: 1000,
        }],
        genres: vec!["Science Fiction".into()],
        keywords: vec!["desert".into()],
        production_companies: vec!["Legendary".into()],
        production_countries: vec!["United States of America".into()],
        spoken_languages: vec!["English".into()],
        collection_name: "Dune Collection".into(),
        collection: Some(CollectionRef {
            provider: "fake".into(),
            provider_id: "10".into(),
            name: "Dune Collection".into(),
            overview: "The desert planet.".into(),
        }),
        ..MovieInfo::default()
    }
}

pub fn candidate(id: &str, title: &str, year: i64, popularity: f64) -> Candidate {
    Candidate {
        external_id: id.into(),
        title: title.into(),
        year,
        popularity,
        ..Candidate::default()
    }
}

/// A provider that knows Breaking Bad (TMDB 1396) with one season of two
/// episodes.
pub fn breaking_bad_provider() -> FakeProvider {
    let info = SeriesInfo {
        provider: "fake".into(),
        external_id: "1396".into(),
        title: "Breaking Bad".into(),
        year: 2008,
        first_air_date: "2008-01-20".into(),
        seasons: vec![SeasonInfo {
            number: 1,
            title: "Season 1".into(),
            ..SeasonInfo::default()
        }],
        ..SeriesInfo::default()
    };
    let episode = |number: i64, title: &str| EpisodeInfo {
        external_id: number.to_string(),
        season_number: 1,
        number,
        title: title.into(),
        air_date: "2008-01-20".into(),
        ..EpisodeInfo::default()
    };
    let season_info = SeasonInfo {
        provider: "fake".into(),
        series_id: "1396".into(),
        number: 1,
        title: "Season 1".into(),
        episodes: vec![episode(1, "Pilot"), episode(2, "Cat's in the Bag...")],
        ..SeasonInfo::default()
    };
    FakeProvider {
        name: "fake".into(),
        series: BTreeMap::from([("1396".to_string(), info)]),
        seasons: BTreeMap::from([(("1396".to_string(), 1), season_info)]),
        series_candidates: vec![candidate("1396", "Breaking Bad", 2008, 80.0)],
        ..FakeProvider::default()
    }
}

// --- art --------------------------------------------------------------------

/// The fixed clock of the image tests.
pub fn fixed_now() -> Timestamp {
    Timestamp(1_767_323_045_000)
}

/// A TMDB provider that finds "Dune" (id 1) with the media server's poster.
pub fn dune_provider(server: &MediaServer) -> ScriptedProvider {
    let mut provider = ScriptedProvider::new("tmdb");
    provider.search = vec![Candidate {
        external_id: "1".into(),
        title: "Dune".into(),
        year: 2021,
        popularity: 1.0,
        ..Candidate::default()
    }];
    provider.infos.insert(
        "1".to_string(),
        MovieInfo {
            external_id: "1".into(),
            title: "Dune".into(),
            year: 2021,
            posters: vec![ImageRef {
                url: format!("{}/poster", server.url),
                ..ImageRef::default()
            }],
            ..MovieInfo::default()
        },
    );
    provider
}

/// Refreshes the film `id` and asserts that it succeeded.
pub async fn refresh_ok(service: &Service, id: &str) {
    let (_, error) = service.refresh_movie(id, &token()).await;
    assert!(error.is_none(), "refresh {id}: {error:?}");
}

/// The number of image rows of `owner_kind` in the catalog of `env`.
pub async fn image_rows(env: &moss_catalog::testing::Env, owner_kind: &str) -> i64 {
    moss_catalog::testing::count(
        &env.db,
        "SELECT COUNT(*) AS n FROM images WHERE owner_kind = ?",
        &[owner_kind.into()],
    )
    .await
}

/// A TMDB provider whose "Dune" (id 1) has a poster, backdrop and logo on
/// the media server.
pub fn dune_art_provider(server: &MediaServer) -> ScriptedProvider {
    let mut provider = dune_provider(server);
    let info = provider.infos.get_mut("1").expect("dune");
    let image = |path: &str| {
        vec![ImageRef {
            url: format!("{}/{path}", server.url),
            ..ImageRef::default()
        }]
    };
    info.backdrops = image("backdrop");
    info.logos = image("png");
    provider
}
