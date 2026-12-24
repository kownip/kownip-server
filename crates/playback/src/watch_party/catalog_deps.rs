//! [`Deps`] over the real catalog, access service and prober.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use super::deps::{Deps, ItemFile, SuggestAsk, Suggestion};
use super::room::SuggestReason;
use crate::progress::items::{CatalogItems, Items as _};
use crate::progress::{self, KIND_EPISODE, KIND_MOVIE};
use crate::start::{choose_file, Items};
use moss_accounts::access;
use moss_catalog::probe::Prober;
use moss_catalog::VideoFile;
use moss_platform::identity;

/// How many candidates a suggestion step looks at.
const STEP_LIMIT: i64 = 50;
/// How many random picks a suggestion tries.
const PICK_TRIES: usize = 20;

/// What a room asks of the rest of moss, answered from the catalog.
pub struct CatalogDeps {
    store: Arc<moss_catalog::Store>,
    access: Arc<access::Service>,
    prober: Arc<dyn Prober>,
    /// The watch progress of every user: Continue Watching, finished titles
    /// and the next episode of a show.
    progress: Arc<progress::Service>,
    items: CatalogItems,
    /// The state of the random pick.
    rng: Mutex<u64>,
    /// How many candidates a suggestion step reads.
    scan: i64,
}

impl CatalogDeps {
    /// Deps over `store` and `access`; `prober` measures files the scan has
    /// not reached yet. `progress` answers for any user: build it without
    /// `with_access`, because the suggestion checks the host's access itself.
    pub fn new(
        store: Arc<moss_catalog::Store>,
        access: Arc<access::Service>,
        prober: Arc<dyn Prober>,
        progress: Arc<progress::Service>,
    ) -> CatalogDeps {
        let seed = moss_platform::timestamp::Timestamp::now().0 as u64;
        CatalogDeps {
            items: CatalogItems::new(Arc::clone(&store)),
            store,
            access,
            prober,
            progress,
            rng: Mutex::new(seed | 1),
            scan: STEP_LIMIT,
        }
    }

    /// Reads at most `scan` candidates in each suggestion step (a test makes
    /// it small to reach the last steps with a small catalog).
    pub fn with_scan_limit(mut self, scan: i64) -> CatalogDeps {
        self.scan = scan;
        self
    }

    /// Seeds the random pick, so a test picks the same title every time.
    pub fn with_seed(self, seed: u64) -> CatalogDeps {
        *self.rng.lock().expect("lock") = seed | 1;
        self
    }

    /// A number from the random pick (xorshift).
    fn random(&self) -> u64 {
        let mut x = self.rng.lock().expect("lock");
        *x ^= *x << 13;
        *x ^= *x >> 7;
        *x ^= *x << 17;
        *x
    }

    async fn library_of(&self, item_id: &str) -> Option<String> {
        let item = self.store.item_files(item_id).await.ok()?;
        self.store
            .owner_library_id(&item.owner_kind, item_id)
            .await
            .ok()
    }
}

#[async_trait]
impl Deps for CatalogDeps {
    async fn own_access(&self, user_id: &str, item_id: &str) -> bool {
        let Some(library) = self.library_of(item_id).await else {
            return false;
        };
        self.access
            .allowed(user_id, &library)
            .await
            .unwrap_or(false)
    }

    async fn item_file(&self, item_id: &str, file_id: Option<&str>) -> Option<ItemFile> {
        let item = self.store.item_files(item_id).await.ok()?;
        let mut file: VideoFile = choose_file(&item.files, file_id.unwrap_or(""), true).ok()?;
        if file.duration_ms <= 0 {
            file = self.prober.probe_now(&file.id).await.ok()?;
        }
        if file.duration_ms <= 0 {
            return None;
        }
        Some(ItemFile {
            item_id: item_id.to_string(),
            file_id: file.id,
            duration_ms: file.duration_ms,
        })
    }

    async fn shareable(&self, item_id: &str) -> bool {
        let Some(library) = self.library_of(item_id).await else {
            return false;
        };
        match self.store.get_library(&library).await {
            Ok(library) => library.watch_party_sharing,
            Err(_) => false,
        }
    }

    async fn suggest(&self, ask: &SuggestAsk<'_>) -> Vec<Suggestion> {
        let mut out = Vec::new();
        self.step_next(ask, &mut out).await;
        self.step_continue(ask, &mut out).await;
        self.step_history(ask, &mut out).await;
        self.step_latest_in_library(ask, &mut out).await;
        self.step_same_genre(ask, &mut out).await;
        self.step_latest_any(ask, &mut out).await;
        self.step_pick(ask, &mut out).await;
        out
    }
}

/// The steps of [`Deps::suggest`]. Each adds titles to the list until it holds
/// `ask.limit`; a step does nothing on a full list.
impl CatalogDeps {
    fn user(host: &str) -> identity::User {
        identity::User {
            id: host.to_string(),
            ..identity::User::default()
        }
    }

    fn full(ask: &SuggestAsk<'_>, out: &[Suggestion]) -> bool {
        out.len() >= ask.limit
    }

    /// The file of `item_id` when the host may be suggested it: it is not the
    /// current title, excluded or listed already, the host has their own
    /// access, has not finished it, and it has a file to play.
    async fn usable(
        &self,
        ask: &SuggestAsk<'_>,
        out: &[Suggestion],
        item_id: &str,
    ) -> Option<ItemFile> {
        if item_id == ask.current
            || ask.exclude.iter().any(|e| e == item_id)
            || out.iter().any(|s| s.file.item_id == item_id)
        {
            return None;
        }
        let (kind, exists) = self.items.item_kind(item_id).await.ok()?;
        if !exists || !self.own_access(ask.host, item_id).await {
            return None;
        }
        match self.progress.store().get(ask.host, &kind, item_id).await {
            Ok(entry) if self.progress.done(&entry) => return None,
            Ok(_) | Err(progress::Error::NotFound) => {}
            Err(_) => return None,
        }
        self.item_file(item_id, None).await
    }

    /// Adds each usable title of `ids` until the list is full.
    async fn add_usable(
        &self,
        ask: &SuggestAsk<'_>,
        out: &mut Vec<Suggestion>,
        ids: impl IntoIterator<Item = String>,
        reason: SuggestReason,
    ) {
        for id in ids {
            if Self::full(ask, out) {
                return;
            }
            if let Some(file) = self.usable(ask, out, &id).await {
                out.push(Suggestion { file, reason });
            }
        }
    }

    /// The episode of `series_id` the host watches next, if there is one.
    async fn next_up(&self, host: &str, series_id: &str) -> Option<String> {
        self.progress
            .next_up(&Self::user(host), Some(series_id), 1)
            .await
            .ok()?
            .into_iter()
            .next()
    }

    /// The libraries the host may see.
    async fn host_libraries(&self, host: &str) -> Vec<String> {
        self.access.libraries(host).await.unwrap_or_default()
    }

    /// A title to play from a movie or an episode owner: a movie as it is, an
    /// episode as the next episode of its show.
    async fn owner_item(&self, host: &str, kind: &str, id: &str) -> Option<String> {
        if kind == KIND_MOVIE {
            return Some(id.to_string());
        }
        let series = self.store.get_episode(id).await.ok()?.series_id;
        self.next_up(host, &series).await
    }

    /// Step 1: the next episode, and the ones after it; for a movie, the next
    /// movies of its collection.
    async fn step_next(&self, ask: &SuggestAsk<'_>, out: &mut Vec<Suggestion>) {
        let Ok((kind, true)) = self.items.item_kind(ask.current).await else {
            return;
        };
        if kind == KIND_EPISODE {
            let mut at = ask.current.to_string();
            for _ in 0..self.scan {
                if Self::full(ask, out) {
                    return;
                }
                let Some(next) = crate::find_next_episode(&self.store, &at)
                    .await
                    .ok()
                    .and_then(|n| n.next)
                else {
                    return;
                };
                self.add_usable(ask, out, [next.id.clone()], SuggestReason::NextEpisode)
                    .await;
                at = next.id;
            }
            return;
        }
        let Ok(movie) = self.store.get_movie(ask.current).await else {
            return;
        };
        if movie.collection_id.is_empty() {
            return;
        }
        let Ok(members) = self.store.collection_members(&movie.collection_id).await else {
            return;
        };
        let Some(at) = members.iter().position(|m| m.id == ask.current) else {
            return;
        };
        let later: Vec<String> = members[at + 1..].iter().map(|m| m.id.clone()).collect();
        self.add_usable(ask, out, later, SuggestReason::NextInCollection)
            .await;
    }

    /// Step 2: the host's Continue Watching.
    async fn step_continue(&self, ask: &SuggestAsk<'_>, out: &mut Vec<Suggestion>) {
        if Self::full(ask, out) {
            return;
        }
        let Ok(row) = self
            .progress
            .continue_row(&Self::user(ask.host), self.scan as usize)
            .await
        else {
            return;
        };
        let ids: Vec<String> = row.into_iter().map(|r| r.entry.owner_id).collect();
        self.add_usable(ask, out, ids, SuggestReason::ContinueWatching)
            .await;
    }

    /// Step 3: the next episode of each show the room played before.
    async fn step_history(&self, ask: &SuggestAsk<'_>, out: &mut Vec<Suggestion>) {
        let mut seen = HashSet::new();
        for id in ask.history {
            if Self::full(ask, out) {
                return;
            }
            let Ok(summary) = self.items.summary(KIND_EPISODE, id).await else {
                continue;
            };
            if summary.series_id.is_empty() || !seen.insert(summary.series_id.clone()) {
                continue;
            }
            if let Some(next) = self.next_up(ask.host, &summary.series_id).await {
                self.add_usable(ask, out, [next], SuggestReason::RoomHistory)
                    .await;
            }
        }
    }

    /// Step 4: the latest titles added to the library of the current title.
    async fn step_latest_in_library(&self, ask: &SuggestAsk<'_>, out: &mut Vec<Suggestion>) {
        if Self::full(ask, out) {
            return;
        }
        let Ok((kind, true)) = self.items.item_kind(ask.current).await else {
            return;
        };
        let Some(library) = self.library_of(ask.current).await else {
            return;
        };
        let Ok(owners) = self
            .store
            .latest_added_owners(&[library], &kind, self.scan)
            .await
        else {
            return;
        };
        let ids: Vec<String> = owners.into_iter().map(|(_, id)| id).collect();
        self.add_usable(ask, out, ids, SuggestReason::LatestAdded)
            .await;
    }

    /// Step 5: titles that share a genre with the current one, most genres in
    /// common first, then the newest.
    async fn step_same_genre(&self, ask: &SuggestAsk<'_>, out: &mut Vec<Suggestion>) {
        if Self::full(ask, out) {
            return;
        }
        let Ok((kind, true)) = self.items.item_kind(ask.current).await else {
            return;
        };
        let (genres, own_series) = if kind == KIND_MOVIE {
            match self.store.get_movie(ask.current).await {
                Ok(movie) => (movie.genres, None),
                Err(_) => return,
            }
        } else {
            let Ok(episode) = self.store.get_episode(ask.current).await else {
                return;
            };
            match self.store.get_series(&episode.series_id).await {
                Ok(series) => (series.genres, Some(episode.series_id)),
                Err(_) => return,
            }
        };
        let libraries = self.host_libraries(ask.host).await;
        let mut tally: HashMap<(String, String), (usize, i64)> = HashMap::new();
        for genre in &genres {
            let Ok(titles) = self
                .store
                .titles_with_genre(&libraries, genre, self.scan * 2)
                .await
            else {
                return;
            };
            for t in titles {
                tally.entry((t.kind, t.id)).or_insert((0, t.added_at)).0 += 1;
            }
        }
        let mut ranked: Vec<((String, String), (usize, i64))> = tally.into_iter().collect();
        ranked.sort_by(|a, b| (b.1 .0, b.1 .1, &a.0 .1).cmp(&(a.1 .0, a.1 .1, &b.0 .1)));
        for ((kind, id), _) in ranked.into_iter().take(self.scan as usize) {
            let item = if kind == moss_catalog::OWNER_SERIES {
                if own_series.as_deref() == Some(id.as_str()) {
                    continue;
                }
                match self.next_up(ask.host, &id).await {
                    Some(episode) => episode,
                    None => continue,
                }
            } else {
                id
            };
            self.add_usable(ask, out, [item], SuggestReason::SameGenre)
                .await;
            if Self::full(ask, out) {
                return;
            }
        }
    }

    /// Step 6: the latest titles added to any library the host may see.
    async fn step_latest_any(&self, ask: &SuggestAsk<'_>, out: &mut Vec<Suggestion>) {
        if Self::full(ask, out) {
            return;
        }
        let libraries = self.host_libraries(ask.host).await;
        let Ok(owners) = self
            .store
            .latest_added_owners(&libraries, "", self.scan)
            .await
        else {
            return;
        };
        let ids: Vec<String> = owners.into_iter().map(|(_, id)| id).collect();
        self.add_usable(ask, out, ids, SuggestReason::LatestAddedAny)
            .await;
    }

    /// Step 7: titles picked at random from the libraries the host may see.
    async fn step_pick(&self, ask: &SuggestAsk<'_>, out: &mut Vec<Suggestion>) {
        if Self::full(ask, out) {
            return;
        }
        let libraries = self.host_libraries(ask.host).await;
        let Ok(count) = self.store.count_owners(&libraries).await else {
            return;
        };
        if count <= 0 {
            return;
        }
        for _ in 0..PICK_TRIES {
            if Self::full(ask, out) {
                return;
            }
            let offset = (self.random() % count as u64) as i64;
            let Ok(Some((kind, id))) = self.store.owner_at(&libraries, offset).await else {
                continue;
            };
            if let Some(item) = self.owner_item(ask.host, &kind, &id).await {
                self.add_usable(ask, out, [item], SuggestReason::Pick).await;
            }
        }
    }
}

#[cfg(test)]
#[path = "catalog_deps_tests.rs"]
mod catalog_deps_tests;
