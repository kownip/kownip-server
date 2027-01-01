//! What a tile of a title shows: its pictures without the rest of its details.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::client::pick_size;
use super::movie::{image_refs, TmdbImage};
use super::{null_string, Client};
use crate::{Error, Kind, Result};

/// The sizes of the pictures of a tile, which is at most about 500 points wide.
const POSTER: &str = "w500";
const BACKDROP: &str = "w780";
const LOGO: &str = "w500";

/// A title as a tile shows it. An empty field is not known.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Showcase {
    /// The mean vote, 0 to 10.
    pub vote_average: f64,
    /// How many people voted.
    pub votes: i64,
    /// The poster.
    pub poster_url: String,
    /// The wide picture, one without text when there is one.
    pub backdrop_url: String,
    /// The title as a picture with a clear background.
    pub logo_url: String,
    /// One line about it.
    pub tagline: String,
    /// What it is about.
    pub overview: String,
    /// Its genres, the main one first.
    pub genres: Vec<String>,
    /// The length of a film in seconds.
    pub runtime_s: i64,
    /// How many seasons a series has, without the specials.
    pub seasons: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Details {
    vote_average: f64,
    vote_count: i64,
    #[serde(deserialize_with = "null_string")]
    poster_path: String,
    #[serde(deserialize_with = "null_string")]
    backdrop_path: String,
    #[serde(deserialize_with = "null_string")]
    tagline: String,
    #[serde(deserialize_with = "null_string")]
    overview: String,
    genres: Vec<Named>,
    runtime: Option<i64>,
    number_of_seasons: Option<i64>,
    images: Images,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Images {
    backdrops: Vec<TmdbImage>,
    logos: Vec<TmdbImage>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Named {
    #[serde(deserialize_with = "null_string")]
    name: String,
}

impl Client {
    /// What a tile of the title `id` shows, in one call.
    pub async fn showcase(&self, kind: Kind, id: i64) -> Result<Showcase> {
        let path = match kind {
            Kind::Movie => format!("/movie/{id}"),
            Kind::Series => format!("/tv/{id}"),
        };
        let language = self.language().split('-').next().unwrap_or_default();
        let params = BTreeMap::from([
            ("language".to_string(), self.language().to_string()),
            ("append_to_response".to_string(), "images".to_string()),
            (
                "include_image_language".to_string(),
                format!("{language},null"),
            ),
        ]);
        let body = self.get(&path, params).await?;
        let details: Details = serde_json::from_slice(&body)
            .map_err(|e| Error::message(format!("tmdb: decode {path}: {e}")))?;
        let config = self.images().await?;
        let base = config.base_url.trim_end_matches('/');
        let first = |images: &[TmdbImage], size: &str, textless: bool| {
            image_refs(images, base, size, language, textless)
                .into_iter()
                .next()
                .map(|image| image.url)
        };
        let of_path = |path: &str, size: &str| match path {
            "" => String::new(),
            path => format!("{base}/{size}/{}", path.trim_start_matches('/')),
        };
        let backdrop = pick_size(&config.backdrop_sizes, BACKDROP);
        // An SVG is asked for as PNG, as `logo_refs` does.
        let logo = first(&details.images.logos, LOGO, false).unwrap_or_default();
        let logo = match logo.strip_suffix(".svg") {
            Some(name) => format!("{name}.png"),
            None => logo,
        };
        Ok(Showcase {
            vote_average: details.vote_average,
            votes: details.vote_count,
            poster_url: of_path(
                &details.poster_path,
                &pick_size(&config.poster_sizes, POSTER),
            ),
            backdrop_url: first(&details.images.backdrops, &backdrop, true)
                .unwrap_or_else(|| of_path(&details.backdrop_path, &backdrop)),
            logo_url: logo,
            tagline: details.tagline,
            overview: details.overview,
            genres: details
                .genres
                .into_iter()
                .map(|genre| genre.name)
                .filter(|name| !name.is_empty())
                .collect(),
            runtime_s: details.runtime.unwrap_or(0) * 60,
            seasons: details.number_of_seasons.unwrap_or(0),
        })
    }
}
