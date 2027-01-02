//! Matching movies to provider results and applying them to the catalog. Port
//! of `internal/catalog/metadata/service.go`.

use std::sync::Arc;

use super::matcher::choose_candidate;
use super::merge::build_update;
use super::merge::merge_infos;
use super::store::Store;
use super::{Error, LibraryRefreshResult, MovieInfo, Outcome, Progress, Provider, Query, Result};
use moss_platform::timestamp::{Duration, Timestamp};

/// Configures a [`Service`].
#[derive(Clone, Default)]
pub struct Config {
    /// Images go under `<data_dir>/images/<movie_id>/`.
    pub data_dir: String,
    /// Image download timeout; default 30 s.
    pub http_timeout: Option<Duration>,
    /// The time source.
    pub now: Option<Arc<dyn Fn() -> Timestamp + Send + Sync>>,
}

/// What the second part of a movie's refresh stores.
pub(super) struct MovieDetails {
    /// The library row, after a merge.
    pub id: String,
    infos: Vec<MovieInfo>,
}

/// Matches movies and series to provider results and applies them. A clone shares
/// the store, the providers and the settings.
#[derive(Clone)]
pub struct Service {
    pub(super) still_policy: Arc<moss_platform::live::Live<super::StillPolicy>>,
    /// Whether a series keeps rows for episodes without a file.
    pub(super) keep_missing: Arc<moss_platform::live::Live<bool>>,
    pub(super) store: Arc<dyn Store>,
    pub(super) providers: Arc<Vec<Arc<dyn Provider>>>,
    /// Where the episode guide comes from when it knows the series; TMDB's
    /// own season list is the fallback.
    pub(super) guide: Option<Arc<dyn super::GuideProvider>>,
    /// Told when a refresh moves episode rows.
    pub(super) regroup_hook: Option<Arc<dyn moss_catalog::RegroupHook>>,
    /// Which providers answer for a movie and for a series; every provider
    /// until a choice is set.
    pub(super) routing: Arc<super::Routing>,
    pub(super) data_dir: String,
    pub(super) client: reqwest::Client,
    pub(super) now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl std::fmt::Debug for Service {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("metadata::Service").finish_non_exhaustive()
    }
}

impl Service {
    /// A service over `store` with `providers` in priority order: earlier ones
    /// win field conflicts.
    pub fn new(
        store: Arc<dyn Store>,
        providers: Vec<Arc<dyn Provider>>,
        cfg: Config,
    ) -> Result<Service> {
        let timeout = cfg
            .http_timeout
            .unwrap_or(Duration(30 * moss_platform::timestamp::SECOND.0))
            .std();
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| Error::Message(format!("metadata: http client: {e}")))?;
        Ok(Service {
            still_policy: Arc::new(moss_platform::live::Live::new(super::StillPolicy::default())),
            keep_missing: Arc::new(moss_platform::live::Live::new(true)),
            store,
            providers: Arc::new(providers),
            guide: None,
            regroup_hook: None,
            routing: super::Routing::all(),
            data_dir: cfg.data_dir,
            client,
            now: cfg.now.unwrap_or_else(|| Arc::new(Timestamp::now)),
        })
    }

    /// Shares the live full-size still policy.
    pub fn with_still_policy(
        mut self,
        policy: Arc<moss_platform::live::Live<super::StillPolicy>>,
    ) -> Service {
        self.still_policy = policy;
        self
    }

    /// Shares the live switch for rows of episodes without a file.
    pub fn with_keep_missing(mut self, keep: Arc<moss_platform::live::Live<bool>>) -> Service {
        self.keep_missing = keep;
        self
    }

    /// Uses `guide` for a series' seasons and episodes when it has the series.
    pub fn with_guide_provider(mut self, guide: Arc<dyn super::GuideProvider>) -> Service {
        self.guide = Some(guide);
        self
    }

    /// Tells `hook` when a refresh moves a series' episode rows.
    pub fn with_regroup_hook(mut self, hook: Arc<dyn moss_catalog::RegroupHook>) -> Service {
        self.regroup_hook = Some(hook);
        self
    }

    /// Follows `routing` to pick the provider that answers for movies and for
    /// series.
    pub fn with_routing(mut self, routing: Arc<super::Routing>) -> Service {
        self.routing = routing;
        self
    }

    /// The store underneath.
    pub fn store(&self) -> &Arc<dyn Store> {
        &self.store
    }

    /// Looks the movie up at every configured provider and, if any match,
    /// applies the merged metadata, then downloads its artwork and stores its
    /// credits.
    ///
    /// Returns Go's `(Outcome, error)` pair: a refresh that has already applied
    /// the metadata reports `Matched` together with the error that stopped it
    /// (handoff O15), and a cancelled refresh reports `Canceled`.
    pub async fn refresh_movie(
        &self,
        movie_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> super::RefreshOutcome {
        let (outcome, details) = self.identify_movie(movie_id, cancel).await;
        let Some(details) = details else {
            return outcome;
        };
        let stored = self.store_movie_details(&details, cancel).await;
        (Some(Outcome::Matched), stored.err())
    }

    /// The first part of [`Service::refresh_movie`], which shows the film: its
    /// metadata, its link and its artwork. The details are what the second
    /// part needs; `None` when there is nothing more to do.
    pub(super) async fn identify_movie(
        &self,
        movie_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> (super::RefreshOutcome, Option<MovieDetails>) {
        let (outcome, infos) = match self.find_movie(movie_id).await {
            Ok(found) => found,
            Err(e) => {
                self.lookup_ended(moss_catalog::OWNER_MOVIE, movie_id, Some(&e), cancel)
                    .await;
                return ((None, Some(e)), None);
            }
        };
        if infos.is_empty() {
            self.lookup_ended(moss_catalog::OWNER_MOVIE, movie_id, None, cancel)
                .await;
            return ((Some(outcome), None), None);
        }
        // From here the movie is matched: Go reports that outcome together
        // with any later failure.
        match self.link_movie(movie_id, infos, cancel).await {
            Ok(details) => ((Some(outcome), None), Some(details)),
            Err(e) => ((Some(outcome), Some(e)), None),
        }
    }

    /// Records a lookup of a title that ended without a match (none found,
    /// none to ask, or `error`), so Home lists it. A cancelled lookup, a
    /// provider outage (the lane waits and tries again) and a title that is
    /// gone do not count. A failure to record is only logged: the next lookup
    /// records it again.
    pub(super) async fn lookup_ended(
        &self,
        owner_kind: &str,
        id: &str,
        error: Option<&Error>,
        cancel: &tokio_util::sync::CancellationToken,
    ) {
        if cancel.is_cancelled() {
            return;
        }
        if let Some(e) = error {
            if e.is_canceled() || e.is_unavailable() || e.is_not_found() {
                return;
            }
        }
        if let Err(e) = self.store.mark_match_tried(owner_kind, id).await {
            tracing::warn!(kind = owner_kind, id, error = %e,
                "metadata: cannot record the lookup");
        }
    }

    /// The second part of [`Service::refresh_movie`] on its own: asks the
    /// providers again, by the ids the first part stored. A movie that is no
    /// longer matched is done.
    pub(super) async fn refresh_movie_details(
        &self,
        movie_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let movie = self
            .store
            .get_movie(movie_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get movie"))?;
        if movie.match_status != moss_catalog::MATCH_MATCHED {
            return Ok(());
        }
        let stored = self
            .store
            .external_ids(moss_catalog::OWNER_MOVIE, movie_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: external ids"))?;
        let mut infos = Vec::new();
        for provider in self.providers.iter() {
            if !self.routing.serves(provider.name(), super::Kind::Movie) {
                continue;
            }
            let Some(id) = stored.get(provider.name()) else {
                continue;
            };
            match provider.movie(id).await {
                Ok(info) => infos.push(complete(info, provider.as_ref(), id)),
                Err(e) if e.is_not_configured() || e.is_not_found() => {}
                Err(e) => return Err(e.context(&format!("metadata: {}", provider.name()))),
            }
        }
        let details = MovieDetails {
            id: movie.id,
            infos,
        };
        self.store_movie_details(&details, cancel).await
    }

    /// Looks the movie up and applies the merged metadata. The infos are empty
    /// unless it matched.
    async fn find_movie(&self, movie_id: &str) -> Result<(Outcome, Vec<MovieInfo>)> {
        // Rejected up front: the id becomes a directory name under data_dir.
        if !safe_id(movie_id) {
            return Err(Error::message(format!(
                "metadata: invalid movie id {movie_id:?}"
            )));
        }
        let movie = self
            .store
            .get_movie(movie_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get movie"))?;
        if movie.match_status == moss_catalog::MATCH_MANUAL {
            return Ok((Outcome::Skipped, Vec::new()));
        }
        let stored = self
            .store
            .external_ids(moss_catalog::OWNER_MOVIE, movie_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: external ids"))?;

        let mut infos: Vec<MovieInfo> = Vec::new();
        let mut used = 0;
        for provider in self.providers.iter() {
            if !self.routing.serves(provider.name(), super::Kind::Movie) {
                continue;
            }
            let (info, configured) = self
                .lookup(
                    provider.as_ref(),
                    &movie,
                    stored.get(provider.name()).cloned(),
                )
                .await
                .map_err(|e| e.context(&format!("metadata: {}", provider.name())))?;
            if !configured {
                continue;
            }
            used += 1;
            infos.extend(info);
        }
        if used == 0 {
            return Ok((Outcome::Skipped, infos));
        }
        if infos.is_empty() {
            return Ok((Outcome::Unmatched, infos));
        }

        let update = build_update(&movie, &merge_infos(&infos))
            .map_err(|e| Error::Catalog(e).context("metadata: build update"))?;
        self.store
            .apply_movie_metadata(movie_id, &update)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: apply"))?;
        Ok((Outcome::Matched, infos))
    }

    /// Stores the matched movie's ids, links it to its title and downloads
    /// the artwork.
    async fn link_movie(
        &self,
        movie_id: &str,
        infos: Vec<MovieInfo>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<MovieDetails> {
        let merged = merge_infos(&infos);
        for (name, value) in &merged.other_ids {
            self.store
                .set_external_id(moss_catalog::OWNER_MOVIE, movie_id, name, value)
                .await
                .map_err(|e| {
                    Error::Catalog(e).context(&format!("metadata: set external id {name}"))
                })?;
        }
        // Provider ids last so they win over an other_ids entry of the same
        // name. The linked title's own id is stored with the link.
        let title = super::titles::movie_title(&infos[0]);
        let with_link = |info: &MovieInfo| {
            self.store.titles().is_some()
                && info.provider == title.provider
                && info.external_id == title.provider_id
        };
        for info in &infos {
            if !with_link(info) {
                self.store
                    .set_external_id(
                        moss_catalog::OWNER_MOVIE,
                        movie_id,
                        &info.provider,
                        &info.external_id,
                    )
                    .await
                    .map_err(|e| {
                        Error::Catalog(e)
                            .context(&format!("metadata: set external id {}", info.provider))
                    })?;
            }
        }

        // The film may have merged into an older row of its library.
        let (meta, movie_id) = super::titles::link_title(
            self,
            moss_catalog::OWNER_MOVIE,
            movie_id,
            title,
            &merged.other_ids,
        )
        .await?;
        // The art goes on the title's metadata row, shared by every library
        // that holds the film.
        let (owner_kind, owner_id) =
            moss_catalog::image_owner::art_owner(moss_catalog::OWNER_MOVIE, &movie_id, Some(&meta));
        self.refresh_images(owner_kind, &owner_id, &merged, cancel)
            .await?;
        // Downloads fail quietly on cancel; surface it so callers stop.
        if cancel.is_cancelled() {
            return Err(Error::Canceled);
        }
        Ok(MovieDetails {
            id: movie_id,
            infos,
        })
    }

    /// Stores the movie's credits, with every person's photo.
    async fn store_movie_details(
        &self,
        details: &MovieDetails,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        for info in &details.infos {
            if let Some(credits) = &info.credits {
                self.store_credits(
                    moss_catalog::OWNER_MOVIE,
                    &details.id,
                    &info.provider,
                    credits,
                    cancel,
                )
                .await?;
            }
        }
        // Downloads fail quietly on cancel; surface it so callers stop.
        if cancel.is_cancelled() {
            return Err(Error::Canceled);
        }
        Ok(())
    }

    /// Finds the movie at one provider. `configured` is false when the provider
    /// answered [`Error::NotConfigured`]; `info` is `None` when nothing
    /// matched.
    async fn lookup(
        &self,
        provider: &dyn Provider,
        movie: &moss_catalog::Movie,
        stored_id: Option<String>,
    ) -> Result<(Option<MovieInfo>, bool)> {
        if let Some(stored_id) = stored_id.filter(|id| !id.is_empty()) {
            match provider.movie(&stored_id).await {
                Ok(info) => return Ok((Some(complete(info, provider, &stored_id)), true)),
                Err(e) if e.is_not_configured() => return Ok((None, false)),
                Err(e) if e.is_not_found() => {
                    tracing::info!(
                        provider = provider.name(),
                        movie = %movie.id,
                        "stored external id not found, searching"
                    );
                }
                Err(e) => return Err(e),
            }
        }
        let query = Query {
            title: movie.title.clone(),
            year: movie.year,
        };
        let candidates = match provider.search_movie(&query).await {
            Ok(candidates) => candidates,
            Err(e) if e.is_not_configured() => return Ok((None, false)),
            Err(e) => return Err(e),
        };
        let Some(candidate) = choose_candidate(&query, &candidates) else {
            return Ok((None, true));
        };
        match provider.movie(&candidate.external_id).await {
            Ok(info) => Ok((Some(complete(info, provider, &candidate.external_id)), true)),
            Err(e) if e.is_not_configured() => Ok((None, false)),
            Err(e) if e.is_not_found() => Ok((None, true)),
            Err(e) => Err(e),
        }
    }

    /// Refreshes every movie of a library one after another.
    ///
    /// Go's `(Result, error)`: it reports `{0, total}` first and then one
    /// update per movie, keeps going after a per-movie failure, and returns the
    /// result plus `Canceled` when the refresh was cancelled.
    pub async fn refresh_library(
        &self,
        library_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
        report: &(dyn Fn(Progress) + Send + Sync),
    ) -> (LibraryRefreshResult, Option<Error>) {
        let mut result = LibraryRefreshResult::default();
        let movies = match self.store.list_movies(library_id).await {
            Ok(movies) => movies,
            Err(e) => {
                return (
                    result,
                    Some(Error::Catalog(e).context("metadata: list movies")),
                )
            }
        };
        let total = movies.len() as i64;
        report(Progress { done: 0, total });
        for (i, movie) in movies.iter().enumerate() {
            if cancel.is_cancelled() {
                return (result, Some(Error::Canceled));
            }
            let (outcome, error) = self.refresh_movie(&movie.id, cancel).await;
            match error {
                Some(_) if cancel.is_cancelled() => {
                    if outcome == Some(Outcome::Matched) {
                        result.matched += 1;
                    }
                    return (result, Some(Error::Canceled));
                }
                Some(e) => {
                    result.failed += 1;
                    result.add_error(format!("{} ({}): {e}", movie.title, movie.id));
                }
                None => match outcome {
                    Some(Outcome::Matched) => result.matched += 1,
                    Some(Outcome::Unmatched) => result.unmatched += 1,
                    _ => result.skipped += 1,
                },
            }
            report(Progress {
                done: i as i64 + 1,
                total,
            });
        }
        tracing::info!(
            matched = result.matched,
            unmatched = result.unmatched,
            skipped = result.skipped,
            failed = result.failed,
            "metadata: finished"
        );
        (result, None)
    }
}

/// Makes sure the info names its provider and id, as they are stored.
pub(super) fn complete(info: MovieInfo, provider: &dyn Provider, id: &str) -> MovieInfo {
    let mut info = info;
    info.provider = provider.name().to_string();
    if info.external_id.is_empty() {
        info.external_id = id.to_string();
    }
    info
}

/// Makes sure the series info names its provider and id.
pub(super) fn complete_series(
    info: super::SeriesInfo,
    provider: &dyn Provider,
    id: &str,
) -> super::SeriesInfo {
    let mut info = info;
    info.provider = provider.name().to_string();
    if info.external_id.is_empty() {
        info.external_id = id.to_string();
    }
    info
}

/// Whether `id` can be a single directory name. Ids with separators,
/// dots-only names or NULs are rejected rather than sanitised.
pub(super) fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id != "."
        && id != ".."
        && !id.contains(['/', '\\', '\0'])
        && std::path::Path::new(id)
            .file_name()
            .map(|name| name.to_string_lossy() == id)
            .unwrap_or(false)
}
