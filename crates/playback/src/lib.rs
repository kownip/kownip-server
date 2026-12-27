//! What the playback endpoints share: the episode that follows another. Port of
//! `internal/playback`.
#![deny(unsafe_code)]

pub mod activity;
pub mod admission;
pub mod codes;
pub mod history;
pub mod mediabytes;
pub mod progress;
pub mod selection;
pub mod session_http;
pub mod sessions;
pub mod signedlink;
pub mod sources;
pub mod start;
pub mod watch_party;

use serde::{Deserialize, Serialize};

use moss_catalog::Store;

/// The episode that follows another one. It is the shape both the playback
/// start response and continue-watching expose.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextEpisode {
    /// The episode id.
    pub id: String,
    /// The series it belongs to.
    pub series_id: String,
    /// The season it belongs to.
    pub season_id: String,
    /// The season number.
    pub season_number: i64,
    /// The episode number within the season.
    pub number: i64,
    /// The title.
    pub title: String,
    /// The episodes without a file that lie between the current episode and
    /// this one, in watch order. Empty when this episode follows directly.
    #[serde(default)]
    pub skipped: Vec<SkippedEpisode>,
}

/// An episode without a file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedEpisode {
    /// The episode id.
    pub id: String,
    /// The season number.
    pub season_number: i64,
    /// The episode number within the season.
    pub number: i64,
    /// The title.
    pub title: String,
}

/// The result of looking for the episode that follows another one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NextLookup {
    /// The first following episode that has a file.
    pub next: Option<NextEpisode>,
    /// The episodes without a file that were passed over. When `next` is
    /// `None` this holds the first missing episode after the current one, and
    /// no more.
    pub skipped: Vec<SkippedEpisode>,
}

impl From<Option<NextEpisode>> for NextLookup {
    fn from(next: Option<NextEpisode>) -> Self {
        let skipped = next.as_ref().map(|n| n.skipped.clone()).unwrap_or_default();
        Self { next, skipped }
    }
}

impl NextLookup {
    /// The first missing episode when no later episode has a file.
    pub fn missing(&self) -> Option<SkippedEpisode> {
        if self.next.is_none() {
            self.skipped.first().cloned()
        } else {
            None
        }
    }
}

/// Finds the episode that follows `episode_id` in the series.
///
/// The order is season number, then episode number. The result is the first
/// following episode that has a file; episodes without a file before it are
/// listed in `skipped`. An episode in the same file as this one
/// ([`moss_catalog::Store::twins`]) was played with it and is passed over. When no following episode has a file, `next` is `None`
/// and `skipped` holds the first missing one. Specials are season 0 and sort
/// before season 1.
///
/// A missing episode or season is reported as "no next episode" instead of an
/// error, so a concurrent deletion cannot break playback.
pub async fn find_next_episode(
    store: &Store,
    episode_id: &str,
) -> moss_catalog::Result<NextLookup> {
    find_next_episode_on(
        store,
        &mut moss_platform::db::DbRef::Db(store.db()),
        episode_id,
    )
    .await
}

/// As [`find_next_episode`], on one held connection.
pub async fn find_next_episode_on(
    store: &Store,
    db: &mut moss_platform::db::DbRef<'_>,
    episode_id: &str,
) -> moss_catalog::Result<NextLookup> {
    let episode = match store.get_episode_on(db, episode_id).await {
        Ok(episode) => episode,
        Err(moss_catalog::Error::NotFound) => return Ok(NextLookup::default()),
        Err(e) => return Err(e),
    };
    let season = match store.get_season_on(db, &episode.season_id).await {
        Ok(season) => season,
        Err(moss_catalog::Error::NotFound) => return Ok(NextLookup::default()),
        Err(e) => return Err(e),
    };

    let twins = moss_catalog::twins_on(db, episode_id).await?;
    let mut skipped = Vec::new();
    let mut episodes = store.list_episodes_on(db, &episode.season_id).await?;
    episodes.retain(|e| !twins.contains(&e.id));
    if let Some(next) = next_in_season(&episodes, episode.number, season.number, &mut skipped) {
        return Ok(found(next, skipped));
    }

    for candidate in store.list_seasons_on(db, &episode.series_id).await? {
        if candidate.number <= season.number {
            continue;
        }
        let mut episodes = store.list_episodes_on(db, &candidate.id).await?;
        episodes.retain(|e| !twins.contains(&e.id));
        if let Some(next) = next_in_season(&episodes, -1, candidate.number, &mut skipped) {
            return Ok(found(next, skipped));
        }
    }
    skipped.truncate(1);
    Ok(NextLookup {
        next: None,
        skipped,
    })
}

fn found(mut next: NextEpisode, skipped: Vec<SkippedEpisode>) -> NextLookup {
    next.skipped = skipped.clone();
    NextLookup {
        next: Some(next),
        skipped,
    }
}

/// Returns the lowest-numbered episode with a file above `after` in
/// `episodes`, which is ordered by number. `after < 0` means "the first
/// episode". Episodes without a file that it passes are added to `skipped`.
fn next_in_season(
    episodes: &[moss_catalog::Episode],
    after: i64,
    season_number: i64,
    skipped: &mut Vec<SkippedEpisode>,
) -> Option<NextEpisode> {
    for episode in episodes {
        if episode.number <= after {
            continue;
        }
        if !episode.has_file {
            skipped.push(SkippedEpisode {
                id: episode.id.clone(),
                season_number,
                number: episode.number,
                title: episode.title.clone(),
            });
            continue;
        }
        return Some(NextEpisode {
            id: episode.id.clone(),
            series_id: episode.series_id.clone(),
            season_id: episode.season_id.clone(),
            season_number,
            number: episode.number,
            title: episode.title.clone(),
            skipped: Vec::new(),
        });
    }
    None
}
