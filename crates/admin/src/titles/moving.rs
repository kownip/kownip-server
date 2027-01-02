//! Moving a title to another folder or library (`docs/title-management.md`,
//! "Moving a path"). `PATCH /admin/{series,movies}/{id}/settings` with a new
//! `path` or `library_id` checks the move here and starts a `title-move`
//! job (202); the job does the disk work.
//!
//! The rules (also in `api/openapi.yaml`):
//!
//! - The target library has the title's kind (movies or shows). The target
//!   folder is a plain path strictly inside its root (not empty, no `.` or
//!   `..` part, no symbolic link leading out). In the same library, neither
//!   folder may hold the other.
//! - Refused with 409 `library_busy` while either library has a scan,
//!   metadata refresh or another move queued, running or paused; with 403
//!   `files_not_writable` when either root is read-only; with 409
//!   `folder_taken` when the target folder exists, is not empty, and is not
//!   only this title's (a retry after a failed move is allowed).
//! - The job moves one video file at a time with the mover renaming uses
//!   (`admin/naming/plan.rs`): on disk first, then the row's `library_id`
//!   and `rel_path` in one transaction. A row that cannot follow puts the
//!   file back. Across file systems a file is copied, then deleted. The
//!   first failure stops the job, so every row matches the disk: moved files
//!   point to the new place, the rest to the old one, and the same change
//!   sent again finishes the move.
//! - Sidecars named after a video (`Movie.en.srt`) move with it. When the
//!   old folder is the title's alone (no other title's file, no video the
//!   scan does not know, no symbolic link on the way), everything else in it
//!   (images, `.nfo`, extras) follows once every video moved. Emptied
//!   folders are removed, as renaming does.
//! - Each moved video writes `file_moved` history and drops vod's cache
//!   entry for it. The title row joins the new library only when every file
//!   moved.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};

use super::store::{title_folder, Kind, Settings};
use super::{normal_path, Handler, PatchBody};
use crate::jobsapi::StartedJson;
use crate::naming::plan;
use moss_catalog::history::{self, Place};
use moss_catalog::libraries::{can_delete_files, Busy, Invalidator};
use moss_catalog::{Store as Catalog, KIND_MOVIES, KIND_SHOWS};
use moss_jobs::tasks::{
    self, Job, JobSpec, JobState, NewTask, Priority, Scheduler, Store as TaskStore, TaskFailure,
};
use moss_platform::api::{self, Expected, Failure, Got, Invalid};
use moss_release::naming::folder::plain_folder;

/// The scheduler job kind of a title move; its key is `series:<id>` or
/// `movie:<id>`.
pub const JOB_KIND: &str = "title-move";
/// The one task of a title move job.
pub const KIND_RUN: &str = moss_scan::KIND_TITLE_MOVE;

/// Which kind of title moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MoveKind {
    /// A series and every episode file.
    Series,
    /// A film.
    Movie,
}

impl MoveKind {
    fn series(self) -> bool {
        self == MoveKind::Series
    }

    fn key(self) -> &'static str {
        match self {
            MoveKind::Series => "series",
            MoveKind::Movie => "movie",
        }
    }
}

impl From<Kind> for MoveKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Series => MoveKind::Series,
            Kind::Movie => MoveKind::Movie,
        }
    }
}

/// A checked move: the job's params and its task's payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MovePlan {
    /// The title's kind.
    pub kind: MoveKind,
    /// The title id.
    pub id: String,
    /// The library the title is in.
    pub from_library_id: String,
    /// The library it moves to (may be the same).
    pub to_library_id: String,
    /// The title folder now; `None` when it has no live file.
    pub from_path: Option<String>,
    /// The folder it moves to; `None` when it has no live file.
    pub to_path: Option<String>,
}

/// What happened to one video file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileOutcome {
    /// The file id.
    pub file_id: String,
    /// The old path, relative to the old library root.
    pub from: String,
    /// The new path, relative to the new library root.
    pub to: String,
    /// `moved`, `unchanged` (already in place, from an earlier move),
    /// `failed`, or `not_moved` (left alone after an earlier failure).
    pub result: &'static str,
    /// Why it failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The job's result and progress (`TitleMoveJobResult`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MoveResult {
    /// `series` or `movie`.
    pub kind: &'static str,
    /// The title id.
    pub title_id: String,
    /// The old library.
    pub from_library_id: String,
    /// The new library.
    pub to_library_id: String,
    /// The old title folder.
    pub from_path: Option<String>,
    /// The new title folder.
    pub to_path: Option<String>,
    /// The title's live video files.
    pub total: usize,
    /// Files moved by this job.
    pub moved: usize,
    /// Files already in place.
    pub unchanged: usize,
    /// Files that could not move (at most one: the job stops there).
    pub failed: usize,
    /// Other files that moved with the videos (sidecars, images, extras).
    pub sidecars_moved: usize,
    /// Whether the old folder was emptied and removed.
    pub folder_removed: bool,
    /// One entry per video file, in path order.
    pub files: Vec<FileOutcome>,
}

/// Does title moves: the disk work, the rows, history and vod.
pub struct Mover {
    catalog: Arc<Catalog>,
    invalidator: Option<Arc<dyn Invalidator>>,
}

/// Why a move job failed; the result says how far it got.
#[derive(Debug)]
pub struct MoveFailed {
    /// What the job did before it stopped.
    pub result: Box<MoveResult>,
    /// Why it stopped.
    pub message: String,
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if name.is_empty() {
        dir.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// `rel` without the leading `folder/`; `None` when it is not below it.
fn below<'a>(rel: &'a str, folder: &str) -> Option<&'a str> {
    if folder.is_empty() {
        return Some(rel);
    }
    rel.strip_prefix(folder)
        .and_then(|rest| rest.strip_prefix('/'))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

impl Mover {
    /// A mover over `catalog`; `invalidator` drops vod's cache for each
    /// moved file.
    pub fn new(catalog: Arc<Catalog>, invalidator: Option<Arc<dyn Invalidator>>) -> Mover {
        Mover {
            catalog,
            invalidator,
        }
    }

    /// Does `plan`. `progress` sees the result after each file.
    pub async fn run(
        &self,
        plan: &MovePlan,
        progress: &(dyn Fn(&MoveResult) + Send + Sync),
    ) -> Result<MoveResult, MoveFailed> {
        let mut result = MoveResult {
            kind: plan.kind.key(),
            title_id: plan.id.clone(),
            from_library_id: plan.from_library_id.clone(),
            to_library_id: plan.to_library_id.clone(),
            from_path: plan.from_path.clone(),
            to_path: plan.to_path.clone(),
            ..MoveResult::default()
        };
        macro_rules! fail {
            ($result:expr, $($msg:tt)*) => {
                return Err(MoveFailed { result: Box::new($result), message: format!($($msg)*) })
            };
        }
        let from_lib = match self.catalog.get_library(&plan.from_library_id).await {
            Ok(l) => l,
            Err(e) => fail!(result, "title move: the old library: {e}"),
        };
        let to_lib = match self.catalog.get_library(&plan.to_library_id).await {
            Ok(l) => l,
            Err(e) => fail!(result, "title move: the new library: {e}"),
        };
        let owned = match self
            .catalog
            .title_live_files(plan.kind.series(), &plan.id)
            .await
        {
            Ok(o) => o,
            Err(e) => fail!(result, "title move: the title's files: {e}"),
        };
        let from_root = PathBuf::from(&from_lib.root_path);
        let to_root = PathBuf::from(&to_lib.root_path);
        result.total = owned.files.len();

        // Where each file goes. A file that is in neither folder stops the
        // job before anything moves.
        let mut work: Vec<(String, String, String)> = Vec::new(); // id, from, to
        let library_of = self.file_libraries(&owned.files).await;
        for file in &owned.files {
            let library = library_of
                .iter()
                .find(|(id, _)| id == &file.id)
                .map(|(_, l)| l.as_str())
                .unwrap_or("");
            let (Some(from_path), Some(to_path)) = (&plan.from_path, &plan.to_path) else {
                fail!(
                    result,
                    "title move: the title has files, but no folder was given"
                );
            };
            if library == plan.to_library_id && below(&file.rel_path, to_path).is_some() {
                result.unchanged += 1;
                result.files.push(FileOutcome {
                    file_id: file.id.clone(),
                    from: file.rel_path.clone(),
                    to: file.rel_path.clone(),
                    result: "unchanged",
                    error: None,
                });
                continue;
            }
            match below(&file.rel_path, from_path) {
                Some(rest) if library == plan.from_library_id => {
                    work.push((file.id.clone(), file.rel_path.clone(), join(to_path, rest)));
                }
                _ => fail!(
                    result,
                    "title move: {} is not in the title's folder; nothing was moved",
                    file.rel_path
                ),
            }
        }

        // Whether the rest of the old folder follows the videos: decided
        // before anything moves, while the title's videos are still there.
        let sweep = match &plan.from_path {
            Some(folder) if plain_folder(folder) => self.sweepable(&from_lib, folder, &owned).await,
            _ => false,
        };

        for (i, (id, from, to)) in work.iter().enumerate() {
            match self
                .move_one(plan, &from_root, &to_root, id, from, to)
                .await
            {
                Ok(extras) => {
                    result.moved += 1;
                    result.sidecars_moved += extras;
                    result.files.push(FileOutcome {
                        file_id: id.clone(),
                        from: from.clone(),
                        to: to.clone(),
                        result: "moved",
                        error: None,
                    });
                    progress(&result);
                }
                Err(error) => {
                    result.failed += 1;
                    result.files.push(FileOutcome {
                        file_id: id.clone(),
                        from: from.clone(),
                        to: to.clone(),
                        result: "failed",
                        error: Some(error.clone()),
                    });
                    for (id, from, to) in &work[i + 1..] {
                        result.files.push(FileOutcome {
                            file_id: id.clone(),
                            from: from.clone(),
                            to: to.clone(),
                            result: "not_moved",
                            error: None,
                        });
                    }
                    self.prune(&from_root, &work[..i]).await;
                    tracing::warn!(
                        kind = plan.kind.key(),
                        id = %plan.id,
                        file = %from,
                        error = %error,
                        moved = result.moved,
                        "titles: a move stopped; moved files point to the new folder, the rest to the old"
                    );
                    fail!(result, "title move: {from}: {error}");
                }
            }
        }

        if sweep {
            if let (Some(from_path), Some(to_path)) = (&plan.from_path, &plan.to_path) {
                let (fr, tr, fp, tp) = (
                    from_root.clone(),
                    to_root.clone(),
                    from_path.clone(),
                    to_path.clone(),
                );
                let swept = blocking(move || {
                    let mut moved = 0;
                    move_rest(&fr, &fp, &tr, &tp, &mut moved);
                    moved
                })
                .await
                .unwrap_or(0);
                result.sidecars_moved += swept;
            }
        }
        self.prune(&from_root, &work).await;
        if let Some(from_path) = plan.from_path.as_ref().filter(|p| plain_folder(p)) {
            let gone = !from_root.join(from_path).exists();
            result.folder_removed = gone && !work.is_empty();
        }
        if plan.from_library_id != plan.to_library_id {
            if let Err(e) = self
                .catalog
                .set_title_library(plan.kind.series(), &plan.id, &plan.to_library_id)
                .await
            {
                fail!(
                    result,
                    "title move: every file moved, but the title row did not: {e}"
                );
            }
        }
        progress(&result);
        tracing::info!(
            kind = plan.kind.key(),
            id = %plan.id,
            from_library = %plan.from_library_id,
            to_library = %plan.to_library_id,
            from = ?plan.from_path,
            to = ?plan.to_path,
            moved = result.moved,
            sidecars = result.sidecars_moved,
            "titles: title moved"
        );
        Ok(result)
    }

    /// The library of each of `files`.
    async fn file_libraries(&self, files: &[moss_catalog::TitleFile]) -> Vec<(String, String)> {
        let mut out = Vec::with_capacity(files.len());
        for file in files {
            if let Ok(row) = self.catalog.get_video_file(&file.id).await {
                out.push((file.id.clone(), row.library_id));
            }
        }
        out
    }

    /// Whether everything in `folder` of `library` can follow the title: no
    /// other title has a live file there, the scan knows every video in it,
    /// and its real path is the root plus the folder.
    async fn sweepable(
        &self,
        library: &moss_catalog::Library,
        folder: &str,
        owned: &moss_catalog::TitleFiles,
    ) -> bool {
        let Ok(under) = self.catalog.live_files_under(&library.id, folder).await else {
            return false;
        };
        if !under
            .iter()
            .all(|id| owned.files.iter().any(|f| &f.id == id))
        {
            return false;
        }
        let rels: Vec<String> = owned.files.iter().map(|f| f.rel_path.clone()).collect();
        let (root, folder) = (library.root_path.clone(), folder.to_string());
        blocking(move || {
            let Ok(real_root) = std::fs::canonicalize(&root) else {
                return false;
            };
            let path = real_root.join(&folder);
            match std::fs::canonicalize(&path) {
                Ok(real) if real == path && real.is_dir() => {
                    matches!(
                        moss_catalog::title_remove::foreign_video(&real_root, &real, &rels),
                        Ok(false)
                    )
                }
                _ => false,
            }
        })
        .await
        .unwrap_or(false)
    }

    /// Moves one video and its row; puts the file back when the row cannot
    /// follow. Answers how many sidecars moved with it.
    async fn move_one(
        &self,
        plan: &MovePlan,
        from_root: &Path,
        to_root: &Path,
        id: &str,
        from: &str,
        to: &str,
    ) -> Result<usize, String> {
        let (fr, tr, f, t) = (
            from_root.to_path_buf(),
            to_root.to_path_buf(),
            from.to_string(),
            to.to_string(),
        );
        let extras = blocking(move || {
            let extras = plan::extras_of(&fr, &f, &t);
            plan::move_between(&fr, &f, &tr, &t).map(|()| extras)
        })
        .await?
        .map_err(|e| e.to_string())?;
        let saved = self
            .catalog
            .move_video_file(id, &plan.from_library_id, from, &plan.to_library_id, to)
            .await;
        if !matches!(saved, Ok(true)) {
            let (fr, tr, f, t) = (
                from_root.to_path_buf(),
                to_root.to_path_buf(),
                from.to_string(),
                to.to_string(),
            );
            let back = blocking(move || plan::move_between(&tr, &t, &fr, &f)).await;
            if !matches!(back, Ok(Ok(()))) {
                tracing::error!(
                    file = id,
                    from,
                    to,
                    "titles: a moved file's row did not follow and the file could not go back"
                );
            }
            return Err(match saved {
                Err(e) => e.to_string(),
                _ => "the file's record changed".to_string(),
            });
        }
        history::file_moved(
            self.catalog.db(),
            id,
            Place {
                library_id: &plan.from_library_id,
                path: from,
            },
            Place {
                library_id: &plan.to_library_id,
                path: to,
            },
        )
        .await;
        if let Some(invalidator) = &self.invalidator {
            invalidator.invalidate(id).await;
        }
        let (fr, tr) = (from_root.to_path_buf(), to_root.to_path_buf());
        blocking(move || {
            let mut moved = 0;
            for extra in &extras {
                match plan::move_between(&fr, &extra.from, &tr, &extra.to) {
                    Ok(()) => moved += 1,
                    Err(e) => {
                        tracing::warn!(from = %extra.from, to = %extra.to, error = %e, "titles: move a sidecar")
                    }
                }
            }
            moved
        })
        .await
    }

    /// Removes the folders the moved files left empty.
    async fn prune(&self, root: &Path, moved: &[(String, String, String)]) {
        let root = root.to_path_buf();
        let rels: Vec<String> = moved.iter().map(|(_, from, _)| from.clone()).collect();
        let _ = blocking(move || {
            for rel in &rels {
                prune_up(&root, rel);
            }
        })
        .await;
    }
}

/// Removes `rel`'s folder and the folders above it while each is empty. A
/// folder already gone (the sweep took it) does not stop the walk.
fn prune_up(root: &Path, rel: &str) {
    let mut dir = rel;
    while let Some((parent, _)) = dir.rsplit_once('/') {
        dir = parent;
        match std::fs::remove_dir(root.join(dir)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => break,
        }
    }
}

/// Moves everything left in `from_dir` below `from_root` into `to_dir`
/// below `to_root`, merging into folders that exist. A name already taken
/// at the new place stays where it is. Emptied folders go.
fn move_rest(from_root: &Path, from_dir: &str, to_root: &Path, to_dir: &str, moved: &mut usize) {
    let Ok(entries) = std::fs::read_dir(from_root.join(from_dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let (from, to) = (join(from_dir, &name), join(to_dir, &name));
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            move_rest(from_root, &from, to_root, &to, moved);
            let _ = std::fs::remove_dir(from_root.join(&from));
            continue;
        }
        match plan::move_between(from_root, &from, to_root, &to) {
            Ok(()) => *moved += 1,
            Err(e) => {
                tracing::warn!(from = %from, to = %to, error = %e, "titles: move a file in the title folder")
            }
        }
    }
}

// --- checking a move (the route) -------------------------------------------

/// Whether an active title move touches `library_id`. A store failure counts
/// as busy.
pub async fn library_moving(tasks: &TaskStore, library_id: &str) -> bool {
    let Ok(jobs) = tasks
        .list_jobs(&[JobState::Queued, JobState::Running, JobState::Paused])
        .await
    else {
        return true;
    };
    jobs.iter().filter(|j| j.kind == JOB_KIND).any(|j| {
        j.params
            .as_ref()
            .and_then(|p| serde_json::from_value::<MovePlan>(p.clone()).ok())
            .is_some_and(|p| p.from_library_id == library_id || p.to_library_id == library_id)
    })
}

fn invalid(field: &'static str, got: Got, message: impl Into<String>) -> Failure {
    Invalid::new(field, Expected::String, got)
        .error(moss_acquisition::codes::INVALID_REQUEST, message)
        .into()
}

impl Handler {
    /// Checks the move a settings change asks for. `None` when the folder
    /// and library stay. Every refusal comes before anything changes.
    pub(super) async fn check_move(
        &self,
        kind: Kind,
        body: &PatchBody,
        current: &Settings,
    ) -> Result<Option<MovePlan>, Failure> {
        let to_library_id = body
            .library_id
            .as_deref()
            .map(str::trim)
            .unwrap_or(&current.library_id)
            .to_string();
        let files = self
            .store
            .files(kind, &current.id)
            .await
            .map_err(Failure::internal)?;
        let series = kind == Kind::Series;
        let all: Vec<String> = files.iter().map(|f| f.rel_path.clone()).collect();
        let to_path: Option<String> = match &body.path {
            None => current.path.clone().or_else(|| title_folder(&all, series)),
            Some(None) => None,
            Some(Some(p)) => Some(normal_path(p)),
        };
        if to_library_id == current.library_id && to_path == current.path {
            return Ok(None);
        }
        // The folder the files still to move are in. After a move that
        // stopped part way, the files already in place do not count.
        let pending: Vec<String> = files
            .iter()
            .filter(|f| f.library_id == current.library_id)
            .filter(|f| {
                !(f.library_id == to_library_id
                    && to_path
                        .as_deref()
                        .is_some_and(|t| below(&f.rel_path, t).is_some()))
            })
            .map(|f| f.rel_path.clone())
            .collect();
        let from_path = if pending.is_empty() {
            current.path.clone()
        } else {
            title_folder(&pending, series)
        };
        let (Some(catalog), Some(sched)) = (&self.catalog, &self.mover) else {
            return Err(api::Error::new(
                api::codes::NOT_IMPLEMENTED,
                "moving titles is not configured on this server",
            )
            .into());
        };
        if to_library_id.is_empty() {
            return Err(invalid(
                "library_id",
                Got::Missing,
                "library_id is a library id",
            ));
        }
        let to_lib = match catalog.get_library(&to_library_id).await {
            Ok(l) => l,
            Err(moss_catalog::Error::NotFound) => {
                return Err(invalid(
                    "library_id",
                    Got::Unknown,
                    "no library has that id",
                ))
            }
            Err(e) => return Err(Failure::internal(e)),
        };
        let want = match kind {
            Kind::Series => KIND_SHOWS,
            Kind::Movie => KIND_MOVIES,
        };
        if to_lib.kind != want {
            return Err(invalid(
                "library_id",
                Got::Invalid,
                format!(
                    "a {} can only move to a {want} library; that library holds {}",
                    kind.resource(),
                    to_lib.kind
                ),
            ));
        }
        let from_lib = catalog
            .get_library(&current.library_id)
            .await
            .map_err(Failure::internal)?;
        let has_files = !files.is_empty();
        match (&to_path, has_files) {
            (Some(_), false) => {
                return Err(invalid(
                    "path",
                    Got::Invalid,
                    "the title has no files, so it has no folder to move; leave path out",
                ))
            }
            (None, true) => return Err(invalid(
                "path",
                Got::Missing,
                "path is a folder inside the library; it cannot be null while the title has files",
            )),
            _ => {}
        }
        if let Some(path) = &to_path {
            if !plain_folder(path) {
                return Err(invalid(
                    "path",
                    Got::Invalid,
                    "path must be a folder strictly inside the library: not empty, no . or .. parts",
                ));
            }
            if to_library_id == current.library_id {
                let from = from_path.as_deref().unwrap_or("");
                if !from.is_empty() && (below(path, from).is_some() || below(from, path).is_some())
                {
                    return Err(invalid(
                        "path",
                        Got::Invalid,
                        "the new folder cannot be inside the old one, or hold it",
                    ));
                }
            }
        }
        for library in [&current.library_id, &to_library_id] {
            let busy = match &self.busy {
                Some(b) => b.busy(library).await,
                None => false,
            };
            if busy || library_moving(sched.store(), library).await {
                return Err(api::conflict(
                    moss_catalog::codes::LIBRARY_BUSY,
                    "a scan, metadata refresh or another move holds the library; try again when it ends",
                )
                .into());
            }
        }
        if has_files
            && (!can_delete_files(&from_lib.root_path) || !can_delete_files(&to_lib.root_path))
        {
            return Err(api::error(
                moss_catalog::codes::FILES_NOT_WRITABLE,
                "the server cannot write to a library folder, so it cannot move the title's files",
            )
            .into());
        }
        if let Some(path) = &to_path {
            self.check_target(catalog, kind, &current.id, &to_lib, path)
                .await?;
        }
        Ok(Some(MovePlan {
            kind: kind.into(),
            id: current.id.clone(),
            from_library_id: current.library_id.clone(),
            to_library_id,
            from_path,
            to_path,
        }))
    }

    /// Refuses a target folder that leads out of the root, or that exists
    /// with something in it that is not this title's.
    async fn check_target(
        &self,
        catalog: &Catalog,
        kind: Kind,
        id: &str,
        library: &moss_catalog::Library,
        folder: &str,
    ) -> Result<(), Failure> {
        let owned = catalog
            .title_live_files(kind == Kind::Series, id)
            .await
            .map_err(Failure::internal)?;
        let under = catalog
            .live_files_under(&library.id, folder)
            .await
            .map_err(Failure::internal)?;
        let ours =
            !under.is_empty() && under.iter().all(|f| owned.files.iter().any(|o| &o.id == f));
        let (root, rel) = (library.root_path.clone(), folder.to_string());
        let rels: Vec<String> = owned.files.iter().map(|f| f.rel_path.clone()).collect();
        enum Disk {
            Free,
            Outside,
            Taken,
        }
        let disk = blocking(move || {
            let Ok(real_root) = std::fs::canonicalize(&root) else {
                return Disk::Outside;
            };
            // The deepest part of the folder that exists must resolve inside
            // the root.
            let mut probe = real_root.join(&rel);
            while !probe.exists() {
                match probe.parent() {
                    Some(parent) => probe = parent.to_path_buf(),
                    None => return Disk::Outside,
                }
            }
            match std::fs::canonicalize(&probe) {
                Ok(real) if real.starts_with(&real_root) => {}
                _ => return Disk::Outside,
            }
            let target = real_root.join(&rel);
            let Ok(mut entries) = std::fs::read_dir(&target) else {
                return if target.exists() {
                    Disk::Taken
                } else {
                    Disk::Free
                };
            };
            if entries.next().is_none() {
                return Disk::Free;
            }
            if !ours {
                return Disk::Taken;
            }
            match moss_catalog::title_remove::foreign_video(&real_root, &target, &rels) {
                Ok(false) => Disk::Free,
                _ => Disk::Taken,
            }
        })
        .await
        .map_err(|e| Failure::internal(MoveCheck(e)))?;
        match disk {
            Disk::Free => Ok(()),
            Disk::Outside => Err(invalid(
                "path",
                Got::Invalid,
                "the new folder leads out of the library folder",
            )),
            Disk::Taken => Err(api::conflict(
                moss_acquisition::codes::FOLDER_TAKEN,
                "the new folder already holds files that are not this title's",
            )
            .with_details(serde_json::json!({ "path": folder }))
            .into()),
        }
    }

    /// Starts the move job and answers 202 with it.
    pub(super) async fn start_move(
        &self,
        plan: &MovePlan,
        created_by: &str,
    ) -> Result<Response, Failure> {
        let Some(sched) = &self.mover else {
            return Err(api::Error::new(
                api::codes::NOT_IMPLEMENTED,
                "moving titles is not configured on this server",
            )
            .into());
        };
        let kind = match plan.kind {
            MoveKind::Series => Kind::Series,
            MoveKind::Movie => Kind::Movie,
        };
        let subject = self
            .store
            .subject(kind, &plan.id)
            .await
            .map_err(Failure::internal)?;
        let (job, promoted) = start(sched, plan, &subject, created_by)
            .await
            .map_err(Failure::internal)?;
        let job = crate::jobsapi::Handler::new(Arc::clone(sched))
            .job(&job)
            .await?;
        let location = format!("/api/v1/jobs/{}", job.id);
        let mut response = api::write_json(StatusCode::ACCEPTED, &StartedJson { job, promoted });
        if let Ok(value) = http::HeaderValue::from_str(&location) {
            response.headers_mut().insert(http::header::LOCATION, value);
        }
        Ok(response)
    }

    /// Refuses moves while `busy` says a library is scanned or refreshed.
    pub fn with_busy(mut self, busy: Option<Arc<dyn Busy>>) -> Handler {
        self.busy = busy;
        self
    }

    /// Starts move jobs on `scheduler` (registered with [`register`]).
    /// Without it a move answers 501.
    pub fn with_moves(mut self, scheduler: Option<Arc<Scheduler>>) -> Handler {
        self.mover = scheduler;
        self
    }
}

#[derive(Debug, thiserror::Error)]
#[error("title move check: {0}")]
struct MoveCheck(String);

/// Starts the move job for `plan`; `subject` is the title in words
/// ([`super::store::Store::subject`]).
pub async fn start(
    sched: &Arc<Scheduler>,
    plan: &MovePlan,
    subject: &str,
    created_by: &str,
) -> tasks::Result<(Job, bool)> {
    let key = format!("{}:{}", plan.kind.key(), plan.id);
    let payload = serde_json::to_value(plan).expect("a plan is JSON");
    sched
        .start_job(
            &JobSpec {
                kind: JOB_KIND.to_string(),
                key: key.clone(),
                subject: Some(subject.to_string()),
                priority: Priority::Requested,
                created_by: created_by.to_string(),
                params: Some(payload.clone()),
            },
            vec![NewTask {
                payload: Some(payload),
                ..NewTask::new(KIND_RUN, &key)
            }],
        )
        .await
}

/// Adds the [`KIND_RUN`] kind to `scheduler`. One attempt: a retry is the
/// administrator's (the same change sent again). The move runs in its own
/// task, so a canceled job never stops between a file and its row.
pub fn register(scheduler: &Arc<Scheduler>, mover: Arc<Mover>) -> tasks::Result<()> {
    scheduler.register(tasks::Kind {
        max_attempts: 1,
        ..tasks::Kind::new(KIND_RUN, move |task, rt| {
            let mover = Arc::clone(&mover);
            Box::pin(async move {
                let plan: MovePlan = task
                    .payload
                    .clone()
                    .and_then(|p| serde_json::from_value(p).ok())
                    .ok_or_else(|| TaskFailure::plain("title move: the task has no plan"))?;
                let report = {
                    let rt = rt.clone();
                    move |r: &MoveResult| rt.report(tasks::to_raw(r))
                };
                let outcome = tokio::spawn(async move { mover.run(&plan, &report).await })
                    .await
                    .map_err(|e| TaskFailure::plain(format!("title move: {e}")))?;
                let (result, error) = match outcome {
                    Ok(result) => (result, None),
                    Err(failed) => (*failed.result, Some(failed.message)),
                };
                rt.report(tasks::to_raw(&result));
                rt.set_result(|_| tasks::to_raw(&result)).await;
                match error {
                    None => Ok(()),
                    Some(message) => Err(TaskFailure::fatal(message)),
                }
            })
        })
    })
}
