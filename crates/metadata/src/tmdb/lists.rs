//! TMDB's lists of titles: what it recommends beside a title, and what matches
//! a genre, a keyword or a streaming service.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::movie::year_of;
use super::Client;
use crate::{Candidate, Error, Kind, Result};

/// One title of a list, with what TMDB's lists say about a title.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    /// Whether it is a series.
    pub series: bool,
    /// The TMDB id.
    pub id: i64,
    /// The title.
    pub title: String,
    /// The original title.
    pub original_title: String,
    /// The original language, ISO 639-1.
    pub language: String,
    /// The release or first air date, ISO.
    pub date: String,
    /// The overview.
    pub overview: String,
    /// The provider-relative poster path.
    pub poster_path: String,
    /// TMDB's popularity score.
    pub popularity: f64,
    /// The genre ids.
    pub genres: Vec<i64>,
    /// The mean vote, 0 to 10.
    pub vote_average: f64,
    /// How many people voted.
    pub votes: i64,
}

impl From<Listed> for Candidate {
    fn from(item: Listed) -> Self {
        Self {
            external_id: item.id.to_string(),
            year: year_of(&item.date),
            title: item.title,
            popularity: item.popularity,
            original_title: item.original_title,
            original_language: item.language,
            date: item.date,
            overview: item.overview,
            poster_path: item.poster_path,
        }
    }
}

/// What a list holds. An empty field filters nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Genre ids a title has all of.
    pub genres: Vec<i64>,
    /// Genre ids a title has none of.
    pub without_genres: Vec<i64>,
    /// Keyword ids a title has at least one of.
    pub keywords: Vec<i64>,
    /// Company ids, of which one made a title.
    pub companies: Vec<i64>,
    /// Network ids, of which one showed a series first. Films have none.
    pub networks: Vec<i64>,
    /// The original language, ISO 639-1.
    pub language: String,
    /// The streaming service that has the title in the client's region, in its
    /// subscription.
    pub service: Option<i64>,
    /// Films released since, or series with an episode since (ISO date).
    pub since: String,
    /// With `since`: series with an episode from then to this day (ISO date).
    pub aired_until: String,
    /// Films released, or series that began, on this day or later (ISO date).
    pub from: String,
    /// As `from`, on this day or before.
    pub until: String,
    /// The fewest votes.
    pub min_votes: i64,
    /// The lowest mean vote, of 10.
    pub min_rating: Option<i64>,
    /// The page, from 1.
    pub page: i64,
    /// The best rated first, not the most popular.
    pub best_rated: bool,
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    results: Vec<Item>,
}

/// A film has `title` and `release_date`, a series `name` and `first_air_date`.
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct Item {
    id: i64,
    #[serde(alias = "name")]
    title: Option<String>,
    #[serde(alias = "original_name")]
    original_title: Option<String>,
    original_language: Option<String>,
    #[serde(alias = "first_air_date")]
    release_date: Option<String>,
    overview: Option<String>,
    poster_path: Option<String>,
    popularity: f64,
    genre_ids: Vec<i64>,
    vote_average: f64,
    vote_count: i64,
    adult: bool,
}

#[derive(Deserialize)]
struct Genres {
    #[serde(default)]
    genres: Vec<Genre>,
}

#[derive(Deserialize)]
struct Genre {
    id: i64,
    name: Option<String>,
}

fn path_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Movie => "movie",
        Kind::Series => "tv",
    }
}

fn joined(ids: &[i64], separator: &str) -> String {
    ids.iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(separator)
}

impl Client {
    /// What TMDB recommends to someone who liked the title `id`, best first.
    pub async fn recommendations(&self, kind: Kind, id: i64) -> Result<Vec<Listed>> {
        self.list(
            kind,
            &format!("/{}/{id}/recommendations", path_of(kind)),
            BTreeMap::new(),
        )
        .await
    }

    /// The titles that match `filter`, most popular first unless it says
    /// otherwise.
    pub async fn popular(&self, kind: Kind, filter: &Filter) -> Result<Vec<Listed>> {
        let mut params = BTreeMap::from([
            ("include_adult", "false".to_string()),
            (
                "sort_by",
                match filter.best_rated {
                    true => "vote_average.desc",
                    false => "popularity.desc",
                }
                .to_string(),
            ),
            ("page", filter.page.max(1).to_string()),
        ]);
        if !filter.genres.is_empty() {
            params.insert("with_genres", joined(&filter.genres, ","));
        }
        if !filter.without_genres.is_empty() {
            params.insert("without_genres", joined(&filter.without_genres, ","));
        }
        if !filter.keywords.is_empty() {
            params.insert("with_keywords", joined(&filter.keywords, "|"));
        }
        if !filter.companies.is_empty() {
            params.insert("with_companies", joined(&filter.companies, "|"));
        }
        if !filter.networks.is_empty() {
            params.insert("with_networks", joined(&filter.networks, "|"));
        }
        if !filter.language.is_empty() {
            params.insert("with_original_language", filter.language.clone());
        }
        if let Some(service) = filter.service {
            params.insert("with_watch_providers", service.to_string());
            params.insert("watch_region", self.region().to_string());
            params.insert("with_watch_monetization_types", "flatrate".to_string());
        }
        if !filter.since.is_empty() {
            let field = match kind {
                Kind::Movie => "primary_release_date.gte",
                Kind::Series => "air_date.gte",
            };
            params.insert(field, filter.since.clone());
        }
        if kind == Kind::Series && !filter.aired_until.is_empty() {
            params.insert("air_date.lte", filter.aired_until.clone());
        }
        let (from, until) = match kind {
            Kind::Movie => ("primary_release_date.gte", "primary_release_date.lte"),
            Kind::Series => ("first_air_date.gte", "first_air_date.lte"),
        };
        for (field, day) in [(from, &filter.from), (until, &filter.until)] {
            if !day.is_empty() {
                params.insert(field, day.clone());
            }
        }
        if let Some(least) = filter.min_rating {
            params.insert("vote_average.gte", least.to_string());
        }
        if filter.min_votes > 0 {
            params.insert("vote_count.gte", filter.min_votes.to_string());
        }
        self.list(kind, &format!("/discover/{}", path_of(kind)), params)
            .await
    }

    /// The ids of the genres, by their name in the client's language.
    pub async fn genre_ids(&self, kind: Kind) -> Result<BTreeMap<String, i64>> {
        let params = BTreeMap::from([("language".to_string(), self.language().to_string())]);
        let body = self
            .get(&format!("/genre/{}/list", path_of(kind)), params)
            .await?;
        let parsed: Genres = serde_json::from_slice(&body)
            .map_err(|e| Error::message(format!("tmdb: decode genres: {e}")))?;
        Ok(parsed
            .genres
            .into_iter()
            .filter_map(|g| Some((g.name?, g.id)))
            .collect())
    }

    async fn list(
        &self,
        kind: Kind,
        path: &str,
        params: BTreeMap<&str, String>,
    ) -> Result<Vec<Listed>> {
        let mut query: BTreeMap<String, String> = params
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect();
        query.insert("language".to_string(), self.language().to_string());
        let body = self.get(path, query).await?;
        let page: Page = serde_json::from_slice(&body)
            .map_err(|e| Error::message(format!("tmdb: decode {path}: {e}")))?;
        Ok(page
            .results
            .into_iter()
            .filter(|item| !item.adult)
            .map(|item| Listed {
                series: kind == Kind::Series,
                id: item.id,
                title: item.title.unwrap_or_default(),
                original_title: item.original_title.unwrap_or_default(),
                language: item.original_language.unwrap_or_default(),
                date: item.release_date.unwrap_or_default(),
                overview: item.overview.unwrap_or_default(),
                poster_path: item.poster_path.unwrap_or_default(),
                popularity: item.popularity,
                genres: item.genre_ids,
                vote_average: item.vote_average,
                votes: item.vote_count,
            })
            .collect())
    }
}
