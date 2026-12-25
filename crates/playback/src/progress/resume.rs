//! The playback start endpoint's saved-position lookup. Port of
//! `internal/playback/progress/resume.go`.

use std::sync::Arc;

use async_trait::async_trait;

use super::thresholds::{self, Thresholds};
use super::{Error, Store};

/// Answers the playback start endpoint's saved-position query.
pub struct ResumeLookup {
    store: Arc<Store>,
    thresholds: Option<Arc<Thresholds>>,
}

impl ResumeLookup {
    /// Adapts a store to `start::Progress`.
    pub fn new(store: Arc<Store>) -> ResumeLookup {
        ResumeLookup {
            store,
            thresholds: None,
        }
    }

    /// Sets the resume minimum. `None` means the built-in thresholds.
    pub fn with_thresholds(mut self, thresholds: Option<Arc<Thresholds>>) -> ResumeLookup {
        self.thresholds = thresholds;
        self
    }
}

#[async_trait]
impl crate::start::Progress for ResumeLookup {
    /// Returns the saved position of an item when it exists, has a non-zero
    /// position, was not finished and is past the resume minimum. `owner_kind` is
    /// the owner kind of the item, so movies and episodes with unrelated ids
    /// never collide. Any error is logged and reported as no saved position,
    /// because failing to resume must not block playback.
    async fn resume_position(&self, user_id: &str, owner_kind: &str, item_id: &str) -> (i64, bool) {
        self.resume(
            &mut moss_platform::db::DbRef::Db(self.store.db()),
            user_id,
            owner_kind,
            item_id,
        )
        .await
    }

    async fn resume_position_on(
        &self,
        db: &mut moss_platform::db::DbRef<'_>,
        user_id: &str,
        owner_kind: &str,
        item_id: &str,
    ) -> (i64, bool) {
        self.resume(db, user_id, owner_kind, item_id).await
    }
}

impl ResumeLookup {
    /// [`crate::start::Progress::resume_position`] on `db`.
    async fn resume(
        &self,
        db: &mut moss_platform::db::DbRef<'_>,
        user_id: &str,
        owner_kind: &str,
        item_id: &str,
    ) -> (i64, bool) {
        let entry = match self.store.get_on(db, user_id, owner_kind, item_id).await {
            Ok(entry) => entry,
            Err(Error::NotFound) => return (0, false),
            Err(e) => {
                tracing::warn!(item_id, owner_kind, error = %e, "progress: resume position");
                return (0, false);
            }
        };
        if entry.finished()
            || entry.position_ms <= 0
            || !thresholds::or_default(self.thresholds.as_ref())
                .resumable(entry.position_ms, entry.duration_ms)
        {
            return (0, false);
        }
        (entry.position_ms, true)
    }
}
