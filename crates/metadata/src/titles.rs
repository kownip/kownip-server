//! The `titles_metadata` side of a refresh: storing the provider's own
//! description of a title, and the cache sweep. Port of
//! `internal/catalog/metadata/titles.go`.

use super::images::ImageKinds;
use super::{
    Alias, Error, ImageRef, MovieInfo, Rating, Result, SeasonInfo, SeriesInfo, Service, Trailer,
};
use moss_catalog::{
    Credit, TitleAlias, TitleMetadata, IMAGE_BACKDROP, IMAGE_LOGO, IMAGE_POSTER, OWNER_METADATA,
};
use moss_platform::timestamp::{Duration, DAY};

/// How long moss keeps provider data in `titles_metadata`: TMDB's terms forbid
/// caching its data for more than 6 months.
pub const MAX_TITLE_AGE: Duration = Duration(180 * DAY.0);

/// Counts what a sweep did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepResult {
    /// Library items whose metadata was fetched again.
    pub refreshed: i64,
    /// Discovery rows no library holds, deleted.
    pub deleted: i64,
    /// Refreshes that failed; their rows are retried on the next sweep.
    pub failed: i64,
}

/// What the provider says about one title row: its description, art
/// candidates and the details the row does not hold.
struct Described {
    owner_kind: &'static str,
    title: TitleMetadata,
    images: Vec<ImageKinds>,
    details: TitleDetails,
}

/// What a title's provider says that its `titles_metadata` row does not hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TitleDetails {
    /// The provider's absolute URL of the best backdrop; empty when it has
    /// none.
    pub backdrop_url: String,
    /// The absolute URLs of up to [`MOST_SCENES`] pictures to show one after
    /// another, the best backdrop first; empty when there is none.
    pub scenes: Vec<String>,
    /// The provider's absolute URL of the title as a picture; empty when it
    /// has none.
    pub logo_url: String,
    /// The provider's own rating, when it has one.
    pub rating: Option<Rating>,
    /// Trailers and teasers, the best first.
    pub trailers: Vec<Trailer>,
    /// The cast and crew, as the provider orders them.
    pub credits: Vec<Credit>,
    /// The title's ids, by provider name.
    pub external_ids: std::collections::BTreeMap<String, String>,
    /// The seasons of a series, without episodes; empty for a film.
    pub seasons: Vec<SeasonInfo>,
}

/// The most pictures of a title that a client shows one after another.
const MOST_SCENES: usize = 5;
/// A narrower picture is not sharp when it fills a window.
const LEAST_SCENE_WIDTH: i64 = 1280;
/// So many scenes are worth a picture that nobody voted for. Among those are
/// drawings of fans and blurry frames, and nothing in the provider's answer
/// tells them from the good ones, so they only fill up a title that has little
/// else.
const SCENES_WITHOUT_VOTES: usize = 3;

/// The scenes out of `backdrops`, which are the best first: the first of them,
/// whatever it is, then those without text that people voted for, then the
/// widest of the rest.
fn scenes(backdrops: &[ImageRef]) -> Vec<String> {
    let Some((first, others)) = backdrops.split_first() else {
        return Vec::new();
    };
    let clean = others
        .iter()
        .filter(|image| image.language.is_empty() && image.width >= LEAST_SCENE_WIDTH);
    let (voted, mut others): (Vec<_>, Vec<_>) = clean.partition(|image| image.votes > 0);
    others.sort_by_key(|image| std::cmp::Reverse(image.width));
    let mut urls = vec![first.url.clone()];
    for (images, most) in [(voted, MOST_SCENES), (others, SCENES_WITHOUT_VOTES)] {
        for image in images {
            if urls.len() < most && !urls.contains(&image.url) {
                urls.push(image.url.clone());
            }
        }
    }
    urls
}

/// The ids of the title `row` names: `others` and the row's own, which wins.
fn ids_of(
    row: &TitleMetadata,
    mut others: std::collections::BTreeMap<String, String>,
) -> std::collections::BTreeMap<String, String> {
    others.insert(row.provider.clone(), row.provider_id.clone());
    others
}

/// The `titles_metadata` part of the catalog, when it has one.
pub(super) fn aliases_of(aliases: &[Alias]) -> Vec<TitleAlias> {
    aliases
        .iter()
        .map(|a| TitleAlias {
            language: a.language.clone(),
            country: a.country.clone(),
            r#type: a.r#type.clone(),
            text: a.title.clone(),
        })
        .collect()
}

pub(super) fn first_url(images: &[super::ImageRef]) -> String {
    images.first().map(|i| i.url.clone()).unwrap_or_default()
}

/// The primary provider's own description of the movie.
pub(super) fn movie_title(info: &MovieInfo) -> TitleMetadata {
    TitleMetadata {
        kind: moss_catalog::TITLE_MOVIE.to_string(),
        provider: info.provider.clone(),
        provider_id: info.external_id.clone(),
        title: info.title.clone(),
        original_title: info.original_title.clone(),
        original_language: info.original_language.clone(),
        year: info.year,
        popularity: info.popularity,
        date: info.release_date.clone(),
        runtime_s: info.runtime_s,
        status: info.status.clone(),
        overview: info.overview.clone(),
        tagline: info.tagline.clone(),
        homepage: info.homepage.clone(),
        content_rating: info.content_rating.clone(),
        adult: info.adult,
        genres: info.genres.clone(),
        keywords: info.keywords.clone(),
        production_companies: info.production_companies.clone(),
        production_countries: info.production_countries.clone(),
        spoken_languages: info.spoken_languages.clone(),
        collection_name: info.collection_name.clone(),
        poster_url: first_url(&info.posters),
        aliases: aliases_of(&info.aliases),
        ..TitleMetadata::default()
    }
}

/// The primary provider's own description of the series.
pub(super) fn series_title(info: &SeriesInfo) -> TitleMetadata {
    TitleMetadata {
        kind: moss_catalog::TITLE_SERIES.to_string(),
        provider: info.provider.clone(),
        provider_id: info.external_id.clone(),
        title: info.title.clone(),
        original_title: info.original_title.clone(),
        original_language: info.original_language.clone(),
        year: info.year,
        popularity: info.popularity,
        date: info.first_air_date.clone(),
        status: info.status.clone(),
        overview: info.overview.clone(),
        tagline: info.tagline.clone(),
        homepage: info.homepage.clone(),
        content_rating: info.content_rating.clone(),
        adult: info.adult,
        genres: info.genres.clone(),
        keywords: info.keywords.clone(),
        production_companies: info.production_companies.clone(),
        production_countries: info.production_countries.clone(),
        spoken_languages: info.spoken_languages.clone(),
        networks: info.networks.clone(),
        poster_url: first_url(&info.posters),
        aliases: aliases_of(&info.aliases),
        ..TitleMetadata::default()
    }
}

/// Season rows are keyed under their series, since providers number them
/// within it. Episodes link to the series' guide rows instead.
pub(super) fn season_provider_id(series_external_id: &str, season: i64) -> String {
    format!("{series_external_id}/s{season}")
}

/// The year at the start of an ISO date; 0 when absent or malformed.
pub(super) fn year_of_date(date: &str) -> i64 {
    if date.len() < 4 {
        return 0;
    }
    date[..4].parse().unwrap_or(0)
}

/// Keeps `ids` (provider name to id) on the guide row `meta_id`, in
/// external_ids under the row's id. A failure is logged: the ids only help
/// searches for requests.
async fn keep_title_ids(
    service: &Service,
    owner_kind: &str,
    meta_id: &str,
    ids: &std::collections::BTreeMap<String, String>,
) {
    if meta_id.is_empty() {
        return;
    }
    for (name, value) in ids {
        if let Err(e) = service
            .store
            .set_external_id(owner_kind, meta_id, name, value)
            .await
        {
            tracing::warn!(title = meta_id, provider = %name, error = %e, "metadata: cannot keep a title id");
        }
    }
}

/// Stores `t` in titles_metadata and links the item to it. Returns the
/// metadata row's id and the id of the library row that holds the link: a
/// movie or series whose library already holds the title merges into the
/// older row ([`moss_catalog::Store::link_metadata`]), and the rest of a
/// refresh goes on with that row. `other_ids` (provider name to id) are kept
/// on the metadata row before the link, which compares them: the library can
/// hold the title from another provider. They also let a request search by a
/// TVDB or IMDb id.
pub(super) async fn link_title(
    service: &Service,
    owner_kind: &str,
    owner_id: &str,
    mut t: TitleMetadata,
    other_ids: &std::collections::BTreeMap<String, String>,
) -> Result<(String, String)> {
    let Some(titles) = service.store.titles() else {
        return Ok((String::new(), owner_id.to_string()));
    };
    t.detailed = true;
    t.fetched_at = (service.now)();
    titles
        .upsert_title_metadata(&mut t)
        .await
        .map_err(|e| Error::Catalog(e).context("metadata: store title metadata"))?;
    keep_title_ids(service, owner_kind, &t.id, other_ids).await;
    let ids: &[(&str, &str)] = if matches!(
        owner_kind,
        moss_catalog::OWNER_MOVIE | moss_catalog::OWNER_SERIES
    ) && !t.provider_id.is_empty()
    {
        &[(t.provider.as_str(), t.provider_id.as_str())]
    } else {
        &[]
    };
    let holder = titles
        .link_metadata(owner_kind, owner_id, &t.id, ids)
        .await
        .map_err(|e| Error::Catalog(e).context("metadata: link title metadata"))?;
    Ok((t.id, holder))
}

impl Service {
    /// Fetches the provider's full description of the film or series row
    /// `meta_id` (typically one only seen in a search) and stores it as a
    /// detailed row, with the title's ids in external_ids under the row, so
    /// a request can search indexers by IMDb or TVDB id and knows the
    /// runtime. The row keeps its id. Answers what the row does not hold;
    /// no image is downloaded.
    pub async fn fetch_title_details(&self, meta_id: &str) -> Result<TitleDetails> {
        let titles = self.title_store()?;
        let row = titles
            .get_title_metadata(meta_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get title metadata"))?;
        let fetched = self.describe(&row).await?;
        self.store_details(&row, &fetched).await?;
        Ok(fetched.details)
    }

    /// Season `number` of the series row `meta_id`, with its episodes, as the
    /// row's provider lists it. Nothing is stored.
    pub async fn fetch_title_season(&self, meta_id: &str, number: i64) -> Result<SeasonInfo> {
        let row = self
            .title_store()?
            .get_title_metadata(meta_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get title metadata"))?;
        let provider = self.provider_of(&row)?;
        let series = provider.as_series().ok_or_else(|| {
            Error::message(format!("metadata: {} describes no series", row.provider))
        })?;
        series.season(&row.provider_id, number).await
    }

    /// Downloads the poster, backdrop and logo of the title row `meta_id`
    /// onto the row itself (owner kind `metadata`), for a title that is
    /// requested but in no library yet. Only the kinds the row has no image
    /// of are downloaded, so art a library refresh already chose is kept;
    /// when all three are stored the provider is not asked. A row that is
    /// not detailed yet is stored detailed from the same answer. A download
    /// that fails is logged and leaves that kind absent.
    pub async fn store_title_art(
        &self,
        meta_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let titles = self.title_store()?;
        let row = titles
            .get_title_metadata(meta_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: get title metadata"))?;
        let stored = self
            .store
            .list_images(OWNER_METADATA, meta_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: list images"))?;
        let missing: Vec<&str> = [IMAGE_POSTER, IMAGE_BACKDROP, IMAGE_LOGO]
            .into_iter()
            .filter(|kind| !stored.iter().any(|image| image.kind == *kind))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let fetched = self.describe(&row).await?;
        let kinds: Vec<ImageKinds> = fetched
            .images
            .iter()
            .filter(|kind| missing.contains(&kind.kind.as_str()))
            .cloned()
            .collect();
        if !row.detailed {
            self.store_details(&row, &fetched).await?;
        }
        self.refresh_images_for(OWNER_METADATA, meta_id, kinds, cancel)
            .await
    }

    fn title_store(&self) -> Result<&dyn super::store::TitleStore> {
        self.store
            .titles()
            .ok_or_else(|| Error::message("metadata: no title store"))
    }

    /// The provider that `row` came from.
    fn provider_of(&self, row: &TitleMetadata) -> Result<&std::sync::Arc<dyn super::Provider>> {
        self.providers
            .iter()
            .find(|p| p.name() == row.provider)
            .ok_or_else(|| Error::message(format!("metadata: no provider {:?}", row.provider)))
    }

    /// Asks the row's provider for the film or series `row` names.
    async fn describe(&self, row: &TitleMetadata) -> Result<Described> {
        let provider = self.provider_of(row)?;
        // `context` turns NotConfigured into a message; keep it, so a caller
        // can tell it from a failure.
        let ctx = |e: Error| match e {
            Error::NotConfigured => e,
            e => e.context(&format!("metadata: {}", row.provider)),
        };
        let art = |posters: &[ImageRef], backdrops: &[ImageRef], logos: &[ImageRef]| {
            vec![
                ImageKinds {
                    kind: IMAGE_POSTER.to_string(),
                    refs: posters.to_vec(),
                },
                ImageKinds {
                    kind: IMAGE_BACKDROP.to_string(),
                    refs: backdrops.to_vec(),
                },
                ImageKinds {
                    kind: IMAGE_LOGO.to_string(),
                    refs: logos.to_vec(),
                },
            ]
        };
        match row.kind.as_str() {
            moss_catalog::TITLE_MOVIE => {
                let info = provider.movie(&row.provider_id).await.map_err(ctx)?;
                let info = super::service::complete(info, provider.as_ref(), &row.provider_id);
                Ok(Described {
                    owner_kind: moss_catalog::OWNER_MOVIE,
                    title: movie_title(&info),
                    images: art(&info.posters, &info.backdrops, &info.logos),
                    details: TitleDetails {
                        backdrop_url: first_url(&info.backdrops),
                        scenes: scenes(&info.backdrops),
                        logo_url: first_url(&info.logos),
                        rating: info.ratings.first().cloned(),
                        trailers: info.trailers,
                        credits: info.credits.unwrap_or_default(),
                        external_ids: ids_of(row, info.other_ids),
                        seasons: Vec::new(),
                    },
                })
            }
            moss_catalog::TITLE_SERIES => {
                let series = provider.as_series().ok_or_else(|| {
                    Error::message(format!("metadata: {} describes no series", row.provider))
                })?;
                let info = series.series(&row.provider_id).await.map_err(ctx)?;
                let info =
                    super::service::complete_series(info, provider.as_ref(), &row.provider_id);
                Ok(Described {
                    owner_kind: moss_catalog::OWNER_SERIES,
                    title: series_title(&info),
                    images: art(&info.posters, &info.backdrops, &info.logos),
                    details: TitleDetails {
                        backdrop_url: first_url(&info.backdrops),
                        scenes: scenes(&info.backdrops),
                        logo_url: first_url(&info.logos),
                        rating: info.ratings.first().cloned(),
                        trailers: info.trailers,
                        credits: info.credits.unwrap_or_default(),
                        external_ids: ids_of(row, info.other_ids),
                        seasons: info.seasons,
                    },
                })
            }
            other => Err(Error::message(format!(
                "metadata: no details to fetch for a {other}"
            ))),
        }
    }

    /// Stores `fetched` as the detailed description of `row`, in place, and
    /// the title's ids under it.
    async fn store_details(&self, row: &TitleMetadata, fetched: &Described) -> Result<()> {
        let titles = self.title_store()?;
        let mut t = fetched.title.clone();
        // The row's own key, so the upsert updates it in place.
        t.provider = row.provider.clone();
        t.provider_id = row.provider_id.clone();
        t.detailed = true;
        t.fetched_at = (self.now)();
        titles
            .upsert_title_metadata(&mut t)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: store title metadata"))?;
        keep_title_ids(
            self,
            fetched.owner_kind,
            &t.id,
            &fetched.details.external_ids,
        )
        .await;
        Ok(())
    }

    /// Keeps the images of cached titles (no library holds them) under
    /// `max_bytes`: deletes the least recently used titles first. 0 means no
    /// cap. Returns how many titles it deleted.
    pub async fn sweep_cache_size(&self, max_bytes: i64) -> Result<i64> {
        let Some(stale) = self.store.stale() else {
            return Ok(0);
        };
        if max_bytes <= 0 {
            return Ok(0);
        }
        let mut titles = stale.cache_titles().await.map_err(Error::Catalog)?;
        let mut total: i64 = titles.iter().map(|t| t.bytes).sum();
        if total <= max_bytes {
            return Ok(0);
        }
        titles.sort_by(|a, b| a.used_at.0.cmp(&b.used_at.0).then(a.id.cmp(&b.id)));
        let mut drop = Vec::new();
        for title in titles {
            if total <= max_bytes {
                break;
            }
            if title.bytes > 0 {
                total -= title.bytes;
                drop.push(title.id);
            }
        }
        let swept = stale
            .delete_title_metadata(&drop)
            .await
            .map_err(Error::Catalog)?;
        self.remove_image_files(&swept.image_paths);
        Ok(swept.deleted)
    }

    /// Keeps `titles_metadata` within `max_age`: rows older than that are
    /// fetched again when a library item links to them, and deleted otherwise.
    pub async fn sweep_titles(
        &self,
        max_age: Duration,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<SweepResult> {
        let mut result = SweepResult::default();
        let Some(stale) = self.store.stale() else {
            return Ok(result);
        };
        let max_age = if max_age.0 <= 0 || max_age.0 > MAX_TITLE_AGE.0 {
            MAX_TITLE_AGE
        } else {
            max_age
        };
        let (linked, unlinked) = stale
            .stale_titles((self.now)().sub(max_age))
            .await
            .map_err(Error::Catalog)?;
        let swept = stale
            .delete_title_metadata(&unlinked)
            .await
            .map_err(Error::Catalog)?;
        result.deleted = swept.deleted;
        self.remove_image_files(&swept.image_paths);
        for link in linked {
            if cancel.is_cancelled() {
                return Err(Error::Canceled);
            }
            let (outcome, error) = match link.owner_kind.as_str() {
                moss_catalog::OWNER_MOVIE => self.refresh_movie(&link.owner_id, cancel).await,
                moss_catalog::OWNER_SERIES => self.refresh_series(&link.owner_id, cancel).await,
                _ => (Some(super::Outcome::Skipped), None),
            };
            match (outcome, error) {
                (_, Some(e)) => {
                    result.failed += 1;
                    tracing::warn!(
                        kind = %link.owner_kind,
                        id = %link.owner_id,
                        "metadata: refresh of an expired title failed: {e}"
                    );
                }
                (Some(super::Outcome::Matched), None) => result.refreshed += 1,
                _ => result.failed += 1,
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backdrop(url: &str, width: i64, votes: i64, language: &str) -> ImageRef {
        ImageRef {
            url: url.to_string(),
            width,
            language: language.to_string(),
            votes,
            ..ImageRef::default()
        }
    }

    #[test]
    fn scenes_are_the_pictures_people_voted_for() {
        let many = [
            backdrop("best", 1920, 4, ""),
            backdrop("narrow", 1000, 9, ""),
            backdrop("second", 3840, 2, ""),
            backdrop("best", 1920, 4, ""),
            backdrop("unseen", 3840, 0, ""),
            backdrop("third", 1280, 1, ""),
            backdrop("fourth", 1920, 1, ""),
            backdrop("fifth", 1920, 1, ""),
            backdrop("sixth", 1920, 1, ""),
            backdrop("lettering", 3840, 9, "en"),
        ];
        assert_eq!(
            scenes(&many),
            ["best", "second", "third", "fourth", "fifth"]
        );
    }

    #[test]
    fn pictures_without_votes_only_fill_up_a_few_scenes() {
        let few = [
            backdrop("best", 1920, 4, ""),
            backdrop("small", 1280, 0, ""),
            backdrop("large", 2880, 0, ""),
            backdrop("medium", 1920, 0, ""),
        ];
        assert_eq!(scenes(&few), ["best", "large", "medium"]);
    }

    #[test]
    fn the_best_backdrop_is_a_scene_whatever_it_is() {
        assert_eq!(scenes(&[backdrop("only", 0, 0, "en")]), ["only"]);
        assert!(scenes(&[]).is_empty());
    }
}
