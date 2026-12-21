//! Resolving a shows library's files to series, seasons and episodes during one
//! scan. Port of `internal/catalog/scan/shows.go`.

use std::collections::HashMap;

use super::Owner;
use moss_catalog::parse::{parse_show, show_folder, sort_title, EpisodeRef, ParsedShow};
use moss_catalog::Store;

/// Resolves the series, seasons and episodes of a shows library during one
/// scan, caching what it finds or creates.
pub struct ShowIndex {
    store: std::sync::Arc<Store>,
    library_id: String,
    series: HashMap<String, String>,
    seasons: HashMap<String, String>,
    episodes: HashMap<String, String>,
    /// Each series' episode rows as the scan found them, to resolve a file
    /// named in the other episode order.
    places: HashMap<String, Vec<moss_catalog::EpisodePlace>>,
    /// The series this index created, for the metadata hand-off.
    pub(crate) created: Vec<String>,
    /// The store's merge count when the caches above were filled: a merge
    /// (a metadata refresh that met a row of the same title) deletes rows,
    /// so the caches start over when it moves.
    merges: u64,
}

impl ShowIndex {
    /// A resolver for `library_id`.
    pub fn new(store: std::sync::Arc<Store>, library_id: &str) -> ShowIndex {
        let merges = store.merge_count();
        ShowIndex {
            merges,
            store,
            library_id: library_id.to_string(),
            series: HashMap::new(),
            seasons: HashMap::new(),
            episodes: HashMap::new(),
            places: HashMap::new(),
            created: Vec::new(),
        }
    }

    /// The records for the file at `rel`; `None` for a file with no episode
    /// marker or no determinable series title. A multi-episode file belongs to
    /// its first episode.
    pub async fn owner_for(&mut self, rel: &str) -> moss_catalog::Result<Option<Owner>> {
        self.owner_of(rel, parse_show(rel)).await
    }

    /// The records for the file at `rel`, which was read as `parsed`, with its
    /// folder's other files in view ([`moss_catalog::parse::episodes_in_folder`]):
    /// a file named only by a number is an episode when its folder holds a run
    /// of them.
    pub async fn owner_of(
        &mut self,
        rel: &str,
        parsed: ParsedShow,
    ) -> moss_catalog::Result<Option<Owner>> {
        if !parsed.placed() {
            return Ok(None);
        }
        let merges = self.store.merge_count();
        if merges != self.merges {
            self.series.clear();
            self.seasons.clear();
            self.episodes.clear();
            self.places.clear();
            self.merges = merges;
        }
        let series_id = self.series_for(&parsed, rel).await?;
        let mut first = Owner::default();
        for (i, reference) in parsed.episodes.iter().enumerate() {
            let episode_id = match self
                .stored_episode(&series_id, *reference, parsed.named_season)
                .await?
            {
                Some(id) => id,
                None => {
                    let season_id = self.season_for(&series_id, reference.season).await?;
                    self.episode_for(&series_id, &season_id, reference.number)
                        .await?
                }
            };
            if i == 0 {
                first = Owner {
                    kind: moss_catalog::OWNER_EPISODE.to_string(),
                    id: episode_id,
                    edition: String::new(),
                };
            }
        }
        Ok(Some(first))
    }

    /// The stored row a file's marker names, by its place or its place in
    /// the other episode order ([`moss_catalog::at_place`]), else, when the
    /// name gives no season (`named_season` false), the row whose absolute
    /// number the number is, if it airs in the folder's season
    /// ([`moss_catalog::at_absolute_in_season`]); `None` when no row the
    /// scan started with is any of these.
    async fn stored_episode(
        &mut self,
        series_id: &str,
        reference: EpisodeRef,
        named_season: bool,
    ) -> moss_catalog::Result<Option<String>> {
        if !self.places.contains_key(series_id) {
            let places = self.store.episode_places(series_id).await?;
            self.places.insert(series_id.to_string(), places);
        }
        let places = &self.places[series_id];
        let at = (reference.season, reference.number);
        let found =
            moss_catalog::at_place(places, at, |p| p.place, |p| p.alternate).or_else(|| {
                if named_season {
                    return None;
                }
                moss_catalog::at_absolute_in_season(
                    places,
                    at,
                    |p| p.absolute,
                    moss_catalog::EpisodePlace::aired_season,
                )
            });
        Ok(found.map(|p| p.id.clone()))
    }

    /// The series of the file at `rel`: the one its folder resolved to
    /// earlier in this scan, else the one its import mark names (the title
    /// the import was for, whatever the folder is called), else the one of
    /// its name that holds files of its show folder already
    /// ([`Store::series_holding_folder`]), else the one its folder title
    /// names ([`Store::find_series`]), else a new one.
    async fn series_for(&mut self, parsed: &ParsedShow, rel: &str) -> moss_catalog::Result<String> {
        let key = parsed.key();
        if let Some(id) = self.series.get(&key) {
            return Ok(id.clone());
        }
        if let Some(id) = self.store.marked_title(&self.library_id, rel).await? {
            self.series.insert(key, id.clone());
            return Ok(id);
        }
        if let Some(folder) = show_folder(rel) {
            if let Some(id) = self
                .store
                .series_holding_folder(&self.library_id, &folder, &parsed.title)
                .await?
            {
                self.series.insert(key, id.clone());
                return Ok(id);
            }
        }
        let series = match self
            .store
            .find_series(&self.library_id, &parsed.title, parsed.year)
            .await
        {
            Ok(series) => series,
            Err(moss_catalog::Error::NotFound) => {
                let mut series = moss_catalog::Series {
                    library_id: self.library_id.clone(),
                    title: parsed.title.clone(),
                    sort_title: sort_title(&parsed.title),
                    year: parsed.year,
                    ..moss_catalog::Series::default()
                };
                self.store.create_series(&mut series).await?;
                self.created.push(series.id.clone());
                series
            }
            Err(e) => return Err(e),
        };
        if series.id.is_empty() {
            return Err(moss_catalog::Error::Message(
                "scan: series has no id".to_string(),
            ));
        }
        self.series.insert(key, series.id.clone());
        Ok(series.id)
    }

    async fn season_for(&mut self, series_id: &str, number: i64) -> moss_catalog::Result<String> {
        let key = format!("{series_id}|{number}");
        if let Some(id) = self.seasons.get(&key) {
            return Ok(id.clone());
        }
        let season = match self.store.find_season(series_id, number).await {
            Ok(season) => season,
            Err(moss_catalog::Error::NotFound) => {
                let mut season = moss_catalog::Season {
                    series_id: series_id.to_string(),
                    number,
                    ..moss_catalog::Season::default()
                };
                self.store.create_season(&mut season).await?;
                season
            }
            Err(e) => return Err(e),
        };
        self.seasons.insert(key, season.id.clone());
        Ok(season.id)
    }

    /// Finds or creates one episode. A created episode has no title yet; the
    /// metadata refresh fills it in.
    async fn episode_for(
        &mut self,
        series_id: &str,
        season_id: &str,
        number: i64,
    ) -> moss_catalog::Result<String> {
        let key = format!("{season_id}|{number}");
        if let Some(id) = self.episodes.get(&key) {
            return Ok(id.clone());
        }
        let episode = match self.store.find_episode(season_id, number).await {
            Ok(episode) => episode,
            Err(moss_catalog::Error::NotFound) => {
                let mut episode = moss_catalog::Episode {
                    season_id: season_id.to_string(),
                    series_id: series_id.to_string(),
                    number,
                    ..moss_catalog::Episode::default()
                };
                self.store.save_episode(&mut episode).await?;
                episode
            }
            Err(e) => return Err(e),
        };
        self.episodes.insert(key, episode.id.clone());
        Ok(episode.id)
    }
}
