//! Movie search and details. Port of `internal/catalog/metadata/tmdb/movie.go`.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{Alias, Candidate, CollectionRef, Error, ImageRef, MovieInfo, Query, Rating, Result};

use super::client::pick_size;
use super::{Client, BACKDROP_SIZE, POSTER_SIZE};

#[derive(Debug, Default, Deserialize)]
struct NamedItem {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
}

/// `belongs_to_collection`: the collection a movie is in.
#[derive(Debug, Default, Deserialize)]
struct CollectionItem {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
}

#[derive(Debug, Default, Deserialize, Clone)]
pub(crate) struct TmdbImage {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    pub(crate) file_path: String,
    #[serde(default)]
    pub(crate) width: i64,
    #[serde(default)]
    pub(crate) height: i64,
    /// `iso_639_1`; absent or null for a textless image.
    #[serde(default)]
    pub(crate) iso_639_1: Option<String>,
    #[serde(default)]
    pub(crate) vote_average: f64,
    #[serde(default)]
    pub(crate) vote_count: i64,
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
    title: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    release_date: String,
    #[serde(default)]
    popularity: f64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    original_title: String,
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
            title: result.title,
            year: year_of(&result.release_date),
            popularity: result.popularity,
            original_title: result.original_title,
            original_language: result.original_language,
            date: result.release_date,
            overview: result.overview,
            poster_path: result.poster_path,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct Keywords {
    #[serde(default)]
    keywords: Vec<NamedItem>,
}

#[derive(Debug, Default, Deserialize)]
struct ReleaseDates {
    #[serde(default)]
    results: Vec<ReleaseCountry>,
}

#[derive(Debug, Default, Deserialize)]
struct ReleaseCountry {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    iso_3166_1: String,
    #[serde(default)]
    release_dates: Vec<ReleaseDate>,
}

#[derive(Debug, Default, Deserialize)]
struct ReleaseDate {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    certification: String,
    #[serde(default, rename = "type")]
    kind: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    release_date: String,
}

#[derive(Debug, Default, Deserialize)]
struct Images {
    #[serde(default)]
    posters: Vec<TmdbImage>,
    #[serde(default)]
    backdrops: Vec<TmdbImage>,
    #[serde(default)]
    logos: Vec<TmdbImage>,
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
    titles: Vec<AltTitle>,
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
    pub(crate) translations: Vec<Translation>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct Translation {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    iso_639_1: String,
    #[serde(default)]
    data: TranslationData,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct TranslationData {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    title: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    name: String,
}

#[derive(Debug, Default, Deserialize)]
struct SpokenLanguage {
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    english_name: String,
}

#[derive(Debug, Default, Deserialize)]
struct Details {
    #[serde(default)]
    videos: super::videos::Videos,
    #[serde(default)]
    popularity: f64,
    #[serde(default)]
    credits: Option<super::credits::CreditResponse>,
    #[serde(default)]
    id: i64,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    imdb_id: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    title: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    original_title: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    original_language: String,
    #[serde(default)]
    #[serde(deserialize_with = "crate::tmdb::null_string")]
    release_date: String,
    #[serde(default)]
    runtime: i64,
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
    production_companies: Vec<NamedItem>,
    #[serde(default)]
    production_countries: Vec<NamedItem>,
    #[serde(default)]
    spoken_languages: Vec<SpokenLanguage>,
    #[serde(default)]
    belongs_to_collection: Option<CollectionItem>,
    #[serde(default)]
    keywords: Keywords,
    #[serde(default)]
    release_dates: ReleaseDates,
    #[serde(default)]
    images: Images,
    #[serde(default)]
    external_ids: ExternalIds,
    #[serde(default)]
    alternative_titles: AlternativeTitles,
    #[serde(default)]
    translations: Translations,
}

impl Client {
    /// Searches movies, best first.
    pub async fn search_movie(&self, q: &Query) -> Result<Vec<Candidate>> {
        let mut values = BTreeMap::new();
        values.insert("query".to_string(), q.title.clone());
        values.insert("language".to_string(), self.language().to_string());
        if q.year != 0 {
            values.insert("year".to_string(), q.year.to_string());
        }
        let body = self.get("/search/movie", values).await?;
        let parsed: SearchResponse = serde_json::from_slice(&body)
            .map_err(|e| Error::Message(format!("tmdb: decode search: {e}")))?;
        Ok(parsed.results.into_iter().map(Candidate::from).collect())
    }

    /// Fetches movie details, including candidate images.
    pub async fn movie(&self, external_id: &str) -> Result<MovieInfo> {
        match external_id.parse::<u64>() {
            Ok(id) if id != 0 => {}
            _ => {
                return Err(Error::not_found(format!(
                    "tmdb: invalid movie id {external_id:?}: metadata: not found"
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
            "release_dates,keywords,images,external_ids,alternative_titles,translations,credits,videos"
                .to_string(),
        );
        values.insert("include_image_language".to_string(), format!("{lang},null"));
        values.insert(
            "include_video_language".to_string(),
            super::videos::languages(&lang),
        );
        let path = format!("/movie/{external_id}");
        let body = self.get(&path, values).await?;
        let d: Details = serde_json::from_slice(&body)
            .map_err(|e| Error::Message(format!("tmdb: decode movie {external_id}: {e}")))?;

        let mut info = MovieInfo {
            trailers: super::videos::trailers(&d.videos, &lang),
            credits: self.resolve_credits(d.credits.as_ref()).await?,
            aliases: aliases(&d.title, &d.alternative_titles.titles, &d.translations),
            provider: self.name().to_string(),
            external_id: d.id.to_string(),
            popularity: d.popularity,
            title: d.title.clone(),
            original_title: d.original_title.clone(),
            original_language: d.original_language.clone(),
            year: year_of(&d.release_date),
            release_date: d.release_date.clone(),
            in_cinemas_date: earliest_release(&d.release_dates, &[2, 3]),
            digital_release_date: earliest_release(&d.release_dates, &[4]),
            physical_release_date: earliest_release(&d.release_dates, &[5]),
            runtime_s: d.runtime * 60,
            status: d.status.clone(),
            overview: d.overview.clone(),
            tagline: d.tagline.clone(),
            homepage: d.homepage.clone(),
            adult: d.adult,
            content_rating: self.certification(&d),
            ratings: vec![Rating {
                source: "tmdb".to_string(),
                value: d.vote_average,
                votes: d.vote_count,
            }],
            genres: names(&d.genres),
            keywords: names(&d.keywords.keywords),
            production_companies: names(&d.production_companies),
            production_countries: names(&d.production_countries),
            ..MovieInfo::default()
        };
        for language in &d.spoken_languages {
            if !language.english_name.is_empty() {
                info.spoken_languages.push(language.english_name.clone());
            }
        }
        if let Some(collection) = &d.belongs_to_collection {
            info.collection_name = collection.name.clone();
            if collection.id > 0 {
                let mut reference = CollectionRef {
                    provider: info.provider.clone(),
                    provider_id: collection.id.to_string(),
                    name: collection.name.clone(),
                    overview: String::new(),
                };
                // The overview is optional: a failed lookup leaves it empty and
                // the movie still refreshes.
                if let Ok(overview) = self.collection_overview(collection.id).await {
                    reference.overview = overview;
                }
                info.collection = Some(reference);
            }
        }

        let mut ids = BTreeMap::new();
        if !d.imdb_id.is_empty() {
            ids.insert("imdb".to_string(), d.imdb_id.clone());
        } else if !d.external_ids.imdb_id.is_empty() {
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
            info.posters = image_refs(
                &d.images.posters,
                &config.base_url,
                &pick_size(&config.poster_sizes, POSTER_SIZE),
                &lang,
                false,
            );
            info.backdrops = image_refs(
                &d.images.backdrops,
                &config.base_url,
                &pick_size(&config.backdrop_sizes, BACKDROP_SIZE),
                &lang,
                true,
            );
            info.logos = logo_refs(&d.images.logos, &config.base_url, &lang);
        }
        Ok(info)
    }

    /// Picks the certification for the configured region: the first non-empty
    /// one, ordered by release type (theatrical first) and then by earliest
    /// release date.
    fn certification(&self, d: &Details) -> String {
        let mut best = String::new();
        let mut best_rank = 99;
        let mut best_date = String::new();
        for region in &d.release_dates.results {
            if !region.iso_3166_1.eq_ignore_ascii_case(self.region()) {
                continue;
            }
            for date in &region.release_dates {
                let certification = date.certification.trim();
                if certification.is_empty() {
                    continue;
                }
                let rank = cert_rank(date.kind);
                if rank < best_rank || (rank == best_rank && date.release_date < best_date) {
                    best = certification.to_string();
                    best_rank = rank;
                    best_date = date.release_date.clone();
                }
            }
        }
        best
    }
}

/// The earliest date, over every country, of a release whose TMDB type is in
/// `kinds` (1 premiere, 2 limited theatrical, 3 theatrical, 4 digital,
/// 5 physical, 6 TV), as `YYYY-MM-DD`; empty when there is none.
fn earliest_release(dates: &ReleaseDates, kinds: &[i64]) -> String {
    dates
        .results
        .iter()
        .flat_map(|region| region.release_dates.iter())
        .filter(|date| kinds.contains(&date.kind))
        .filter_map(|date| date.release_date.get(..10))
        .filter(|day| chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok())
        .min()
        .map(str::to_string)
        .unwrap_or_default()
}

/// The order release types are preferred in: theatrical, limited theatrical,
/// premiere, then digital, physical, TV.
fn cert_rank(kind: i64) -> i32 {
    match kind {
        3 => 0,
        2 => 1,
        1 => 2,
        4 => 3,
        5 => 4,
        6 => 5,
        _ => 98,
    }
}

/// Prefers the configured language for posters and language-less artwork for
/// backdrops. Ties are ordered by `vote_average` descending.
pub(crate) fn image_refs(
    input: &[TmdbImage],
    base: &str,
    size: &str,
    language: &str,
    textless_first: bool,
) -> Vec<ImageRef> {
    if input.is_empty() {
        return Vec::new();
    }
    let mut images: Vec<TmdbImage> = input.to_vec();
    let rank = |image: &TmdbImage| -> i32 {
        match image.iso_639_1.as_deref() {
            None | Some("") => {
                if textless_first {
                    0
                } else {
                    1
                }
            }
            Some(lang) if lang == language => {
                if textless_first {
                    1
                } else {
                    0
                }
            }
            Some(_) => 2,
        }
    };
    images.sort_by(|a, b| {
        let (ra, rb) = (rank(a), rank(b));
        if ra != rb {
            return ra.cmp(&rb);
        }
        b.vote_average
            .partial_cmp(&a.vote_average)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let base = base.trim_end_matches('/');
    images
        .iter()
        .map(|image| ImageRef {
            url: format!("{base}/{size}/{}", image.file_path.trim_start_matches('/')),
            width: image.width,
            height: image.height,
            language: image.iso_639_1.clone().unwrap_or_default(),
            votes: image.vote_count,
        })
        .collect()
}

/// TMDB can serve an SVG logo as PNG; use that raster variant so the image
/// service never serves untrusted SVG as active content.
pub(crate) fn logo_refs(input: &[TmdbImage], base: &str, language: &str) -> Vec<ImageRef> {
    let mut refs = image_refs(input, base, "original", language, false);
    for reference in &mut refs {
        if reference.url.to_lowercase().ends_with(".svg") {
            reference.url.truncate(reference.url.len() - 4);
            reference.url.push_str(".png");
        }
    }
    refs
}

fn names(items: &[NamedItem]) -> Vec<String> {
    items
        .iter()
        .filter(|item| !item.name.is_empty())
        .map(|item| item.name.clone())
        .collect()
}

/// One alternative title, in the shape both the movie and series endpoints
/// report it.
pub(crate) struct AltView {
    pub country: String,
    pub title: String,
    pub kind: String,
}

/// Joins alternative titles and translated titles, skipping empty and repeated
/// ones and the title itself.
pub(crate) fn aliases_from_views(
    title: &str,
    alts: &[AltView],
    translations: &[(String, String)],
) -> Vec<Alias> {
    use std::collections::HashSet;
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(title.to_string());
    let mut out = Vec::new();
    for alt in alts {
        if alt.title.is_empty() {
            continue;
        }
        if !seen.insert(format!("{}|{}", alt.country, alt.title)) {
            continue;
        }
        out.push(Alias {
            country: alt.country.clone(),
            r#type: alt.kind.clone(),
            title: alt.title.clone(),
            ..Alias::default()
        });
    }
    for (language, name) in translations {
        if name.is_empty() || name == title {
            continue;
        }
        if !seen.insert(format!("{language}#{name}")) {
            continue;
        }
        out.push(Alias {
            language: language.clone(),
            title: name.clone(),
            ..Alias::default()
        });
    }
    out
}

/// The movie endpoint's alternative titles and translations.
pub(crate) fn aliases(title: &str, alts: &[AltTitle], translations: &Translations) -> Vec<Alias> {
    let views: Vec<AltView> = alts
        .iter()
        .map(|alt| AltView {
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
    aliases_from_views(title, &views, &translated)
}

/// Parses the year from `YYYY-MM-DD`; 0 if absent or malformed.
pub(crate) fn year_of(date: &str) -> i64 {
    if date.len() < 4 {
        return 0;
    }
    date[..4].parse().unwrap_or(0)
}
