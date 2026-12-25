//! Writes watch progress for `/api/v1` and any other client layer, with the
//! rules every writer follows: the item must exist and be in a library the
//! user may see, the file must be one of the item's, and a position at or above
//! the watched threshold marks the item watched.

use std::sync::Arc;

use super::http::OwnerLibraries;
use super::items::Items;
use super::row;
use super::thresholds::{self, Thresholds};
use super::{Entry, SaveOrder, Store, KIND_EPISODE};
use moss_catalog::progress_time::settle;
use moss_platform::identity;
use moss_platform::timestamp::{Duration, Timestamp, MILLISECOND};

/// Writes and checks watch progress. Cheap to clone: it holds only shared
/// handles.
#[derive(Clone)]
pub struct Service {
    pub(super) store: Arc<Store>,
    pub(super) items: Arc<dyn Items>,
    pub(super) access: Option<Arc<dyn identity::Access>>,
    pub(super) owners: Option<Arc<dyn OwnerLibraries>>,
    /// Decides what counts as watched and what resumes. `None` means the
    /// built-in thresholds.
    pub(super) thresholds: Option<Arc<Thresholds>>,
}

/// A position a client saves, as `/api/v1` sends it. Every field is the
/// client's own choice, so a position of 0 is saved as 0.
#[derive(Debug, Clone, Default)]
pub struct Save {
    /// The position, from 0 to `duration_ms`.
    pub position_ms: i64,
    /// The item's duration as the client knows it; positive. The duration of
    /// the item's file replaces it when moss knows that.
    pub duration_ms: i64,
    /// The file played; empty when not known.
    pub file_id: String,
    /// The mark the person sets. Without it the watched threshold can set the
    /// mark and nothing takes it away.
    pub watched: Option<bool>,
    /// Where this save stands among the saves of one player.
    pub order: Option<SaveOrder>,
    /// How long ago the place was watched; not negative.
    pub age_ms: i64,
}

/// A playback report from a client that may know no position, and that may
/// play an item without a moss playback session.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// The position. `None` and 0 keep the saved position: some clients send
    /// 0 when playback stops.
    pub position_ms: Option<i64>,
    /// The item's duration; positive. A position past it counts as the end.
    pub duration_ms: i64,
    /// The file played; empty when not known.
    pub file_id: String,
}

/// Why a progress write or check was refused.
#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    /// The duration is not positive.
    #[error("duration_ms must be positive")]
    InvalidDuration,
    /// The age of the place is negative.
    #[error("age_ms must not be negative")]
    InvalidAge,
    /// The position is negative, or past the duration in a [`Save`].
    #[error("position_ms must be between 0 and duration_ms")]
    InvalidPosition,
    /// The position of a [`Save`] is past the end of the item's file.
    #[error("position_ms is past the end of the file, at {duration_ms} ms")]
    PastTheEnd {
        /// The file's duration.
        duration_ms: i64,
    },
    /// The item does not exist, or the user may not see it.
    #[error("item {0} not found")]
    ItemNotFound(String),
    /// The file is not one of the item's files.
    #[error("file {file_id} not found for item {item_id}")]
    FileNotFound {
        /// The item.
        item_id: String,
        /// The file the client named.
        file_id: String,
    },
    /// The progress store failed.
    #[error(transparent)]
    Store(#[from] super::Error),
    /// The catalog or the access check failed. The text is for the log.
    #[error("{0}")]
    Internal(String),
}

impl Service {
    /// Builds a service over the progress store and the catalog. Without
    /// [`Service::with_access`] every user sees every item.
    pub fn new(store: Arc<Store>, items: Arc<dyn Items>) -> Service {
        Service {
            store,
            items,
            access: None,
            owners: None,
            thresholds: None,
        }
    }

    /// Sets the resume and watched percentages.
    pub fn with_thresholds(mut self, thresholds: Option<Arc<Thresholds>>) -> Service {
        self.thresholds = thresholds;
        self
    }

    /// Hides the items in libraries the user may not see: they are not found.
    pub fn with_access(
        mut self,
        access: Arc<dyn identity::Access>,
        owners: Arc<dyn OwnerLibraries>,
    ) -> Service {
        self.access = Some(access);
        self.owners = Some(owners);
        self
    }

    /// The progress store.
    pub fn store(&self) -> &Arc<Store> {
        &self.store
    }

    /// Whether `position_ms` of `duration_ms` counts as watched.
    pub fn watched(&self, position_ms: i64, duration_ms: i64) -> bool {
        thresholds::or_default(self.thresholds.as_ref()).watched(position_ms, duration_ms)
    }

    /// Saves `save` for `user` on `item_id` and returns what is stored after
    /// it. A save older than the stored one changes nothing.
    pub async fn save(
        &self,
        user: &identity::User,
        item_id: &str,
        save: Save,
    ) -> Result<Entry, ServiceError> {
        if save.duration_ms <= 0 {
            return Err(ServiceError::InvalidDuration);
        }
        if save.position_ms < 0 || save.position_ms > save.duration_ms {
            return Err(ServiceError::InvalidPosition);
        }
        if save.age_ms < 0 {
            return Err(ServiceError::InvalidAge);
        }
        let kind = self.item_kind(user, item_id).await?;
        self.check_file(&kind, item_id, &save.file_id).await?;
        let file = self
            .store
            .file_duration(&kind, item_id, &save.file_id, save.duration_ms)
            .await?;
        let (position_ms, duration_ms) = settle(save.position_ms, save.duration_ms, file)
            .ok_or_else(|| ServiceError::PastTheEnd {
                duration_ms: file.unwrap_or(save.duration_ms),
            })?;
        let watched = save
            .watched
            .unwrap_or_else(|| self.watched(position_ms, duration_ms));
        self.write(
            Entry {
                user_id: user.id.clone(),
                owner_kind: kind,
                owner_id: item_id.to_string(),
                video_file_id: save.file_id,
                position_ms,
                duration_ms,
                watched,
                replay: false,
                updated_at: Timestamp::ZERO,
            },
            save.order.as_ref(),
            Duration(save.age_ms.saturating_mul(MILLISECOND.0)),
            save.watched.is_none(),
        )
        .await
    }

    /// Records a playback report of `user` on `item_id`. It needs no playback
    /// session. A report without a position, or at 0, keeps the saved
    /// progress and writes nothing. Returns what is stored after it; `None`
    /// when nothing is.
    pub async fn report(
        &self,
        user: &identity::User,
        item_id: &str,
        report: Report,
    ) -> Result<Option<Entry>, ServiceError> {
        if report.duration_ms <= 0 {
            return Err(ServiceError::InvalidDuration);
        }
        if report.position_ms.is_some_and(|position| position < 0) {
            return Err(ServiceError::InvalidPosition);
        }
        let kind = self.item_kind(user, item_id).await?;
        self.check_file(&kind, item_id, &report.file_id).await?;
        let Some(position) = report.position_ms.filter(|&position| position > 0) else {
            return match self.store.get(&user.id, &kind, item_id).await {
                Ok(stored) => Ok(Some(stored)),
                Err(super::Error::NotFound) => Ok(None),
                Err(e) => Err(e.into()),
            };
        };
        let file = self
            .store
            .file_duration(&kind, item_id, &report.file_id, report.duration_ms)
            .await?;
        let position = position.min(report.duration_ms);
        let end = file.unwrap_or(report.duration_ms);
        let (position, duration_ms) =
            settle(position, report.duration_ms, file).unwrap_or((end, end));
        let watched = self.watched(position, duration_ms);
        self.write(
            Entry {
                user_id: user.id.clone(),
                owner_kind: kind,
                owner_id: item_id.to_string(),
                video_file_id: report.file_id,
                position_ms: position,
                duration_ms,
                watched,
                replay: false,
                updated_at: Timestamp::ZERO,
            },
            None,
            Duration::ZERO,
            true,
        )
        .await
        .map(Some)
    }

    /// Clears what `user` has stored for `item_id`: the position and the
    /// watched mark. Clearing nothing is not an error.
    pub async fn clear(&self, user: &identity::User, item_id: &str) -> Result<(), ServiceError> {
        let kind = self.item_kind(user, item_id).await?;
        self.store.delete(&user.id, &kind, item_id).await?;
        Ok(())
    }

    /// Whether the user is done with an item: watched, and not in a replay that
    /// Continue Watching shows.
    pub fn done(&self, entry: &Entry) -> bool {
        entry.watched && !row::listed(entry, &thresholds::or_default(self.thresholds.as_ref()))
    }

    /// The first `limit` items of `user`'s Continue Watching row: movies and
    /// episodes with a resumable position in a library the user may see, one
    /// episode per series, newest first.
    pub async fn continue_row(
        &self,
        user: &identity::User,
        limit: usize,
    ) -> Result<Vec<row::RowItem>, ServiceError> {
        let visible = identity::visible(Some(user), self.access.as_deref())
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))?;
        // Entries can be filtered or grouped by series after the query, so
        // read further than limit.
        let entries = self
            .store
            .list_continue(&user.id, row::MAX_CONTINUE_SCAN)
            .await?;
        let thresholds = thresholds::or_default(self.thresholds.as_ref());
        let viewer = self.access.is_some().then_some(row::Viewer {
            visible: &visible,
            owners: self.owners.as_deref(),
        });
        row::continue_row(entries, &*self.items, &thresholds, limit, viewer)
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))
    }

    /// The episodes `user` watches next, at most `limit`: for each series
    /// they played, newest first, the episode Play starts on (see
    /// [`super::series::play_episode`]). A series watched to the end has
    /// none. With `series_id`, only that series, played or not.
    pub async fn next_up(
        &self,
        user: &identity::User,
        series_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>, ServiceError> {
        let internal = |e: &dyn std::fmt::Display| ServiceError::Internal(e.to_string());
        let series_ids = match series_id {
            Some(id) => vec![id.to_string()],
            None => {
                let entries = self
                    .store
                    .list_played(&user.id, KIND_EPISODE, row::MAX_CONTINUE_SCAN)
                    .await?;
                let mut seen = std::collections::HashSet::new();
                let mut ids = Vec::new();
                for entry in entries {
                    let summary = match self.items.summary(KIND_EPISODE, &entry.owner_id).await {
                        Ok(summary) => summary,
                        Err(moss_catalog::Error::NotFound) => continue,
                        Err(e) => return Err(internal(&e)),
                    };
                    if !summary.series_id.is_empty() && seen.insert(summary.series_id.clone()) {
                        ids.push(summary.series_id);
                    }
                }
                ids
            }
        };
        let visible = identity::visible(Some(user), self.access.as_deref())
            .await
            .map_err(|e| internal(&e))?;
        let thresholds = thresholds::or_default(self.thresholds.as_ref());
        let mut out = Vec::new();
        for id in series_ids {
            if out.len() >= limit {
                break;
            }
            if !self
                .can_see(&visible, moss_catalog::OWNER_SERIES, &id)
                .await?
            {
                continue;
            }
            let episode =
                super::series::play_episode(&*self.items, &self.store, &thresholds, &user.id, &id)
                    .await
                    .map_err(ServiceError::Internal)?;
            let Some(episode) = episode else {
                continue;
            };
            // Play falls back to the first episode of a series watched to
            // the end; that is no next episode.
            match self.store.get(&user.id, KIND_EPISODE, &episode).await {
                Ok(entry) if entry.watched => continue,
                Ok(_) | Err(super::Error::NotFound) => {}
                Err(e) => return Err(e.into()),
            }
            out.push(episode);
        }
        Ok(out)
    }

    /// The owner kind of `item_id` ("movie" or "episode"). An unknown item and
    /// one in a library the user may not see are not found.
    pub async fn item_kind(
        &self,
        user: &identity::User,
        item_id: &str,
    ) -> Result<String, ServiceError> {
        let not_found = || ServiceError::ItemNotFound(item_id.to_string());
        let (kind, exists) = self
            .items
            .item_kind(item_id)
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))?;
        if !exists {
            return Err(not_found());
        }
        if self.access.is_none() {
            return Ok(kind);
        }
        let visible = identity::visible(Some(user), self.access.as_deref())
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))?;
        if !self.can_see(&visible, &kind, item_id).await? {
            return Err(not_found());
        }
        Ok(kind)
    }

    /// Whether the item of `kind` is in a library `visible` allows.
    pub(super) async fn can_see(
        &self,
        visible: &identity::LibraryFilter,
        kind: &str,
        id: &str,
    ) -> Result<bool, ServiceError> {
        row::can_see(self.owners.as_deref(), visible, kind, id)
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))
    }

    /// Checks that `file_id`, when set, is one of the item's files.
    async fn check_file(
        &self,
        kind: &str,
        item_id: &str,
        file_id: &str,
    ) -> Result<(), ServiceError> {
        if file_id.is_empty() {
            return Ok(());
        }
        let exists = self
            .items
            .file_exists(kind, item_id, file_id)
            .await
            .map_err(|e| ServiceError::Internal(e.to_string()))?;
        if !exists {
            return Err(ServiceError::FileNotFound {
                item_id: item_id.to_string(),
                file_id: file_id.to_string(),
            });
        }
        Ok(())
    }

    /// Saves `entry`, of a playback or with the mark the person set, and reads
    /// back what is stored.
    async fn write(
        &self,
        entry: Entry,
        order: Option<&SaveOrder>,
        ago: Duration,
        playback: bool,
    ) -> Result<Entry, ServiceError> {
        let (user, kind, id) = (
            entry.user_id.clone(),
            entry.owner_kind.clone(),
            entry.owner_id.clone(),
        );
        if playback {
            self.store.save_playback(entry, order, ago).await?;
        } else {
            self.store.save_mark(entry, order, ago).await?;
        }
        Ok(self.store.get(&user, &kind, &id).await?)
    }
}

#[cfg(test)]
#[path = "service_tests.rs"]
mod service_tests;
