//! The catalog view the progress handler needs. Port of
//! `internal/playback/progress/items.go`.

use std::collections::HashSet;

use async_trait::async_trait;

use super::{KIND_EPISODE, KIND_MOVIE};
use crate::{NextLookup, SkippedEpisode};
use moss_catalog::browse::{
    backdrop_url, episode_still_url, episode_thumb_url, logo_url, poster_url, series_backdrop_url,
    series_logo_url, series_poster_url,
};
use moss_catalog::{
    Store, IMAGE_BACKDROP, IMAGE_LOGO, IMAGE_POSTER, IMAGE_STILL, IMAGE_THUMB, OWNER_EPISODE,
    OWNER_MOVIE, OWNER_SERIES,
};

/// The item data continue-watching needs to render a card. For an episode it is
/// the series title and year, because the card represents the show; the episode
/// itself is identified by id and the next episode object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// The item id.
    pub id: String,
    /// The series id, for episodes.
    pub series_id: String,
    /// The card's title.
    pub title: String,
    /// The card's year.
    pub year: i64,
    /// The episode's season number; 0 for movies.
    pub season_number: i64,
    /// The episode number within its season; 0 for movies.
    pub episode_number: i64,
    /// The library of the movie or series.
    pub library_id: String,
    /// The movie's or series' genres.
    pub genres: Vec<String>,
    /// The movie's or series' tagline, for the hero. An episode's hero shows
    /// its series, as the title and art do.
    pub tagline: String,
    /// The movie's or series' overview, for the hero (not the episode's own).
    pub overview: String,
}

/// The images a card and the hero draw. Each URL is empty when the image does
/// not exist. Read only for the items a row keeps, in one batch (see
/// [`Items::card_art`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardArt {
    /// The movie's or series' poster.
    pub poster_url: String,
    /// The episode's still, else its thumbnail, as `getEpisode` gives it; empty
    /// for movies.
    pub still_url: String,
    /// The movie's or series' backdrop.
    pub backdrop_url: String,
    /// The movie's or series' clear logo.
    pub logo_url: String,
}

/// The ids of every episode of a series: seasons by number, then episodes by
/// number.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SeriesEpisodes {
    /// The specials (season 0). They are not a part of the story that comes
    /// before season 1.
    pub specials: Vec<String>,
    /// The episodes of the numbered seasons.
    pub numbered: Vec<String>,
}

impl SeriesEpisodes {
    /// Every id, in season and episode order.
    pub fn all(&self) -> Vec<String> {
        [self.specials.as_slice(), &self.numbered].concat()
    }
}

/// The catalog view the progress handler needs. It is deliberately
/// consumer-defined so HTTP tests do not need a database.
#[async_trait]
pub trait Items: Send + Sync {
    /// Reports which kind of owner `id` names: `(kind, exists)`.
    async fn item_kind(&self, id: &str) -> moss_catalog::Result<(String, bool)>;
    /// Whether `file_id` belongs to the item.
    async fn file_exists(
        &self,
        kind: &str,
        item_id: &str,
        file_id: &str,
    ) -> moss_catalog::Result<bool>;
    /// Whether the item has a live file: something to play.
    async fn has_file(&self, kind: &str, id: &str) -> moss_catalog::Result<bool>;
    /// The card data for an item.
    async fn summary(&self, kind: &str, id: &str) -> moss_catalog::Result<Summary>;
    /// The art of each card, in the order of `cards`. One call for the whole
    /// row, so the entries a row drops cost no image reads.
    async fn card_art(&self, cards: &[&Summary]) -> moss_catalog::Result<Vec<CardArt>>;
    /// The episode that follows `episode_id`.
    async fn next_episode(&self, episode_id: &str) -> moss_catalog::Result<NextLookup>;
    /// The episodes of a series; `None` when the series does not exist.
    async fn series_episodes(
        &self,
        series_id: &str,
    ) -> moss_catalog::Result<Option<SeriesEpisodes>>;
    /// The episodes of a series that have no file, in watch order.
    async fn series_missing(&self, _series_id: &str) -> moss_catalog::Result<Vec<SkippedEpisode>> {
        Ok(Vec::new())
    }
}

/// Adapts the catalog store to [`Items`].
pub struct CatalogItems {
    store: std::sync::Arc<Store>,
}

impl CatalogItems {
    /// Wraps the catalog store.
    pub fn new(store: std::sync::Arc<Store>) -> CatalogItems {
        CatalogItems { store }
    }
}

/// `url` when `kinds` holds `kind`, else empty (the card leaves it out).
fn url_if(kinds: Option<&HashSet<String>>, kind: &str, url: impl FnOnce() -> String) -> String {
    if kinds.is_some_and(|k| k.contains(kind)) {
        url()
    } else {
        String::new()
    }
}

#[async_trait]
impl Items for CatalogItems {
    async fn item_kind(&self, id: &str) -> moss_catalog::Result<(String, bool)> {
        match self.store.get_movie(id).await {
            Ok(_) => return Ok((KIND_MOVIE.to_string(), true)),
            Err(moss_catalog::Error::NotFound) => {}
            Err(e) => return Err(e),
        }
        match self.store.get_episode(id).await {
            Ok(_) => Ok((KIND_EPISODE.to_string(), true)),
            Err(moss_catalog::Error::NotFound) => Ok((String::new(), false)),
            Err(e) => Err(e),
        }
    }

    async fn file_exists(
        &self,
        kind: &str,
        item_id: &str,
        file_id: &str,
    ) -> moss_catalog::Result<bool> {
        let files = match kind {
            KIND_MOVIE => self.store.list_movie_files(item_id).await?,
            KIND_EPISODE => self.store.list_episode_files(item_id).await?,
            _ => return Ok(false),
        };
        Ok(files.iter().any(|file| file.id == file_id))
    }

    async fn has_file(&self, kind: &str, id: &str) -> moss_catalog::Result<bool> {
        self.store.has_live_file(kind, id).await
    }

    async fn summary(&self, kind: &str, id: &str) -> moss_catalog::Result<Summary> {
        match kind {
            KIND_MOVIE => {
                let movie = self.store.get_movie(id).await?;
                Ok(Summary {
                    id: movie.id,
                    title: movie.title,
                    year: movie.year,
                    library_id: movie.library_id,
                    genres: movie.genres,
                    tagline: movie.tagline,
                    overview: movie.overview,
                    ..Summary::default()
                })
            }
            KIND_EPISODE => {
                let episode = self.store.get_episode(id).await?;
                let series = self.store.get_series(&episode.series_id).await?;
                let season = self.store.get_season(&episode.season_id).await?;
                Ok(Summary {
                    id: episode.id,
                    series_id: series.id,
                    title: series.title,
                    year: series.year,
                    season_number: season.number,
                    episode_number: episode.number,
                    library_id: series.library_id,
                    genres: series.genres,
                    tagline: series.tagline,
                    overview: series.overview,
                })
            }
            _ => Err(moss_catalog::Error::Message(format!(
                "progress: summary: unknown owner kind {kind:?}"
            ))),
        }
    }

    async fn card_art(&self, cards: &[&Summary]) -> moss_catalog::Result<Vec<CardArt>> {
        // A movie draws its own art; an episode its series' art and its own
        // still or thumbnail.
        let mut owners: Vec<(&str, &str)> = Vec::with_capacity(cards.len() * 2);
        for card in cards {
            if card.series_id.is_empty() {
                owners.push((OWNER_MOVIE, &card.id));
            } else {
                owners.push((OWNER_SERIES, &card.series_id));
                owners.push((OWNER_EPISODE, &card.id));
            }
        }
        let art = self.store.art_kinds(&owners).await?;
        let kinds = |owner: &str, id: &str| art.get(&(owner.to_string(), id.to_string()));
        Ok(cards
            .iter()
            .map(|card| {
                if card.series_id.is_empty() {
                    let own = kinds(OWNER_MOVIE, &card.id);
                    return CardArt {
                        poster_url: url_if(own, IMAGE_POSTER, || poster_url(&card.id)),
                        backdrop_url: url_if(own, IMAGE_BACKDROP, || backdrop_url(&card.id)),
                        logo_url: url_if(own, IMAGE_LOGO, || logo_url(&card.id)),
                        still_url: String::new(),
                    };
                }
                let show = kinds(OWNER_SERIES, &card.series_id);
                let shots = kinds(OWNER_EPISODE, &card.id);
                // As `getEpisode`: the still, else the thumbnail.
                let still = match url_if(shots, IMAGE_STILL, || episode_still_url(&card.id)) {
                    still if still.is_empty() => {
                        url_if(shots, IMAGE_THUMB, || episode_thumb_url(&card.id))
                    }
                    still => still,
                };
                CardArt {
                    poster_url: url_if(show, IMAGE_POSTER, || series_poster_url(&card.series_id)),
                    backdrop_url: url_if(show, IMAGE_BACKDROP, || {
                        series_backdrop_url(&card.series_id)
                    }),
                    logo_url: url_if(show, IMAGE_LOGO, || series_logo_url(&card.series_id)),
                    still_url: still,
                }
            })
            .collect())
    }

    async fn next_episode(&self, episode_id: &str) -> moss_catalog::Result<NextLookup> {
        crate::find_next_episode(&self.store, episode_id).await
    }

    async fn series_episodes(
        &self,
        series_id: &str,
    ) -> moss_catalog::Result<Option<SeriesEpisodes>> {
        match self.store.get_series(series_id).await {
            Ok(_) => {}
            Err(moss_catalog::Error::NotFound) => return Ok(None),
            Err(e) => return Err(e),
        }
        let mut out = SeriesEpisodes::default();
        for season in self.store.list_seasons(series_id).await? {
            let ids = if season.number == 0 {
                &mut out.specials
            } else {
                &mut out.numbered
            };
            for episode in self.store.list_episodes(&season.id).await? {
                ids.push(episode.id);
            }
        }
        Ok(Some(out))
    }

    async fn series_missing(&self, series_id: &str) -> moss_catalog::Result<Vec<SkippedEpisode>> {
        let mut out = Vec::new();
        for season in self.store.list_seasons(series_id).await? {
            for episode in self.store.list_episodes(&season.id).await? {
                if !episode.has_file {
                    out.push(SkippedEpisode {
                        id: episode.id,
                        season_number: season.number,
                        number: episode.number,
                        title: episode.title,
                    });
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;
