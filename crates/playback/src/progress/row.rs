//! The started titles of Continue watching: which saved positions count, in
//! which order. The Jellyfin layer and Watch Party use this row; the endpoint's
//! ([`super::Service::shelf`]) also has the next episodes.

use super::http::OwnerLibraries;
use super::items::{Items, Summary};
use super::thresholds::Thresholds;
use super::{Entry, KIND_EPISODE, KIND_MOVIE};
use crate::NextLookup;
use moss_platform::identity;

/// How many saved positions or titles a row reads: they can be hidden or
/// grouped by series after the query, so it reads further than its limit.
pub const MAX_CONTINUE_SCAN: i64 = 500;

/// One item of the row.
pub struct RowItem {
    pub entry: Entry,
    pub summary: Summary,
    /// The episode after it (episodes only).
    pub next: NextLookup,
}

/// Which libraries the user may see, and where each item lives (`None`:
/// everywhere).
pub struct Viewer<'a> {
    pub visible: &'a identity::LibraryFilter,
    pub owners: Option<&'a dyn OwnerLibraries>,
}

/// The library of an item could not be read.
#[derive(Debug, thiserror::Error)]
#[error("library of {kind} {id}: {source}")]
pub struct LibraryError {
    pub kind: String,
    pub id: String,
    pub source: moss_catalog::Error,
}

/// Whether an item of `kind` is in a library `visible` allows; a missing
/// item is not.
pub async fn can_see(
    owners: Option<&dyn OwnerLibraries>,
    visible: &identity::LibraryFilter,
    kind: &str,
    id: &str,
) -> Result<bool, LibraryError> {
    let Some(owners) = owners else {
        return Ok(true);
    };
    match owners.owner_library_id(kind, id).await {
        Ok(library_id) => Ok(visible(&library_id)),
        Err(moss_catalog::Error::NotFound) => Ok(false),
        Err(source) => Err(LibraryError {
            kind: kind.to_string(),
            id: id.to_string(),
            source,
        }),
    }
}

/// Whether the row can show `entry`: not finished, and far enough in.
pub fn listed(entry: &Entry, thresholds: &Thresholds) -> bool {
    let far_enough = if entry.replay {
        thresholds.replayed(entry.position_ms, entry.duration_ms)
    } else {
        thresholds.resumable(entry.position_ms, entry.duration_ms)
    };
    !entry.finished() && entry.position_ms > 0 && far_enough
}

/// The first `limit` items of the row from `entries` (newest first, as
/// [`super::Store::list_continue`] returns them): movies and episodes with a
/// resumable position and a live file that the viewer may see, one episode per
/// series. An item without a file keeps its position, so it comes back with its
/// file. `removed`: the movies and series that the user took off the row.
pub async fn continue_row(
    entries: Vec<Entry>,
    removed: &std::collections::HashSet<String>,
    items: &dyn Items,
    thresholds: &Thresholds,
    limit: usize,
    viewer: Option<Viewer<'_>>,
) -> Result<Vec<RowItem>, LibraryError> {
    let mut row = Vec::with_capacity(limit);
    let mut seen_series = std::collections::HashSet::new();
    for entry in entries {
        if row.len() == limit {
            break;
        }
        if entry.owner_kind != KIND_MOVIE && entry.owner_kind != KIND_EPISODE {
            continue;
        }
        if !listed(&entry, thresholds) {
            continue;
        }
        if let Some(viewer) = &viewer {
            if !can_see(
                viewer.owners,
                viewer.visible,
                &entry.owner_kind,
                &entry.owner_id,
            )
            .await?
            {
                continue;
            }
        }
        match items.has_file(&entry.owner_kind, &entry.owner_id).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                tracing::warn!(item_id = %entry.owner_id, owner_kind = %entry.owner_kind, error = %e, "progress: continue-watching: look for a file");
                continue;
            }
        }
        let summary = match items.summary(&entry.owner_kind, &entry.owner_id).await {
            Ok(summary) => summary,
            Err(moss_catalog::Error::NotFound) => continue,
            Err(e) => {
                tracing::warn!(item_id = %entry.owner_id, owner_kind = %entry.owner_kind, error = %e, "progress: continue-watching: load item");
                continue;
            }
        };
        let title_id = if entry.owner_kind == KIND_EPISODE {
            &summary.series_id
        } else {
            &entry.owner_id
        };
        if removed.contains(title_id) {
            continue;
        }
        if entry.owner_kind == KIND_EPISODE
            && !summary.series_id.is_empty()
            && !seen_series.insert(summary.series_id.clone())
        {
            continue;
        }
        let next = next_of(items, &entry).await;
        row.push(RowItem {
            entry,
            summary,
            next,
        });
    }
    Ok(row)
}

/// The episode after the one of `entry`. A failed lookup must not hide the
/// episode the user is watching: it stays, with no continuation.
pub(super) async fn next_of(items: &dyn Items, entry: &Entry) -> NextLookup {
    if entry.owner_kind != KIND_EPISODE {
        return NextLookup::default();
    }
    match items.next_episode(&entry.owner_id).await {
        Ok(next) => next,
        Err(e) => {
            tracing::warn!(item_id = %entry.owner_id, error = %e, "progress: continue-watching: next episode");
            NextLookup::default()
        }
    }
}
