//! Series search, details and seasons. Port of
//! `internal/catalog/metadata/tmdb/tv.go`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{
    Alias, Candidate, EpisodeInfo, Error, ImageRef, Query, Rating, Result, SeasonInfo, SeriesInfo,
};

use super::client::pick_size;
use super::movie::year_of;
use super::{Client, BACKDROP_SIZE, POSTER_SIZE, STILL_LARGE_SIZE, STILL_SIZE};

#[derive(Debug, Default, Deserialize)]
struct NamedItem {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct SearchResponse {
    #[serde(default)]
    results: Vec<SearchResult>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct SearchResult {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    first_air_date: String,
    #[serde(default)]
    popularity: f64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    original_name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    original_language: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    overview: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    poster_path: String,
}

impl From<SearchResult> for Candidate {
    fn from(result: SearchResult) -> Self {
        Self {
            external_id: result.id.to_string(),
            title: result.name,
            year: year_of(&result.first_air_date),
            popularity: result.popularity,
            original_title: result.original_name,
            original_language: result.original_language,
            date: result.first_air_date,
            overview: result.overview,
            poster_path: result.poster_path,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct Keywords {
    #[serde(default)]
    results: Vec<NamedItem>,
}

#[derive(Debug, Default, Deserialize)]
struct ContentRatings {
    #[serde(default)]
    results: Vec<ContentRating>,
}

#[derive(Debug, Default, Deserialize)]
struct ContentRating {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    iso_3166_1: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    rating: String,
}

#[derive(Debug, Default, Deserialize)]
struct ExternalIds {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    imdb_id: String,
    #[serde(default)]
    tvdb_id: Option<i64>,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    wikidata_id: String,
}

#[derive(Debug, Default, Deserialize)]
struct AlternativeTitles {
    #[serde(default)]
    results: Vec<AltTitle>,
}

#[derive(Debug, Default, Deserialize, Clone)]
pub(crate) struct AltTitle {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    iso_3166_1: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    title: String,
    #[serde(default, rename = "type")]
    kind: String,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Translations {
    #[serde(default)]
    translations: Vec<Translation>,
}

#[derive(Debug, Default, Deserialize)]
struct Translation {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    iso_639_1: String,
    #[serde(default)]
    data: TranslationData,
}

#[derive(Debug, Default, Deserialize)]
struct TranslationData {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    title: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct Images {
    #[serde(default)]
    posters: Vec<super::movie::TmdbImage>,
    #[serde(default)]
    backdrops: Vec<super::movie::TmdbImage>,
    #[serde(default)]
    logos: Vec<super::movie::TmdbImage>,
}

#[derive(Debug, Default, Deserialize)]
struct SpokenLanguage {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    english_name: String,
}

#[derive(Debug, Default, Deserialize)]
struct SeasonSummary {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    air_date: String,
    #[serde(default)]
    episode_count: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    overview: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    poster_path: String,
    #[serde(default)]
    season_number: i64,
}

#[derive(Debug, Default, Deserialize)]
struct TvDetails {
    #[serde(default)]
    videos: super::videos::Videos,
    #[serde(default)]
    popularity: f64,
    #[serde(default)]
    aggregate_credits: Option<super::credits::CreditResponse>,
    #[serde(default)]
    id: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    original_name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    original_language: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    first_air_date: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    status: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    overview: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    tagline: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    homepage: String,
    #[serde(default)]
    adult: bool,
    #[serde(default)]
    vote_average: f64,
    #[serde(default)]
    vote_count: i64,
    #[serde(default)]
    genres: Vec<NamedItem>,
    #[serde(default)]
    networks: Vec<NamedItem>,
    #[serde(default)]
    production_companies: Vec<NamedItem>,
    #[serde(default)]
    production_countries: Vec<NamedItem>,
    #[serde(default)]
    spoken_languages: Vec<SpokenLanguage>,
    #[serde(default)]
    keywords: Keywords,
    #[serde(default)]
    content_ratings: ContentRatings,
    #[serde(default)]
    external_ids: ExternalIds,
    #[serde(default)]
    alternative_titles: AlternativeTitles,
    #[serde(default)]
    translations: Translations,
    #[serde(default)]
    images: Images,
    #[serde(default)]
    seasons: Vec<SeasonSummary>,
}

#[derive(Debug, Default, Deserialize)]
struct TvSeasonDetails {
    #[serde(default)]
    aggregate_credits: Option<super::credits::CreditResponse>,
    #[serde(default)]
    #[allow(dead_code)]
    id: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    overview: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    air_date: String,
    #[serde(default)]
    season_number: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    poster_path: String,
    #[serde(default)]
    episodes: Vec<EpisodeSummary>,
}

#[derive(Debug, Default, Deserialize)]
struct EpisodeSummary {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_i64")]
    id: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    overview: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    air_date: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_i64")]
    episode_number: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_i64")]
    season_number: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_i64")]
    runtime: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    still_path: String,
}

#[derive(Debug, Default, Deserialize)]
struct GroupList {
    #[serde(default)]
    results: Vec<GroupSummary>,
}

#[derive(Debug, Default, Deserialize)]
struct GroupSummary {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "type")]
    kind: i64,
    #[serde(default)]
    group_count: i64,
    #[serde(default)]
    episode_count: i64,
}

#[derive(Debug, Default, Deserialize)]
struct GroupDetails {
    #[serde(default)]
    groups: Vec<GroupSeason>,
}

#[derive(Debug, Default, Deserialize)]
struct GroupSeason {
    #[serde(default)]
    order: i64,
    #[serde(default)]
    episodes: Vec<GroupEpisode>,
}

#[derive(Debug, Default, Deserialize)]
struct GroupEpisode {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    overview: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    air_date: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_i64")]
    runtime: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_i64")]
    order: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    still_path: String,
}

/// TMDB's episode-group types that number episodes in seasons: production (6)
/// and TV (7).
const SEASON_GROUP_TYPES: [i64; 2] = [6, 7];

impl Client {
    /// Searches TV series; `year` is matched against the first air year.
    pub async fn search_series(&self, q: &Query) -> Result<Vec<Candidate>> {
        let mut values = BTreeMap::new();
        values.insert("query".to_string(), q.title.clone());
        values.insert("language".to_string(), self.language().to_string());
        if q.year != 0 {
            values.insert("first_air_date_year".to_string(), q.year.to_string());
        }
        let body = self.get("/search/tv", values).await?;
        let parsed: SearchResponse = serde_json::from_slice(&body)
            .map_err(|e| Error::Message(format!("tmdb: decode series search: {e}")))?;
        Ok(parsed.results.into_iter().map(Candidate::from).collect())
    }

    /// Fetches series details, including candidate images.
    pub async fn series(&self, external_id: &str) -> Result<SeriesInfo> {
        match external_id.parse::<u64>() {
            Ok(id) if id != 0 => {}
            _ => {
                return Err(Error::not_found(format!(
                    "tmdb: invalid series id {external_id:?}: metadata: not found"
                )))
            }
        }
        let lang = self
            .language()
            .split('-')
            .next()
            .unwrap_or_default()
            .to_string();
        let mut values = BTreeMap::new();
        values.insert("language".to_string(), self.language().to_string());
        values.insert(
            "append_to_response".to_string(),
            "keywords,images,external_ids,content_ratings,alternative_titles,translations,aggregate_credits,videos"
                .to_string(),
        );
        values.insert("include_image_language".to_string(), format!("{lang},null"));
        values.insert(
            "include_video_language".to_string(),
            super::videos::languages(&lang),
        );
        let path = format!("/tv/{external_id}");
        let body = self.get(&path, values).await?;
        let d: TvDetails = serde_json::from_slice(&body)
            .map_err(|e| Error::Message(format!("tmdb: decode series {external_id}: {e}")))?;

        let mut info = SeriesInfo {
            trailers: super::videos::trailers(&d.videos, &lang),
            credits: self.resolve_credits(d.aggregate_credits.as_ref()).await?,
            aliases: series_aliases(&d.name, &d.alternative_titles.results, &d.translations),
            provider: self.name().to_string(),
            external_id: d.id.to_string(),
            popularity: d.popularity,
            title: d.name.clone(),
            original_title: d.original_name.clone(),
            original_language: d.original_language.clone(),
            year: year_of(&d.first_air_date),
            first_air_date: d.first_air_date.clone(),
            status: d.status.clone(),
            overview: d.overview.clone(),
            tagline: d.tagline.clone(),
            homepage: d.homepage.clone(),
            adult: d.adult,
            content_rating: self.tv_certification(&d),
            ratings: vec![Rating {
                source: "tmdb".to_string(),
                value: d.vote_average,
                votes: d.vote_count,
            }],
            genres: names(&d.genres),
            keywords: names(&d.keywords.results),
            production_companies: names(&d.production_companies),
            production_countries: names(&d.production_countries),
            networks: names(&d.networks),
            ..SeriesInfo::default()
        };
        for language in &d.spoken_languages {
            if !language.english_name.is_empty() {
                info.spoken_languages.push(language.english_name.clone());
            }
        }
        for season in &d.seasons {
            info.seasons.push(SeasonInfo {
                number: season.season_number,
                title: season.name.clone(),
                overview: season.overview.clone(),
                air_date: season.air_date.clone(),
                episode_count: season.episode_count,
                ..SeasonInfo::default()
            });
            let _ = &season.poster_path;
        }

        let mut ids = BTreeMap::new();
        if !d.external_ids.imdb_id.is_empty() {
            ids.insert("imdb".to_string(), d.external_ids.imdb_id.clone());
        }
        if let Some(tvdb) = d.external_ids.tvdb_id {
            ids.insert("tvdb".to_string(), tvdb.to_string());
        }
        if !d.external_ids.wikidata_id.is_empty() {
            ids.insert("wikidata".to_string(), d.external_ids.wikidata_id.clone());
        }
        info.other_ids = ids;

        if !d.images.posters.is_empty()
            || !d.images.backdrops.is_empty()
            || !d.images.logos.is_empty()
        {
            let config = self.images().await?;
            info.posters = super::movie::image_refs(
                &d.images.posters,
                &config.base_url,
                &pick_size(&config.poster_sizes, POSTER_SIZE),
                &lang,
                false,
            );
            info.backdrops = super::movie::image_refs(
                &d.images.backdrops,
                &config.base_url,
                &pick_size(&config.backdrop_sizes, BACKDROP_SIZE),
                &lang,
                true,
            );
            info.logos = super::movie::logo_refs(&d.images.logos, &config.base_url, &lang);
        }
        Ok(info)
    }

    /// Picks the content rating for the configured region; empty if none.
    fn tv_certification(&self, d: &TvDetails) -> String {
        for rating in &d.content_ratings.results {
            if rating.iso_3166_1.eq_ignore_ascii_case(self.region()) {
                return rating.rating.trim().to_string();
            }
        }
        String::new()
    }

    /// The numbered seasons of the episode group that splits `series_id`'s
    /// own season list (`listed` numbered seasons) into more seasons, when
    /// TMDB has one: a production or TV group, the fullest first. TMDB's own
    /// season list folds a multi-cour show into one long season; these
    /// groups keep the aired seasons. `None` when no group splits the list.
    pub async fn season_groups(
        &self,
        series_id: &str,
        listed: i64,
    ) -> Result<Option<Vec<moss_catalog::GuideSeason>>> {
        if listed <= 0
            || series_id
                .parse::<u64>()
                .ok()
                .filter(|id| *id != 0)
                .is_none()
        {
            return Ok(None);
        }
        let mut values = BTreeMap::new();
        values.insert("language".to_string(), self.language().to_string());
        let body = self
            .get(&format!("/tv/{series_id}/episode_groups"), values.clone())
            .await?;
        let list: GroupList = serde_json::from_slice(&body)
            .map_err(|e| Error::Message(format!("tmdb: decode episode groups: {e}")))?;
        // `group_count` counts a specials group too, so a candidate is only
        // known to split the list once its groups are read.
        let mut candidates: Vec<&GroupSummary> = list
            .results
            .iter()
            .filter(|g| SEASON_GROUP_TYPES.contains(&g.kind) && g.group_count > listed)
            .collect();
        candidates.sort_by_key(|g| std::cmp::Reverse(g.episode_count));
        for pick in candidates {
            let body = self
                .get(&format!("/tv/episode_group/{}", pick.id), values.clone())
                .await?;
            let details: GroupDetails = serde_json::from_slice(&body)
                .map_err(|e| Error::Message(format!("tmdb: decode episode group: {e}")))?;
            let numbered = details.groups.iter().filter(|g| g.order > 0).count() as i64;
            if numbered > listed {
                return self.group_seasons(details).await.map(Some);
            }
        }
        Ok(None)
    }

    /// The numbered seasons of an episode group, episodes numbered by their
    /// order in the group.
    async fn group_seasons(&self, details: GroupDetails) -> Result<Vec<moss_catalog::GuideSeason>> {
        let config = self.images().await?;
        let base = config.base_url.trim_end_matches('/').to_string();
        let size = pick_size(&config.still_sizes, STILL_SIZE);
        let large = pick_size(&config.still_sizes, STILL_LARGE_SIZE);
        let still = |size: &str, path: &str| {
            if path.is_empty() {
                String::new()
            } else {
                format!("{base}/{size}/{}", path.trim_start_matches('/'))
            }
        };
        let mut out: Vec<moss_catalog::GuideSeason> = details
            .groups
            .into_iter()
            .map(|group| {
                let mut episodes = group.episodes;
                episodes.sort_by_key(|e| e.order);
                let episodes: Vec<moss_catalog::GuideEpisode> = episodes
                    .into_iter()
                    .enumerate()
                    .map(|(i, e)| moss_catalog::GuideEpisode {
                        number: i as i64 + 1,
                        absolute_number: 0,
                        title: e.name,
                        overview: e.overview,
                        air_date: e.air_date,
                        runtime_s: e.runtime * 60,
                        still_url: still(&size, &e.still_path),
                        large_still_url: still(&large, &e.still_path),
                        ..moss_catalog::GuideEpisode::default()
                    })
                    .collect();
                moss_catalog::GuideSeason {
                    number: group.order,
                    episode_count: episodes.len() as i64,
                    episodes,
                    ..moss_catalog::GuideSeason::default()
                }
            })
            .filter(|s| s.number > 0)
            .collect();
        out.sort_by_key(|s| s.number);
        Ok(out)
    }

    /// Fetches one season of a series, including its episodes and images.
    pub async fn season(&self, external_id: &str, season_number: i64) -> Result<SeasonInfo> {
        let parsed = external_id.parse::<u64>().ok().filter(|id| *id != 0);
        if parsed.is_none() || season_number < 0 {
            return Err(Error::not_found(format!(
                "tmdb: invalid season {external_id}/{season_number}: metadata: not found"
            )));
        }
        let path = format!("/tv/{external_id}/season/{season_number}");
        let mut values = BTreeMap::new();
        values.insert("language".to_string(), self.language().to_string());
        values.insert(
            "append_to_response".to_string(),
            "aggregate_credits".to_string(),
        );
        let body = self.get(&path, values).await?;
        let d: TvSeasonDetails = serde_json::from_slice(&body)
            .map_err(|e| Error::Message(format!("tmdb: decode season {path}: {e}")))?;

        let number = if d.season_number == 0 && season_number != 0 {
            season_number
        } else {
            d.season_number
        };
        let mut info = SeasonInfo {
            credits: self.resolve_credits(d.aggregate_credits.as_ref()).await?,
            provider: self.name().to_string(),
            series_id: external_id.to_string(),
            number,
            title: d.name.clone(),
            overview: d.overview.clone(),
            air_date: d.air_date.clone(),
            ..SeasonInfo::default()
        };
        for episode in &d.episodes {
            let mut parsed = EpisodeInfo {
                external_id: episode.id.to_string(),
                season_number: episode.season_number,
                number: episode.episode_number,
                title: episode.name.clone(),
                overview: episode.overview.clone(),
                air_date: episode.air_date.clone(),
                runtime_s: episode.runtime * 60,
                ..EpisodeInfo::default()
            };
            if !episode.still_path.is_empty() {
                parsed.stills = vec![ImageRef {
                    url: episode.still_path.clone(),
                    ..ImageRef::default()
                }];
            }
            info.episodes.push(parsed);
        }

        let need_images =
            !d.poster_path.is_empty() || info.episodes.iter().any(|e| !e.stills.is_empty());
        if need_images {
            let config = self.images().await?;
            let base = config.base_url.trim_end_matches('/').to_string();
            if !d.poster_path.is_empty() {
                info.posters = vec![ImageRef {
                    url: format!(
                        "{base}/{}/{}",
                        pick_size(&config.poster_sizes, POSTER_SIZE),
                        d.poster_path.trim_start_matches('/')
                    ),
                    ..ImageRef::default()
                }];
            }
            let size = pick_size(&config.still_sizes, STILL_SIZE);
            let large = pick_size(&config.still_sizes, STILL_LARGE_SIZE);
            for episode in &mut info.episodes {
                episode.large_stills = episode.stills.clone();
                for (refs, size) in [
                    (&mut episode.stills, &size),
                    (&mut episode.large_stills, &large),
                ] {
                    for still in refs {
                        still.url = format!("{base}/{size}/{}", still.url.trim_start_matches('/'));
                    }
                }
            }
        }
        Ok(info)
    }
}

/// The series' alternative titles and translations, skipping empty and
/// repeated ones and the title itself.
fn series_aliases(title: &str, alts: &[AltTitle], translations: &Translations) -> Vec<Alias> {
    let views: Vec<super::movie::AltView> = alts
        .iter()
        .map(|alt| super::movie::AltView {
            country: alt.iso_3166_1.clone(),
            title: alt.title.clone(),
            kind: alt.kind.clone(),
        })
        .collect();
    let translated: Vec<(String, String)> = translations
        .translations
        .iter()
        .map(|translation| {
            let mut name = translation.data.title.clone();
            if name.is_empty() {
                name = translation.data.name.clone();
            }
            (translation.iso_639_1.clone(), name)
        })
        .collect();
    super::movie::aliases_from_views(title, &views, &translated)
}

fn names(items: &[NamedItem]) -> Vec<String> {
    items
        .iter()
        .filter(|item| !item.name.is_empty())
        .map(|item| item.name.clone())
        .collect()
}
