//! Refreshing a series with its seasons and episodes. Port of
//! `internal/catalog/metadata/series.go`.

use super::episode_order::GuidePlan;
use super::merge::{build_episode_update, build_series_update, merge_series_infos};
use super::service::complete_series;
use super::titles::{first_url, link_title, season_provider_id, series_title, year_of_date};
use super::Service;
use super::{
    EpisodeInfo, Error, LibraryRefreshResult, Outcome, Progress, Provider, Query, Result,
    SeasonInfo, SeriesInfo, SeriesProvider,
};
use moss_catalog::TitleMetadata;
use moss_catalog::{Episode, Season};

/// What the second part of a series' refresh stores.
pub(super) struct SeriesDetails {
    /// The library row, after a merge.
    pub id: String,
    /// The linked title's row; empty when the store keeps no title metadata.
    metadata_id: String,
    /// The highest-priority provider's first.
    infos: Vec<SeriesInfo>,
}

/// Names the series' titles_metadata row, under which season and episode rows
/// are stored.
pub(super) struct TitleParent {
    /// Empty when the store keeps no title metadata.
    pub id: String,
    pub provider: String,
    pub external_id: String,
}

/// What a guide is saved under.
#[derive(Clone, Copy)]
enum GuideTarget<'a> {
    /// A library series, through its linked metadata row.
    Series(&'a str),
    /// A `titles_metadata` series row, with or without a library.
    Title(&'a str),
}

/// The provider and series id a guide is stored under.
#[derive(Clone, Copy)]
struct GuideIds<'a> {
    provider: &'a str,
    external_id: &'a str,
}

/// A provider season as a guide season.
fn guide_season(info: &SeriesInfo, number: i64, season: &SeasonInfo) -> moss_catalog::GuideSeason {
    let title = if season.title.is_empty() {
        info.seasons
            .iter()
            .find(|s| s.number == number)
            .map(|s| s.title.clone())
            .unwrap_or_default()
    } else {
        season.title.clone()
    };
    moss_catalog::GuideSeason {
        number,
        title,
        overview: season.overview.clone(),
        air_date: season.air_date.clone(),
        episode_count: season.episodes.len() as i64,
        episodes: season
            .episodes
            .iter()
            .map(|e| moss_catalog::GuideEpisode {
                number: e.number,
                absolute_number: e.absolute_number,
                title: e.title.clone(),
                overview: e.overview.clone(),
                air_date: e.air_date.clone(),
                runtime_s: e.runtime_s,
                still_url: e.stills.first().map(|s| s.url.clone()).unwrap_or_default(),
                large_still_url: e
                    .large_stills
                    .first()
                    .map(|s| s.url.clone())
                    .unwrap_or_default(),
                ..moss_catalog::GuideEpisode::default()
            })
            .collect(),
    }
}

/// The thumb and still image kinds for two optional URLs.
fn still_kinds(thumb_url: String, large_url: String) -> Vec<super::images::ImageKinds> {
    let url_ref = |url: String| {
        if url.is_empty() {
            Vec::new()
        } else {
            vec![super::ImageRef {
                url,
                ..super::ImageRef::default()
            }]
        }
    };
    vec![
        super::images::ImageKinds {
            kind: moss_catalog::IMAGE_THUMB.to_string(),
            refs: url_ref(thumb_url),
        },
        super::images::ImageKinds {
            kind: moss_catalog::IMAGE_STILL.to_string(),
            refs: url_ref(large_url),
        },
    ]
}

impl GuideTarget<'_> {
    fn id(&self) -> &str {
        match self {
            GuideTarget::Series(id) | GuideTarget::Title(id) => id,
        }
    }
}

impl Service {
    /// Looks the series up at every configured series provider and, if any
    /// match, applies the merged metadata, downloads its artwork, and then
    /// stores its credits and the episodes of each stored season. Go's
    /// `(Outcome, error)` pair: `Matched` with the error that stopped it once
    /// the metadata is applied (handoff O15).
    pub async fn refresh_series(
        &self,
        series_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> super::RefreshOutcome {
        let (outcome, details) = self.identify_series(series_id, cancel).await;
        let Some(details) = details else {
            return outcome;
        };
        let stored = self.store_series_details(&details, cancel).await;
        (Some(Outcome::Matched), stored.err())
    }

    /// The first part of [`Service::refresh_series`], which shows the series:
    /// its metadata, its link and its artwork. The details are what the second
    /// part needs; `None` when there is nothing more to do.
    pub(super) async fn identify_series(
        &self,
        series_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> (super::RefreshOutcome, Option<SeriesDetails>) {
        let (outcome, infos) = match self.find_series(series_id).await {
            Ok(found) => found,
            Err(e) => {
                self.lookup_ended(moss_catalog::OWNER_SERIES, series_id, Some(&e), cancel)
                    .await;
                return ((None, Some(e)), None);
            }
        };
        if infos.is_empty() {
            self.lookup_ended(moss_catalog::OWNER_SERIES, series_id, None, cancel)
                .await;
            return ((Some(outcome), None), None);
        }
        // From here the series is matched: Go reports that outcome together
        // with any later failure.
        match self.link_series(series_id, infos, cancel).await {
            Ok(details) => ((Some(outcome), None), Some(details)),
            Err(e) => ((Some(outcome), Some(e)), None),
        }
    }

    /// The second part of [`Service::refresh_series`] on its own: asks the
    /// providers again, by the ids the first part stored. A series that is no
    /// longer matched is done.
    pub(super) async fn refresh_series_details(
        &self,
        series_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let series = self
            .store
            .get_series(series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get series"))?;
        if series.match_status != moss_catalog::MATCH_MATCHED {
            return Ok(());
        }
        let stored = self
            .store
            .external_ids(moss_catalog::OWNER_SERIES, series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: external ids"))?;
        let mut infos = Vec::new();
        for provider in self.providers.iter() {
            if !self.routing.serves(provider.name(), super::Kind::Series) {
                continue;
            }
            let (Some(sp), Some(id)) = (provider.as_series(), stored.get(provider.name())) else {
                continue;
            };
            match sp.series(id).await {
                Ok(info) => infos.push(complete_series(info, provider.as_ref(), id)),
                Err(e) if e.is_not_configured() || e.is_not_found() => {}
                Err(e) => return Err(e.context(&format!("metadata: {}", provider.name()))),
            }
        }
        let details = SeriesDetails {
            id: series.id,
            metadata_id: series.metadata_id,
            infos,
        };
        self.store_series_details(&details, cancel).await
    }

    /// Looks the series up and applies the merged metadata. The infos are
    /// empty unless it matched.
    async fn find_series(&self, series_id: &str) -> Result<(Outcome, Vec<SeriesInfo>)> {
        // Rejected up front: the id becomes a directory name under data_dir.
        if !super::service::safe_id(series_id) {
            return Err(Error::message(format!(
                "metadata: invalid series id {series_id:?}"
            )));
        }
        let series = self
            .store
            .get_series(series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get series"))?;
        if series.match_status == moss_catalog::MATCH_MANUAL {
            return Ok((Outcome::Skipped, Vec::new()));
        }
        let stored = self
            .store
            .external_ids(moss_catalog::OWNER_SERIES, series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: external ids"))?;

        let mut infos: Vec<SeriesInfo> = Vec::new();
        let mut used = 0;
        for provider in self.providers.iter() {
            if !self.routing.serves(provider.name(), super::Kind::Series) {
                continue;
            }
            let Some(sp) = provider.as_series() else {
                continue;
            };
            let (info, configured) = self
                .lookup_series(
                    provider.as_ref(),
                    sp,
                    &series,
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

        let update = build_series_update(&series, &merge_series_infos(&infos))
            .map_err(|e| Error::Catalog(e).context("metadata: build update"))?;
        self.store
            .apply_series_metadata(series_id, &update)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: apply"))?;
        Ok((Outcome::Matched, infos))
    }

    /// Stores the matched series' ids, links it to its title and downloads
    /// the artwork.
    async fn link_series(
        &self,
        series_id: &str,
        infos: Vec<SeriesInfo>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<SeriesDetails> {
        let merged = merge_series_infos(&infos);
        for (name, value) in &merged.other_ids {
            self.store
                .set_external_id(moss_catalog::OWNER_SERIES, series_id, name, value)
                .await
                .map_err(|e| {
                    Error::Catalog(e).context(&format!("metadata: set external id {name}"))
                })?;
        }
        // The linked title's own id is stored with the link.
        let title = series_title(&infos[0]);
        let with_link = |info: &SeriesInfo| {
            self.store.titles().is_some()
                && info.provider == title.provider
                && info.external_id == title.provider_id
        };
        for info in &infos {
            if !with_link(info) {
                self.store
                    .set_external_id(
                        moss_catalog::OWNER_SERIES,
                        series_id,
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

        // The series may have merged into an older row of its library: the
        // art, the credits and the guide go on that one.
        let (series_meta, series_id) = link_title(
            self,
            moss_catalog::OWNER_SERIES,
            series_id,
            title,
            &merged.other_ids,
        )
        .await?;
        // The art goes on the title's metadata row, shared by every library
        // that holds the show.
        let (art_kind, art_id) = moss_catalog::image_owner::art_owner(
            moss_catalog::OWNER_SERIES,
            &series_id,
            Some(&series_meta),
        );
        self.refresh_images_for(
            art_kind,
            &art_id,
            vec![
                super::images::ImageKinds {
                    kind: moss_catalog::IMAGE_POSTER.to_string(),
                    refs: merged.posters,
                },
                super::images::ImageKinds {
                    kind: moss_catalog::IMAGE_BACKDROP.to_string(),
                    refs: merged.backdrops,
                },
                super::images::ImageKinds {
                    kind: moss_catalog::IMAGE_LOGO.to_string(),
                    refs: merged.logos,
                },
            ],
            cancel,
        )
        .await?;
        // Downloads fail quietly on cancel; surface it so callers stop.
        if cancel.is_cancelled() {
            return Err(Error::Canceled);
        }
        Ok(SeriesDetails {
            id: series_id,
            metadata_id: series_meta,
            infos,
        })
    }

    /// Stores the series' credits, seasons and episodes.
    async fn store_series_details(
        &self,
        details: &SeriesDetails,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        for info in &details.infos {
            if let Some(credits) = &info.credits {
                self.store_credits(
                    moss_catalog::OWNER_SERIES,
                    &details.id,
                    &info.provider,
                    credits,
                    cancel,
                )
                .await?;
            }
        }
        // Seasons and episodes come from the highest-priority provider that
        // matched, because a season's episodes belong to one numbering.
        let Some(first) = details.infos.first() else {
            return Ok(());
        };
        let provider = self.providers.iter().find(|p| p.name() == first.provider);
        let Some(sp) = provider.and_then(|p| p.as_series()) else {
            return Ok(());
        };
        self.refresh_seasons(&details.id, &details.metadata_id, sp, first, cancel)
            .await?;
        // Downloads fail quietly on cancel; surface it so callers stop.
        if cancel.is_cancelled() {
            return Err(Error::Canceled);
        }
        if let Err(error) = self.clean_stills().await {
            tracing::warn!(%error, "metadata: still cleanup failed");
        }
        Ok(())
    }

    /// Finds the series at one provider.
    async fn lookup_series(
        &self,
        provider: &dyn Provider,
        sp: &dyn SeriesProvider,
        series: &moss_catalog::Series,
        stored_id: Option<String>,
    ) -> Result<(Option<SeriesInfo>, bool)> {
        let query = Query {
            title: series.title.clone(),
            year: series.year,
        };
        if let Some(stored_id) = stored_id.filter(|id| !id.is_empty()) {
            match sp.series(&stored_id).await {
                Ok(info) => return Ok((Some(complete_series(info, provider, &stored_id)), true)),
                Err(e) if e.is_not_configured() => return Ok((None, false)),
                Err(e) if e.is_not_found() => {
                    tracing::info!(
                        provider = provider.name(),
                        series = %series.id,
                        "stored external id not found, searching"
                    );
                }
                Err(e) => return Err(e),
            }
        }
        let candidates = match sp.search_series(&query).await {
            Ok(candidates) => candidates,
            Err(e) if e.is_not_configured() => return Ok((None, false)),
            Err(e) => return Err(e),
        };
        let Some(candidate) = super::matcher::choose_candidate(&query, &candidates) else {
            return Ok((None, true));
        };
        match sp.series(&candidate.external_id).await {
            Ok(info) => Ok((
                Some(complete_series(info, provider, &candidate.external_id)),
                true,
            )),
            Err(e) if e.is_not_configured() => Ok((None, false)),
            Err(e) if e.is_not_found() => Ok((None, true)),
            Err(e) => Err(e),
        }
    }

    /// Stores the series' guide in its episode order. It fetches the
    /// provider's listed seasons, plans where each episode goes (see
    /// [`super::episode_order`]), moves the stored rows there (keeping their
    /// ids, files and watch state), applies the listed seasons' details when
    /// the guide is the provider's own list, then stores the guide and the
    /// episode credits.
    async fn refresh_seasons(
        &self,
        series_id: &str,
        series_meta: &str,
        sp: &dyn SeriesProvider,
        info: &SeriesInfo,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let stored = self
            .store
            .list_seasons(series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: list seasons"))?;
        let owned: Vec<i64> = stored.iter().map(|s| s.number).collect();
        let order = self
            .store
            .episode_order(series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: episode order"))?;
        let target = GuideTarget::Series(series_id);
        let (listed, complete) = self.fetch_listing(target, sp, info, &owned, cancel).await?;
        let plan = self.plan_guide(target, sp, info, &listed, &order).await?;
        if !complete && !plan.as_listed {
            // A season the provider failed on shifts every running number
            // after it, so no row may move on this listing.
            tracing::warn!(
                series = series_id,
                "guide incomplete, episode rows not regrouped"
            );
            return Ok(());
        }
        if complete {
            let regrouped = self
                .store
                .regroup_episodes(series_id, &plan.regroup(), self.regroup_hook.as_deref())
                .await
                .map_err(|e| Error::Catalog(e).context("metadata: regroup episodes"))?;
            self.remove_image_files(&regrouped.removed_paths);
        }
        let mut handled = Vec::new();
        if plan.as_listed {
            let seasons = self
                .store
                .list_seasons(series_id)
                .await
                .map_err(|e| Error::Catalog(e).context("metadata: list seasons"))?;
            let parent = TitleParent {
                id: series_meta.to_string(),
                provider: info.provider.clone(),
                external_id: info.external_id.clone(),
            };
            for season in seasons {
                let Some(season_info) = listed.get(&season.number) else {
                    continue;
                };
                if cancel.is_cancelled() {
                    return Err(Error::Canceled);
                }
                if let Some(credits) = &season_info.credits {
                    self.store_credits(
                        moss_catalog::OWNER_SEASON,
                        &season.id,
                        &info.provider,
                        credits,
                        cancel,
                    )
                    .await?;
                }
                let episodes = self
                    .store
                    .list_episodes(&season.id)
                    .await
                    .map_err(|e| Error::Catalog(e).context("metadata: list episodes"))?;
                self.apply_season(&season, season_info, &episodes, &parent, cancel)
                    .await?;
                handled.push(season.number);
            }
        }
        let ids = self.guide_ids(info, &plan);
        self.store_guide(target, ids, &plan.seasons, &handled, complete, cancel)
            .await?;
        self.refresh_episode_credits(series_id, sp, info, &plan, cancel)
            .await
    }

    /// Stores the credits of every matched episode row, file or not: the
    /// guide rows `store_guide` creates have none until now. Unmatched rows
    /// are skipped, as the provider does not list their numbers. A row is
    /// asked for by its place in the provider's own list.
    async fn refresh_episode_credits(
        &self,
        series_id: &str,
        sp: &dyn SeriesProvider,
        info: &SeriesInfo,
        plan: &GuidePlan,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let Some(credits_provider) = sp.as_episode_credits() else {
            return Ok(());
        };
        let seasons = self
            .store
            .list_seasons(series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: list seasons"))?;
        for season in seasons {
            let episodes = self
                .store
                .list_episodes(&season.id)
                .await
                .map_err(|e| Error::Catalog(e).context("metadata: list episodes"))?;
            for episode in episodes {
                if cancel.is_cancelled() {
                    return Err(Error::Canceled);
                }
                if episode.match_status == moss_catalog::MATCH_UNMATCHED {
                    continue;
                }
                let at = if plan.as_listed {
                    Some((season.number, episode.number))
                } else {
                    plan.listing_place((season.number, episode.number))
                };
                let Some((listed_season, listed_number)) = at else {
                    continue;
                };
                let credits = match credits_provider
                    .episode_credits(&info.external_id, listed_season, listed_number)
                    .await
                {
                    Ok(credits) => credits,
                    Err(e) if e.is_not_found() => {
                        tracing::warn!(
                            series = series_id,
                            season = listed_season,
                            episode = listed_number,
                            "episode credits not found at provider"
                        );
                        continue;
                    }
                    Err(e) => {
                        return Err(Error::Message(format!(
                            "metadata: episode {} credits: {e}",
                            episode.number
                        )))
                    }
                };
                self.store_credits(
                    moss_catalog::OWNER_EPISODE,
                    &episode.id,
                    &info.provider,
                    &credits,
                    cancel,
                )
                .await?;
            }
        }
        Ok(())
    }

    fn guide_name(&self) -> &str {
        self.guide.as_ref().map_or("", |g| g.name())
    }

    /// The provider and series id the guide is stored under: the guide
    /// provider's when its seasons give the guide, else the metadata
    /// provider's.
    fn guide_ids<'a>(&'a self, info: &'a SeriesInfo, plan: &GuidePlan) -> GuideIds<'a> {
        if plan.from_layout && plan.layout_from_guide {
            if let Some(id) = info.other_ids.get(self.guide_name()) {
                return GuideIds {
                    provider: self.guide_name(),
                    external_id: id,
                };
            }
        }
        GuideIds {
            provider: &info.provider,
            external_id: &info.external_id,
        }
    }

    /// Fetches every season the metadata provider lists or the library holds
    /// (`owned`). A season the library holds that fails, fails the refresh; another one is skipped
    /// and makes the listing incomplete (the second value is false).
    async fn fetch_listing(
        &self,
        target: GuideTarget<'_>,
        sp: &dyn SeriesProvider,
        info: &SeriesInfo,
        owned: &[i64],
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<(std::collections::BTreeMap<i64, SeasonInfo>, bool)> {
        let mut listed = std::collections::BTreeMap::new();
        let mut complete = true;
        // The seasons the library holds are asked for too: a provider's
        // season list can miss one it still serves.
        let mut numbers: Vec<i64> = info.seasons.iter().map(|s| s.number).collect();
        numbers.extend(owned.iter().copied().filter(|n| *n >= 0));
        numbers.sort_unstable();
        numbers.dedup();
        for number in numbers {
            if cancel.is_cancelled() {
                return Err(Error::Canceled);
            }
            match sp.season(&info.external_id, number).await {
                Ok(season_info) => {
                    listed.insert(number, season_info);
                }
                Err(e) if e.is_not_found() => {
                    tracing::info!(
                        series = target.id(),
                        season = number,
                        "season not found at provider"
                    );
                }
                // A season only the guide lists must not fail the refresh of
                // the titles the library holds.
                Err(e)
                    if !owned.contains(&number)
                        && !e.is_not_configured()
                        && !matches!(e, Error::Canceled) =>
                {
                    complete = false;
                    tracing::warn!(
                        series = target.id(),
                        season = number,
                        error = %e,
                        "guide season skipped"
                    );
                }
                Err(e) => {
                    return Err(e.context(&format!("metadata: {}: season {number}", info.provider)))
                }
            }
        }
        Ok((listed, complete))
    }

    /// Plans the guide in `order`. The seasons layout comes from the guide
    /// provider when its numbered seasons differ from the listing's, else
    /// from a provider grouping that splits the listing's seasons, else it
    /// is the listing.
    async fn plan_guide(
        &self,
        target: GuideTarget<'_>,
        sp: &dyn SeriesProvider,
        info: &SeriesInfo,
        listed: &std::collections::BTreeMap<i64, SeasonInfo>,
        order: &str,
    ) -> Result<GuidePlan> {
        let listing: Vec<moss_catalog::GuideSeason> = listed
            .iter()
            .map(|(number, season)| guide_season(info, *number, season))
            .collect();
        let numbered = listing
            .iter()
            .filter(|s| s.number > 0 && !s.episodes.is_empty())
            .count() as i64;
        let mut layout: Option<Vec<moss_catalog::GuideSeason>> = None;
        let mut from_guide = false;
        if let (Some(guide), Some(id)) = (&self.guide, info.other_ids.get(self.guide_name())) {
            match guide.guide(id).await {
                Ok(found) => {
                    let seasons: Vec<moss_catalog::GuideSeason> = found
                        .into_iter()
                        .filter(|s| s.number > 0 && !s.episodes.is_empty())
                        .collect();
                    if !seasons.is_empty() && seasons.len() as i64 != numbered {
                        layout = Some(seasons);
                        from_guide = true;
                    }
                }
                Err(e) if e.is_not_configured() || e.is_not_found() => {}
                Err(e) if matches!(e, Error::Canceled) => return Err(e),
                Err(e) => tracing::warn!(
                    series = target.id(),
                    error = %e,
                    "guide provider failed"
                ),
            }
        }
        if layout.is_none() {
            if let Some(groups) = sp.as_season_groups() {
                match groups.season_groups(&info.external_id, numbered).await {
                    Ok(Some(found)) if !found.is_empty() => layout = Some(found),
                    Ok(_) => {}
                    Err(e) if matches!(e, Error::Canceled) => return Err(e),
                    Err(e) => tracing::warn!(
                        series = target.id(),
                        error = %e,
                        "season groups failed"
                    ),
                }
            }
        }
        let mut plan = super::episode_order::plan(&listing, layout.as_deref(), order);
        plan.layout_from_guide = from_guide;
        Ok(plan)
    }

    /// Marks a title as wanted and fetches its guide and episode thumbnails,
    /// as a refresh does for a series a library holds. The row is kept by the
    /// cache sweep until the mark is cleared.
    pub async fn want_title(
        &self,
        metadata_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let Some(titles) = self.store.titles() else {
            return Ok(());
        };
        let title = titles
            .get_title_metadata(metadata_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get title"))?;
        if title.kind != moss_catalog::TITLE_SERIES {
            return Err(Error::message("metadata: only a series has a guide"));
        }
        titles
            .set_title_wanted(metadata_id, true)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: mark title wanted"))?;
        self.fetch_title_guide(metadata_id, cancel).await
    }

    /// Fetches and stores the guide (seasons and episodes) of the series
    /// titles_metadata row `metadata_id`, without marking it wanted. The
    /// request options read the seasons from it.
    pub async fn fetch_title_guide(
        &self,
        metadata_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let stills = self.fetch_title_guide_deferred(metadata_id, cancel).await?;
        self.download_title_stills(stills, cancel).await
    }

    /// Like [`Self::fetch_title_guide`], but stores the guide rows only and
    /// returns the stills still to download, so the caller can answer first
    /// and pass them to [`Self::download_title_stills`] later.
    pub async fn fetch_title_guide_deferred(
        &self,
        metadata_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Vec<moss_catalog::GuideStill>> {
        let Some(titles) = self.store.titles() else {
            return Ok(Vec::new());
        };
        let title = titles
            .get_title_metadata(metadata_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get title"))?;
        if title.kind != moss_catalog::TITLE_SERIES {
            return Err(Error::message("metadata: only a series has a guide"));
        }
        let Some(provider) = self.providers.iter().find(|p| p.name() == title.provider) else {
            return Err(Error::message(format!(
                "metadata: provider {} is not configured",
                title.provider
            )));
        };
        let Some(sp) = provider.as_series() else {
            return Err(Error::message("metadata: provider has no series support"));
        };
        let info = sp.series(&title.provider_id).await?;
        let target = GuideTarget::Title(metadata_id);
        let (listed, complete) = self.fetch_listing(target, sp, &info, &[], cancel).await?;
        let plan = self
            .plan_guide(
                target,
                sp,
                &info,
                &listed,
                super::episode_order::ORDER_SEASONS,
            )
            .await?;
        let ids = self.guide_ids(&info, &plan);
        self.save_guide(target, ids, &plan.seasons, &[], complete, cancel)
            .await
    }

    /// Downloads the stills of guide rows [`Self::fetch_title_guide_deferred`]
    /// stored. A cancel stops it between two stills.
    pub async fn download_title_stills(
        &self,
        stills: Vec<moss_catalog::GuideStill>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        for still in stills {
            if cancel.is_cancelled() {
                return Err(Error::Canceled);
            }
            self.refresh_images_for(
                moss_catalog::OWNER_METADATA,
                &still.id,
                still_kinds(still.thumb_url, still.large_url),
                cancel,
            )
            .await?;
        }
        Ok(())
    }

    /// Saves the guide, and for a cached or wanted title downloads the still
    /// of every listed episode to its guide row. A failed download is logged
    /// and leaves the episode without one.
    ///
    /// `handled` lists the seasons `apply_season` already applied in this
    /// refresh. `complete` is false when the guide may miss listed seasons.
    async fn store_guide(
        &self,
        target: GuideTarget<'_>,
        ids: GuideIds<'_>,
        seasons: &[moss_catalog::GuideSeason],
        handled: &[i64],
        complete: bool,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let stills = self
            .save_guide(target, ids, seasons, handled, complete, cancel)
            .await?;
        self.download_title_stills(stills, cancel).await
    }

    /// Saves the guide rows. For a library series every listed episode gets
    /// its own row (see [`Self::store_library_guide`]). For a cached or wanted
    /// title it returns the stills to download (see
    /// [`Self::download_title_stills`]); a library series has none left.
    async fn save_guide(
        &self,
        target: GuideTarget<'_>,
        ids: GuideIds<'_>,
        seasons: &[moss_catalog::GuideSeason],
        handled: &[i64],
        complete: bool,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Vec<moss_catalog::GuideStill>> {
        let stored = match target {
            GuideTarget::Series(series_id) => {
                self.store
                    .replace_series_guide(series_id, ids.provider, ids.external_id, seasons)
                    .await
            }
            GuideTarget::Title(metadata_id) => match self.store.titles() {
                Some(titles) => {
                    titles
                        .replace_title_guide(metadata_id, ids.provider, ids.external_id, seasons)
                        .await
                }
                None => Ok(moss_catalog::GuideStored::default()),
            },
        }
        .map_err(|e| Error::Catalog(e).context("metadata: replace series guide"))?;
        self.remove_image_files(&stored.removed_paths);
        if let GuideTarget::Series(series_id) = target {
            self.store_library_guide(series_id, seasons, handled, complete, cancel)
                .await?;
            return Ok(Vec::new());
        }
        Ok(stored.stills)
    }

    /// Gives a library series a row for every episode the guide lists, with or
    /// without a file (unless the setting is off, then only for episodes with a
    /// file), and links each episode to its guide row. A created row, and a
    /// row in a season `apply_season` did not handle, takes its details from
    /// the guide. Every listed episode kept for the library gets its stills,
    /// stored on its guide row (on the episode row when the series has no
    /// guide rows), so one title in two libraries downloads them once; the
    /// series' old per-episode rows nothing links go with their files. Then
    /// it drops the episodes the guide no longer lists.
    async fn store_library_guide(
        &self,
        series_id: &str,
        seasons: &[moss_catalog::GuideSeason],
        handled: &[i64],
        complete: bool,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let keep = *self.keep_missing.load();
        let rows = self
            .store
            .ensure_guide_episodes(series_id, seasons, keep)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: create guide episodes"))?;
        let moss_catalog::GuideLinks {
            links,
            removed_paths,
        } = self
            .store
            .link_guide_episodes(series_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: link guide episodes"))?;
        self.remove_image_files(&removed_paths);
        for row in rows {
            if cancel.is_cancelled() {
                return Err(Error::Canceled);
            }
            let Some(listed) = seasons
                .iter()
                .find(|s| s.number == row.season_number)
                .and_then(|s| s.episodes.iter().find(|e| e.number == row.episode.number))
            else {
                continue;
            };
            if row.created || !handled.contains(&row.season_number) {
                let info = EpisodeInfo {
                    number: listed.number,
                    absolute_number: listed.absolute_number,
                    title: listed.title.clone(),
                    overview: listed.overview.clone(),
                    air_date: listed.air_date.clone(),
                    runtime_s: listed.runtime_s,
                    ..EpisodeInfo::default()
                };
                let update = build_episode_update(&row.episode, &info);
                self.store
                    .apply_episode_metadata(&row.episode.id, &update)
                    .await
                    .map_err(|e| {
                        Error::Catalog(e)
                            .context(&format!("metadata: apply episode {}", listed.number))
                    })?;
            }
            if !keep && !row.episode.has_file {
                continue;
            }
            let (owner_kind, owner_id) = moss_catalog::image_owner::art_owner(
                moss_catalog::OWNER_EPISODE,
                &row.episode.id,
                links.get(&row.episode.id).map(String::as_str),
            );
            self.refresh_images_for(
                owner_kind,
                &owner_id,
                still_kinds(listed.still_url.clone(), listed.large_still_url.clone()),
                cancel,
            )
            .await?;
        }
        if complete {
            let gone = self
                .store
                .drop_unlisted_episodes(series_id, seasons)
                .await
                .map_err(|e| Error::Catalog(e).context("metadata: drop unlisted episodes"))?;
            self.remove_image_files(&gone);
        }
        Ok(())
    }

    /// Deletes the episodes that have no file, with their details, stills and
    /// credits, when the setting is off. Run when the setting changes.
    pub async fn clean_episodes_without_files(&self) -> Result<()> {
        if *self.keep_missing.load() {
            return Ok(());
        }
        let paths = self
            .store
            .delete_episodes_without_files()
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: delete episodes without files"))?;
        self.remove_image_files(&paths);
        Ok(())
    }

    /// Applies one provider season to a stored season and its episodes.
    async fn apply_season(
        &self,
        season: &Season,
        season_info: &SeasonInfo,
        episodes: &[Episode],
        parent: &TitleParent,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let mut season_meta = String::new();
        if !parent.id.is_empty() {
            let title = if season_info.title.is_empty() {
                format!("Season {}", season.number)
            } else {
                season_info.title.clone()
            };
            (season_meta, _) = link_title(
                self,
                moss_catalog::OWNER_SEASON,
                &season.id,
                TitleMetadata {
                    kind: moss_catalog::TITLE_SEASON.to_string(),
                    provider: parent.provider.clone(),
                    provider_id: season_provider_id(&parent.external_id, season.number),
                    parent_id: parent.id.clone(),
                    title,
                    overview: season_info.overview.clone(),
                    date: season_info.air_date.clone(),
                    year: year_of_date(&season_info.air_date),
                    season_number: season.number,
                    poster_url: first_url(&season_info.posters),
                    ..TitleMetadata::default()
                },
                &std::collections::BTreeMap::new(),
            )
            .await?;
        }
        // The poster goes on the season's metadata row when it has one.
        let (art_kind, art_id) = moss_catalog::image_owner::art_owner(
            moss_catalog::OWNER_SEASON,
            &season.id,
            Some(&season_meta),
        );
        self.refresh_images_for(
            art_kind,
            &art_id,
            vec![super::images::ImageKinds {
                kind: moss_catalog::IMAGE_POSTER.to_string(),
                refs: season_info.posters.clone(),
            }],
            cancel,
        )
        .await?;

        let mut by_number: std::collections::BTreeMap<i64, &EpisodeInfo> =
            std::collections::BTreeMap::new();
        for episode in &season_info.episodes {
            by_number.entry(episode.number).or_insert(episode);
        }
        for episode in episodes {
            let Some(provider_episode) = by_number.get(&episode.number) else {
                continue;
            };
            let update = build_episode_update(episode, provider_episode);
            self.store
                .apply_episode_metadata(&episode.id, &update)
                .await
                .map_err(|e| {
                    Error::Catalog(e)
                        .context(&format!("metadata: apply episode {}", episode.number))
                })?;
        }
        Ok(())
    }

    /// Refreshes every series of a shows library one after another. Go's
    /// `(Result, error)`; returns `Canceled` when the refresh was cancelled.
    pub async fn refresh_series_library(
        &self,
        library_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
        report: &(dyn Fn(Progress) + Send + Sync),
    ) -> (LibraryRefreshResult, Option<Error>) {
        let mut result = LibraryRefreshResult::default();
        let series = match self.store.list_series(library_id).await {
            Ok(series) => series,
            Err(e) => {
                return (
                    result,
                    Some(Error::Catalog(e).context("metadata: list series")),
                )
            }
        };
        let total = series.len() as i64;
        report(Progress { done: 0, total });
        for (i, show) in series.iter().enumerate() {
            if cancel.is_cancelled() {
                return (result, Some(Error::Canceled));
            }
            let (outcome, error) = self.refresh_series(&show.id, cancel).await;
            match error {
                Some(_) if cancel.is_cancelled() => {
                    if outcome == Some(Outcome::Matched) {
                        result.matched += 1;
                    }
                    return (result, Some(Error::Canceled));
                }
                Some(e) => {
                    result.failed += 1;
                    result.add_error(format!("{} ({}): {e}", show.title, show.id));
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
