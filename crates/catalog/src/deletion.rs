//! What an administrator deletes from a library, for the work that follows it
//! in the same transaction (requests for what was deleted, see
//! `acquisition::requests`), and the file delete that tells it.
//!
//! The deletes that tell a [`DeleteHook`]: a film or a show
//! ([`Store::delete_movie`], [`Store::delete_series`]), a whole library
//! ([`Store::delete_library`]), and files ([`Store::mark_files_deleted`]: the
//! admin file delete, and the files a title delete removed before it stopped).
//! A file the scan finds gone, or one a health check or a removed download
//! source takes away, tells nothing at that time: it can come back. When the
//! purge deletes its row for good ([`Store::purge_removed`]), the hook is told
//! what the title has no file of any more ([`Purge`]).

use std::collections::{BTreeMap, BTreeSet};

use super::episodes_of::later_episodes;
use super::*;
use moss_platform::db::Tx;

/// Who deleted something, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedBy {
    /// The administrator's display name.
    pub name: String,
    /// When, in milliseconds.
    pub at: Timestamp,
}

/// What went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deleted {
    /// A film, with its rows (and its files, when they were deleted too).
    Film {
        /// Its `titles_metadata` row.
        metadata_id: String,
    },
    /// The last live files of a film whose row stays.
    FilmFiles {
        /// Its `titles_metadata` row.
        metadata_id: String,
        /// How many files went.
        files: usize,
    },
    /// A show, with its seasons, episodes and rows.
    Show {
        /// Its `titles_metadata` row.
        metadata_id: String,
    },
    /// The last live files of episodes of a show whose rows stay.
    Episodes {
        /// The show's `titles_metadata` row.
        metadata_id: String,
        /// The episodes left with no live file, as `(season, number)`, in
        /// order.
        episodes: Vec<(u32, u32)>,
        /// The seasons among them left with no live file at all, in order.
        emptied_seasons: Vec<u32>,
    },
    /// A whole library.
    Library {
        /// Its name.
        name: String,
    },
}

/// One delete, as a [`DeleteHook`] sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deletion {
    /// The library it was in.
    pub library_id: String,
    /// What went.
    pub deleted: Deleted,
    /// Who deleted it, and when.
    pub by: DeletedBy,
}

/// What a library has no file of any more, because the files were gone from
/// disk for so long that the purge deleted their rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purge {
    /// The library it was in.
    pub library_id: String,
    /// [`Deleted::FilmFiles`] or [`Deleted::Episodes`]: a film or episodes
    /// left with no file row at all.
    pub gone: Deleted,
    /// When the last of the files was found gone.
    pub removed_at: Timestamp,
    /// When the purge ran.
    pub at: Timestamp,
}

/// Work that follows what leaves a library, in the delete's own transaction,
/// so a crash leaves both or neither.
#[async_trait]
pub trait DeleteHook: Send + Sync {
    /// `deletion` happened in `tx`; the rows are gone (or the files marked
    /// removed) there.
    async fn deleted(&self, tx: &mut Tx, deletion: &Deletion)
        -> std::result::Result<(), db::Error>;

    /// The purge in `tx` deleted the last file rows of what `purge` names.
    async fn purged(&self, tx: &mut Tx, purge: &Purge) -> std::result::Result<(), db::Error>;
}

impl Store {
    /// Tells the hook (when one is set) about `deletion`, in `tx`.
    pub(crate) async fn tell_deleted(&self, tx: &mut Tx, deletion: Deletion) -> Result<()> {
        if let Some(hook) = &self.delete_hook {
            hook.deleted(tx, &deletion).await?;
        }
        Ok(())
    }

    /// Who deletes now: `name`, at the store's clock.
    pub(crate) fn deleted_by(&self, name: &str) -> DeletedBy {
        DeletedBy {
            name: name.to_string(),
            at: Timestamp(self.now()),
        }
    }

    /// Marks the files `ids` removed, in one transaction, after an
    /// administrator (`by`) deleted them: a film or episode left with no live
    /// file is told to the hook (see [`Deleted::FilmFiles`] and
    /// [`Deleted::Episodes`]) in the same transaction. With `unmonitor`, such
    /// a film or episode also stops being monitored there, so nothing
    /// downloads it again. A file already removed, or with no row, is skipped.
    pub async fn mark_files_deleted(
        &self,
        ids: &[String],
        by: &str,
        unmonitor: bool,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let by = self.deleted_by(by);
        let mut tx = self.db.begin().await?;
        let mut owners: BTreeMap<(String, String), usize> = BTreeMap::new();
        for id in ids {
            let row = tx
                .fetch_optional(
                    tx.query(
                        "UPDATE video_files SET removed_at = ? WHERE id = ? AND removed_at IS NULL \
                         RETURNING owner_kind, owner_id",
                    )
                    .bind(by.at.0)
                    .bind(id.clone()),
                )
                .await?;
            let Some(row) = row else { continue };
            *owners
                .entry((row.get("owner_kind")?, row.get("owner_id")?))
                .or_default() += 1;
            for episode in later_episodes(&mut tx, id).await? {
                *owners
                    .entry((OWNER_EPISODE.to_string(), episode))
                    .or_default() += 1;
            }
            self.touch_row_library(&mut tx, tables::LibraryRowTable::VideoFiles, id)
                .await?;
        }
        let mut refs = Vec::with_capacity(owners.len());
        for (kind, id) in owners.keys() {
            if kind == OWNER_EPISODE {
                sync_has_file(&mut tx, id).await?;
            }
            if unmonitor {
                unmonitor_emptied(&mut tx, kind, id).await?;
            }
            refs.push(IndexRef {
                kind: kind.clone(),
                id: id.clone(),
                tree: false,
            });
        }
        self.reindex(&mut tx, &refs).await?;
        for (library_id, deleted) in emptied(&mut tx, &owners).await? {
            let deletion = Deletion {
                library_id,
                deleted,
                by: by.clone(),
            };
            self.tell_deleted(&mut tx, deletion).await?;
        }
        tx.commit().await?;
        self.tree_changed();
        Ok(())
    }
}

/// Stops monitoring the film or episode `id` when it has no live file. For an
/// episode, `has_file` must be in step with the files.
async fn unmonitor_emptied(tx: &mut Tx, owner_kind: &str, id: &str) -> Result<()> {
    let sql = if owner_kind == OWNER_MOVIE {
        "UPDATE movies SET monitored = FALSE WHERE id = ? AND NOT EXISTS (\
         SELECT 1 FROM video_files f WHERE f.owner_kind = 'movie' AND f.owner_id = movies.id \
         AND f.removed_at IS NULL)"
    } else {
        "UPDATE episodes SET monitored = FALSE WHERE id = ? AND has_file = FALSE"
    };
    tx.query(sql).bind(id.to_string()).execute_tx(tx).await?;
    Ok(())
}

/// The emptied episodes of one show, while [`emptied`] collects them.
#[derive(Default)]
struct EmptiedShow {
    library_id: String,
    metadata_id: String,
    episodes: Vec<(u32, u32)>,
    seasons: BTreeSet<u32>,
}

/// The films and episodes among `owners` (with how many of their files went)
/// that have no live file left, each with its library: one per film
/// ([`Deleted::FilmFiles`]), one per show ([`Deleted::Episodes`]). A title
/// with no guide row is left out.
pub(crate) async fn emptied(
    tx: &mut Tx,
    owners: &BTreeMap<(String, String), usize>,
) -> Result<Vec<(String, Deleted)>> {
    let mut out = Vec::new();
    // By series id.
    let mut shows: BTreeMap<String, EmptiedShow> = BTreeMap::new();
    for ((kind, id), files) in owners {
        if kind == OWNER_MOVIE {
            let row = tx
                .fetch_optional(
                    tx.query(
                        "SELECT library_id, metadata_id FROM movies m WHERE id = ? \
                         AND NOT EXISTS (SELECT 1 FROM video_files f WHERE f.owner_kind = ? \
                           AND f.owner_id = m.id AND f.removed_at IS NULL)",
                    )
                    .bind(id.clone())
                    .bind(OWNER_MOVIE),
                )
                .await?;
            let Some(row) = row else { continue };
            let Some(metadata_id) = row
                .get::<Option<String>>("metadata_id")?
                .filter(|m| !m.is_empty())
            else {
                continue;
            };
            out.push((
                row.get("library_id")?,
                Deleted::FilmFiles {
                    metadata_id,
                    files: *files,
                },
            ));
        } else if kind == OWNER_EPISODE {
            // `has_file` was just synced from the live files.
            let row = tx
                .fetch_optional(
                    tx.query(
                        "SELECT s.library_id, s.metadata_id, s.id AS series_id, \
                         se.number AS season, e.number FROM episodes e \
                         JOIN seasons se ON se.id = e.season_id \
                         JOIN series s ON s.id = e.series_id \
                         WHERE e.id = ? AND e.has_file = ?",
                    )
                    .bind(id.clone())
                    .bind(false),
                )
                .await?;
            let Some(row) = row else { continue };
            let Some(metadata_id) = row
                .get::<Option<String>>("metadata_id")?
                .filter(|m| !m.is_empty())
            else {
                continue;
            };
            let (Ok(season), Ok(number)) = (
                u32::try_from(row.get::<i64>("season")?),
                u32::try_from(row.get::<i64>("number")?),
            ) else {
                continue;
            };
            let show = shows.entry(row.get("series_id")?).or_default();
            show.library_id = row.get("library_id")?;
            show.metadata_id = metadata_id;
            show.episodes.push((season, number));
            show.seasons.insert(season);
        }
    }
    for (series_id, show) in shows {
        let mut episodes = show.episodes;
        episodes.sort_unstable();
        let mut emptied_seasons = Vec::new();
        for season in show.seasons {
            let row = tx
                .fetch_one(
                    tx.query(
                        "SELECT COUNT(*) AS n FROM episodes e JOIN seasons se ON se.id = e.season_id \
                         WHERE e.series_id = ? AND se.number = ? AND e.has_file = ?",
                    )
                    .bind(series_id.clone())
                    .bind(i64::from(season))
                    .bind(true),
                )
                .await?;
            if row.get::<i64>("n")? == 0 {
                emptied_seasons.push(season);
            }
        }
        out.push((
            show.library_id,
            Deleted::Episodes {
                metadata_id: show.metadata_id,
                episodes,
                emptied_seasons,
            },
        ));
    }
    Ok(out)
}
