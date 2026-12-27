//! Resolving a shows library's files to series, seasons and episodes during one
//! scan. Port of `internal/catalog/scan/shows.go`.

use std::collections::HashMap;

use super::Owner;
use moss_catalog::parse::{
    episodes_in_folder, parse_show, show_folder, sort_title, EpisodeRef, ParsedShow,
};
use moss_catalog::{Store, UnreadFile};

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
    /// marker or no determinable series title. A file with more episodes belongs to
    /// its first one and names the others ([`Owner::later`]).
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
        self.follow_merges();
        let series_id = self.series_for(&parsed, rel).await?;
        let mut episodes = self.episodes_of(&series_id, &parsed).await?;
        let first = episodes.remove(0);
        Ok(Some(Owner {
            kind: moss_catalog::OWNER_EPISODE.to_string(),
            id: first,
            edition: String::new(),
            later: episodes,
        }))
    }

    /// Starts the caches over when a merge deleted rows they may name.
    fn follow_merges(&mut self) {
        let merges = self.store.merge_count();
        if merges != self.merges {
            self.series.clear();
            self.seasons.clear();
            self.episodes.clear();
            self.places.clear();
            self.merges = merges;
        }
    }

    /// The episodes of `series_id` that a file read as `parsed` holds, in the
    /// order of its name, created as needed.
    async fn episodes_of(
        &mut self,
        series_id: &str,
        parsed: &ParsedShow,
    ) -> moss_catalog::Result<Vec<String>> {
        let mut out: Vec<String> = Vec::with_capacity(parsed.episodes.len());
        for reference in &parsed.episodes {
            let id = match self
                .stored_episode(series_id, *reference, parsed.named_season)
                .await?
            {
                Some(id) => id,
                None => {
                    let season_id = self.season_for(series_id, reference.season).await?;
                    self.episode_for(series_id, &season_id, reference.number)
                        .await?
                }
            };
            if !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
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

/// Reads the names of the files that were scanned before a file could count for
/// more than its first episode, and stores the later episodes they hold. Each
/// file is read once. Returns how many files hold more than one.
pub async fn read_double_episodes(store: &std::sync::Arc<Store>) -> moss_catalog::Result<usize> {
    let mut folders: std::collections::BTreeMap<(String, String), Vec<UnreadFile>> =
        std::collections::BTreeMap::new();
    for file in store.files_with_unread_episodes().await? {
        let dir = file.rel_path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let key = (file.library_id.clone(), dir.to_string());
        folders.entry(key).or_default().push(file);
    }
    let mut doubles = 0;
    let mut index: Option<ShowIndex> = None;
    for ((library, dir), files) in folders {
        let names: Vec<String> = files
            .iter()
            .map(|f| {
                f.rel_path
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        let index = match &mut index {
            Some(index) if index.library_id == library => index,
            other => other.insert(ShowIndex::new(std::sync::Arc::clone(store), &library)),
        };
        index.follow_merges();
        let mut read = Vec::with_capacity(files.len());
        for (file, parsed) in files.into_iter().zip(episodes_in_folder(&dir, &names)) {
            let mut later = Vec::new();
            if parsed.episodes.len() > 1 {
                later = index.episodes_of(&file.series_id, &parsed).await?;
                // A file that was given to another episode by hand or by a new
                // episode order keeps that one alone.
                if later.contains(&file.first) {
                    later.retain(|id| *id != file.first);
                } else {
                    later.clear();
                }
            }
            doubles += usize::from(!later.is_empty());
            read.push((file, later));
        }
        store.read_episodes(&read).await?;
    }
    Ok(doubles)
}
