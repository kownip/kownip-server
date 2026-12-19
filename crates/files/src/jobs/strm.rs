//! The `.strm` export: one small text file per catalog file, holding the
//! file's per-file URL ([`crate::url_for`]), in a folder another media server
//! (Jellyfin, Emby, Kodi) adds as a library. The folder mirrors the shared
//! tree ([`crate::tree`]) as one access key's user sees it.
//!
//! The `export_strm` job makes the folder match the catalog in one full,
//! idempotent pass: it writes missing and changed files, removes stale
//! `.strm` files and the folders they leave empty, and touches nothing else.
//! A `.kownip-export` file marks the folder as moss's; a folder that holds
//! other files and has no marker is refused. Turning the export off or
//! choosing another folder leaves the old folder as it is.
//!
//! The job runs at start, every [`EVERY`], on "rebuild now", and
//! [`DEBOUNCE`] after a wake: a scan, a title, file or library delete, a
//! rename or move, a key revoke, or an export setting change.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tokio::sync::Notify;

use moss_jobs::schedules::{Registry, RunError, RunStatus};
use moss_jobs::tasks::{self, Job, JobSpec, Kind, NewTask, Priority, Scheduler, TaskFailure};
use moss_jobs::timer::{First, Timer, When};
use moss_platform::changes::Hook;
use moss_platform::config::Resolved;
use moss_platform::db::Db;
use moss_platform::identity;
use moss_platform::paths::{canonical_dir, contains, resolve_dir, LibraryRoots};
use moss_platform::timestamp::HOUR;

use crate::keys::{Credential, Keys};
use crate::tree::Entry;

/// The job kind, its key and its one task kind.
pub const JOB: &str = "export_strm";
/// The task kind.
pub const KIND: &str = JOB;
/// The server timer in `GET /api/v1/admin/schedules`.
pub const SCHEDULE_ID: &str = "export.strm";
/// The full pass that runs whatever the wakes.
pub const EVERY: moss_platform::timestamp::Duration = HOUR;
/// The quiet time after a wake before the job runs.
pub const DEBOUNCE: std::time::Duration = std::time::Duration::from_secs(5);
/// The longest a stream of wakes delays the job, so a long scan cannot hold
/// it off.
pub const DEBOUNCE_MAX: std::time::Duration = std::time::Duration::from_secs(60);
/// The file that marks a folder as a kownip export.
pub const FOLDER_MARKER: &str = ".kownip-export";
/// The extension of the files the export writes.
pub const EXTENSION: &str = ".strm";
/// The prefix of a file being written; it ends in [`EXTENSION`], so one left
/// by a crash is removed as stale by the next pass.
const TEMP_PREFIX: &str = ".kownip-tmp-";

/// `admin.settings.export.strm.enabled`.
pub const ENABLED_KEY: &str = "KOWNIP_EXPORT_STRM_ENABLED";
/// `admin.settings.export.strm.dir`.
pub const DIR_KEY: &str = "KOWNIP_EXPORT_STRM_DIR";
/// `admin.settings.export.strm.key`.
pub const KEY_KEY: &str = "KOWNIP_EXPORT_STRM_KEY";
/// `admin.settings.export.strm.base_url`.
pub const BASE_URL_KEY: &str = "KOWNIP_EXPORT_STRM_BASE_URL";
/// `admin.settings.export.strm.files`.
pub const FILES_KEY: &str = "KOWNIP_EXPORT_STRM_FILES";
/// The server's public URL, the base URL when none is set.
pub const PUBLIC_URL_KEY: &str = "KOWNIP_SERVER_PUBLIC_URL";
/// The prefix every export setting shares.
pub const KEY_PREFIX: &str = "KOWNIP_EXPORT_STRM_";

/// Which files get a `.strm` file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Files {
    /// Only the files moss streams on demand (Usenet, torrents): a media
    /// server can read the files on disk itself.
    #[default]
    OnDemand,
    /// Every file.
    All,
}

impl Files {
    /// The setting's text form; anything but `all` is `on_demand`.
    pub fn parse(text: &str) -> Files {
        if text == "all" {
            Files::All
        } else {
            Files::OnDemand
        }
    }
}

/// The export settings in effect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    /// Whether the export runs.
    pub enabled: bool,
    /// The folder, absolute; empty when unset.
    pub dir: String,
    /// The access key id the URLs are made for.
    pub key: String,
    /// The URL the files point at; empty means the public URL.
    pub base_url: String,
    /// The server's public URL.
    pub public_url: String,
    /// Which files are written.
    pub files: Files,
}

impl Settings {
    /// The settings among `resolved`.
    pub fn of_resolved(resolved: &[Resolved]) -> Settings {
        let mut out = Settings::default();
        for r in resolved {
            out.set(r.key(), r.value.text());
        }
        out
    }

    /// Sets the field of `key` to `value`; other keys are ignored. Returns
    /// whether `key` is one of the export's.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        match key {
            ENABLED_KEY => self.enabled = value == "true",
            DIR_KEY => self.dir = value.to_string(),
            KEY_KEY => self.key = value.to_string(),
            BASE_URL_KEY => self.base_url = value.to_string(),
            FILES_KEY => self.files = Files::parse(value),
            PUBLIC_URL_KEY => self.public_url = value.to_string(),
            _ => return false,
        }
        true
    }

    /// The URL the files point at: the base URL, else the public URL.
    pub fn base(&self) -> Option<&str> {
        [self.base_url.as_str(), self.public_url.as_str()]
            .into_iter()
            .find(|s| !s.is_empty())
    }
}

/// Checks `dir` as the export folder and returns its canonical form (see
/// [`canonical_dir`]): absolute, not inside the data folder, not inside a
/// library root and not holding one. The checks run on the real paths, so a
/// symlink into a library is refused. `roots` are the library roots.
pub fn check_dir(dir: &str, roots: &[String], data_dir: &str) -> Result<String, String> {
    let resolved = canonical_dir(dir)?;
    if !data_dir.is_empty() {
        let data =
            resolve_dir(data_dir).map_err(|e| format!("cannot resolve the data folder: {e}"))?;
        if contains(&data, &resolved) {
            return Err("must not be inside the data folder".to_string());
        }
        if contains(&resolved, &data) {
            return Err("must not contain the data folder".to_string());
        }
    }
    for root in roots {
        let root =
            resolve_dir(root).map_err(|e| format!("cannot resolve library folder {root}: {e}"))?;
        if contains(&root, &resolved) {
            return Err("must not be inside a library folder".to_string());
        }
        if contains(&resolved, &root) {
            return Err("must not contain a library folder".to_string());
        }
    }
    Ok(resolved)
}

/// Refuses a folder the export may not take: something that is not a
/// folder, or a folder that holds files and has no marker. A missing or
/// empty folder is fine. Nothing is changed.
pub fn check_claimable(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot read the folder: {e}")),
        Ok(meta) if !meta.is_dir() => Err("is not a folder".to_string()),
        Ok(_) => {
            let mut entries =
                std::fs::read_dir(dir).map_err(|e| format!("cannot read the folder: {e}"))?;
            // The marker is read after the listing: an export that claims the
            // folder meanwhile writes its marker before any other file.
            if entries.next().is_some() && !dir.join(FOLDER_MARKER).exists() {
                return Err(format!(
                    "the folder holds other files and is not a kownip export folder (no {FOLDER_MARKER}); choose an empty or new folder"
                ));
            }
            Ok(())
        }
    }
}

/// The `.strm` path of an export path: its extension replaced, or
/// [`EXTENSION`] added to a name without one.
pub fn strm_path(path: &str) -> String {
    let (parent, name) = match path.rfind('/') {
        Some(i) => (&path[..=i], &path[i + 1..]),
        None => ("", path),
    };
    let stem = match name.rfind('.') {
        Some(i) if i > 0 => &name[..i],
        _ => name,
    };
    format!("{parent}{stem}{EXTENSION}")
}

/// The files the folder should hold: `.strm` path to content. Two entries
/// with the same `.strm` path (`a.mkv` and `a.mp4` in one folder) keep the
/// first; each other one is reported.
pub fn wanted(
    entries: &[Entry],
    files: Files,
    visible: &dyn Fn(&str) -> bool,
    credential: &Credential,
    base: &str,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut out = BTreeMap::new();
    let mut clashes = Vec::new();
    for entry in entries {
        if files == Files::OnDemand && !entry.on_demand {
            continue;
        }
        if !visible(&entry.library_id) {
            continue;
        }
        let path = strm_path(&entry.path);
        if out.contains_key(&path) {
            clashes.push(format!(
                "{}: another file already writes {path}",
                entry.path
            ));
            continue;
        }
        out.insert(
            path,
            format!("{}\n", crate::url_for(credential, entry, base)),
        );
    }
    (out, clashes)
}

/// What one pass changed on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    /// Files written (new or changed).
    pub written: u64,
    /// Stale `.strm` files removed.
    pub removed: u64,
    /// The files that could not be written or removed, with why.
    pub errors: Vec<String>,
}

/// Makes `dir` hold exactly `wanted` among its `.strm` files. It claims the
/// folder first ([`claim`]); an error there stops the pass with nothing
/// changed. It removes stale `.strm` files first, so a name that changes
/// only in case is not removed after it was written on a case-insensitive
/// disk. Blocking.
pub fn sync(dir: &Path, wanted: &BTreeMap<String, String>) -> Result<Synced, String> {
    claim(dir)?;
    let mut out = Synced::default();
    let mut found = Vec::new();
    walk(dir, "", &mut found, &mut out.errors);
    for rel in &found {
        if wanted.contains_key(rel) {
            continue;
        }
        let path = dir.join(rel);
        match std::fs::remove_file(&path) {
            Ok(()) => {
                out.removed += 1;
                prune(dir, &path);
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => out.errors.push(format!("{rel}: cannot remove: {e}")),
        }
    }
    for (rel, content) in wanted {
        match write(dir, rel, content) {
            Ok(true) => out.written += 1,
            Ok(false) => {}
            Err(e) => out.errors.push(format!("{rel}: {e}")),
        }
    }
    Ok(out)
}

/// Takes `dir` for the export: creates it with its marker when missing,
/// marks it when empty, and refuses anything else without a marker.
fn claim(dir: &Path) -> Result<(), String> {
    check_claimable(dir)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create the folder: {e}"))?;
    let marker = dir.join(FOLDER_MARKER);
    if !marker.exists() {
        std::fs::write(
            &marker,
            "This folder is written by kownip's .strm export. kownip removes only the .strm files and empty folders in it.\n",
        )
        .map_err(|e| format!("cannot mark the folder: {e}"))?;
    }
    Ok(())
}

/// Collects the `.strm` files below `dir/rel` as `/`-separated paths.
/// Symbolic links are skipped: the export never follows one.
fn walk(dir: &Path, rel: &str, found: &mut Vec<String>, errors: &mut Vec<String>) {
    let here = if rel.is_empty() {
        dir.to_path_buf()
    } else {
        dir.join(rel)
    };
    let entries = match std::fs::read_dir(&here) {
        Ok(entries) => entries,
        Err(e) => {
            errors.push(format!("{rel}/: cannot read: {e}"));
            return;
        }
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let child = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            walk(dir, &child, found, errors);
        } else if meta.is_file() && name.ends_with(EXTENSION) {
            found.push(child);
        }
    }
}

/// Removes the folders above `removed` that are now empty, up to `dir`.
fn prune(dir: &Path, removed: &Path) {
    let mut cur = removed.parent();
    while let Some(folder) = cur {
        if folder == dir || !folder.starts_with(dir) {
            return;
        }
        // Fails, and stops, on a folder that still holds anything.
        if std::fs::remove_dir(folder).is_err() {
            return;
        }
        cur = folder.parent();
    }
}

/// Writes `content` to `dir/rel` through a temporary file and a rename,
/// unless the file already holds it. Returns whether it wrote.
fn write(dir: &Path, rel: &str, content: &str) -> Result<bool, String> {
    let segments: Vec<&str> = rel.split('/').collect();
    if segments
        .iter()
        .any(|s| s.is_empty() || *s == "." || *s == "..")
    {
        return Err("not a safe path".to_string());
    }
    let (name, parents) = segments.split_last().expect("split yields one segment");
    let mut folder = dir.to_path_buf();
    for segment in parents {
        folder.push(segment);
        match std::fs::symlink_metadata(&folder) {
            Err(e) if e.kind() == ErrorKind::NotFound => std::fs::create_dir(&folder)
                .map_err(|e| format!("cannot create {}: {e}", folder.display()))?,
            Err(e) => return Err(format!("cannot read {}: {e}", folder.display())),
            Ok(meta) if !meta.is_dir() => {
                return Err(format!("{} is not a folder", folder.display()))
            }
            Ok(_) => {}
        }
    }
    let path = folder.join(name);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot read: {e}")),
        Ok(meta) if !meta.is_file() => return Err("is not a plain file".to_string()),
        Ok(_) => {
            if std::fs::read(&path).is_ok_and(|old| old == content.as_bytes()) {
                return Ok(false);
            }
        }
    }
    let temp: PathBuf = folder.join(format!("{TEMP_PREFIX}{name}"));
    std::fs::write(&temp, content).map_err(|e| format!("cannot write: {e}"))?;
    if let Err(e) = std::fs::rename(&temp, &path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("cannot write: {e}"));
    }
    Ok(true)
}

/// How a pass ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// `ok`, `error` (nothing or not everything was written) or `off`.
    pub state: &'static str,
    /// What happened, for people.
    pub message: String,
    /// Files written.
    pub written: u64,
    /// Files removed.
    pub removed: u64,
    /// The files that failed, with why.
    pub errors: Vec<String>,
}

impl Outcome {
    fn off() -> Outcome {
        Outcome {
            state: "off",
            message: "The .strm export is off.".to_string(),
            ..Outcome::default()
        }
    }

    fn failed(message: impl Into<String>) -> Outcome {
        Outcome {
            state: "error",
            message: message.into(),
            ..Outcome::default()
        }
    }

    /// The status `GET /api/v1/admin/schedules` shows.
    pub fn status(&self) -> RunStatus {
        RunStatus {
            state: self.state,
            message: self.message.clone(),
            files_written: self.written,
            files_removed: self.removed,
            errors: self.errors.len() as u64,
        }
    }
}

/// The export: its settings, the folder pass, and the wakes.
pub struct Export {
    db: Db,
    keys: Keys,
    access: Option<Arc<dyn identity::Access>>,
    roots: Arc<dyn LibraryRoots>,
    data_dir: String,
    settings: Mutex<Settings>,
    schedules: std::sync::OnceLock<Arc<Registry>>,
    last: Mutex<Option<Outcome>>,
    wake: Arc<Notify>,
    wakes: AtomicU64,
    requested: AtomicU64,
    /// The highest request a pass has covered; held during a pass, so passes
    /// never overlap.
    done: tokio::sync::Mutex<u64>,
}

impl Export {
    /// An export over `db` with `settings`. `roots` are the library roots the
    /// folder must stay out of, as must `data_dir`.
    pub fn new(
        db: Db,
        roots: Arc<dyn LibraryRoots>,
        data_dir: impl Into<String>,
        settings: Settings,
    ) -> Export {
        Export {
            keys: Keys::new(db.clone()),
            db,
            access: None,
            roots,
            data_dir: data_dir.into(),
            settings: Mutex::new(settings),
            schedules: std::sync::OnceLock::new(),
            last: Mutex::new(None),
            wake: Arc::new(Notify::new()),
            wakes: AtomicU64::new(0),
            requested: AtomicU64::new(0),
            done: tokio::sync::Mutex::new(0),
        }
    }

    /// Limits the files to the libraries the key's user may see.
    pub fn with_access(mut self, access: Arc<dyn identity::Access>) -> Export {
        self.access = Some(access);
        self
    }

    /// Reports each pass to the server timers; [`start_timer`] sets it. A
    /// second call is ignored.
    pub fn set_schedules(&self, schedules: Arc<Registry>) {
        let _ = self.schedules.set(schedules);
    }

    /// The settings in effect.
    pub fn settings(&self) -> Settings {
        self.settings.lock().expect("export settings").clone()
    }

    /// Applies a changed setting and wakes the job. Keys that are not the
    /// export's or the public URL are ignored.
    pub fn set_setting(&self, key: &str, value: &str) {
        let changed = self
            .settings
            .lock()
            .expect("export settings")
            .set(key, value);
        if changed {
            self.wake();
        }
    }

    /// Asks for a pass after [`DEBOUNCE`] of quiet.
    pub fn wake(&self) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
        self.wake.notify_one();
    }

    /// [`Export::wake`] as a hook for other components.
    pub fn waker(self: &Arc<Self>) -> Hook {
        let export = Arc::downgrade(self);
        Arc::new(move || {
            if let Some(export) = export.upgrade() {
                export.wake();
            }
        })
    }

    /// How many wakes there were (tests).
    pub fn wake_count(&self) -> u64 {
        self.wakes.load(Ordering::SeqCst)
    }

    /// How the last pass ended; `None` before the first.
    pub fn last(&self) -> Option<Outcome> {
        self.last.lock().expect("export outcome").clone()
    }

    /// Checks `settings` before they are stored: the folder (see
    /// [`check_dir`] and [`check_claimable`]), the key (it must exist and not
    /// be revoked), and, when the export is on, that the folder, the key and
    /// a base URL are all set. The error names the setting and why.
    pub async fn check(&self, settings: &Settings) -> Result<(), (String, String)> {
        let refuse = |key: &str, why: &str| Err((key.to_string(), why.to_string()));
        if !settings.dir.is_empty() {
            let roots = self.roots.root_paths().await.map_err(|e| {
                (
                    DIR_KEY.to_string(),
                    format!("cannot read the library folders: {e}"),
                )
            })?;
            let dir = check_dir(&settings.dir, &roots, &self.data_dir)
                .map_err(|e| (DIR_KEY.to_string(), e))?;
            check_claimable(Path::new(&dir)).map_err(|e| (DIR_KEY.to_string(), e))?;
        }
        if !settings.key.is_empty() {
            match self.keys.get(&settings.key).await {
                Err(e) => return refuse(KEY_KEY, &format!("cannot read the access key: {e}")),
                Ok(None) => return refuse(KEY_KEY, "no access key has this id"),
                Ok(Some(key)) if key.revoked_at.is_some() => {
                    return refuse(KEY_KEY, "the access key is revoked")
                }
                Ok(Some(_)) => {}
            }
        }
        if settings.enabled {
            if settings.dir.is_empty() {
                return refuse(DIR_KEY, "the export needs a folder");
            }
            if settings.key.is_empty() {
                return refuse(KEY_KEY, "the export needs an access key");
            }
            if settings.base().is_none() {
                return refuse(
                    BASE_URL_KEY,
                    "the export needs a base URL; set this or KOWNIP_SERVER_PUBLIC_URL",
                );
            }
        }
        Ok(())
    }

    /// One full pass with the settings in effect. It records the outcome.
    pub async fn run_once(&self) -> Outcome {
        let outcome = self.pass().await;
        match outcome.state {
            "error" => tracing::warn!(message = %outcome.message, "strm export"),
            _ if !outcome.errors.is_empty() => {
                tracing::warn!(
                    errors = outcome.errors.len(),
                    "strm export: some files failed"
                )
            }
            _ => tracing::debug!(
                written = outcome.written,
                removed = outcome.removed,
                "strm export"
            ),
        }
        self.record(&outcome);
        outcome
    }

    fn record(&self, outcome: &Outcome) {
        *self.last.lock().expect("export outcome") = Some(outcome.clone());
        if let Some(schedules) = self.schedules.get() {
            schedules.set_status(SCHEDULE_ID, outcome.status());
            if outcome.state != "off" {
                schedules.ran(SCHEDULE_ID);
            }
        }
    }

    async fn pass(&self) -> Outcome {
        let settings = self.settings();
        if !settings.enabled {
            return Outcome::off();
        }
        let holder = match self.keys.holder(&settings.key).await {
            Ok(Some(holder)) => holder,
            Ok(None) => {
                return Outcome::failed(
                    "The access key is revoked or unknown, or its user is disabled; nothing was written.",
                )
            }
            Err(e) => return Outcome::failed(format!("Cannot read the access key: {e}")),
        };
        let Some(base) = settings.base().map(str::to_string) else {
            return Outcome::failed("No base URL and no public URL is set; nothing was written.");
        };
        let roots = match self.roots.root_paths().await {
            Ok(roots) => roots,
            Err(e) => return Outcome::failed(format!("Cannot read the library folders: {e}")),
        };
        let dir = match check_dir(&settings.dir, &roots, &self.data_dir) {
            Ok(dir) => dir,
            Err(e) => {
                return Outcome::failed(format!(
                    "The folder {} {e}; nothing was written.",
                    settings.dir
                ))
            }
        };
        let visible = match identity::visible(Some(&holder.user), self.access.as_deref()).await {
            Ok(visible) => visible,
            Err(e) => return Outcome::failed(format!("Cannot read the key user's libraries: {e}")),
        };
        let entries = match crate::tree::load(&self.db).await {
            Ok(entries) => entries,
            Err(e) => return Outcome::failed(format!("Cannot read the catalog: {e}")),
        };
        let (wanted, clashes) = wanted(
            &entries,
            settings.files,
            visible.as_ref(),
            &holder.credential,
            &base,
        );
        let synced = tokio::task::spawn_blocking(move || sync(Path::new(&dir), &wanted)).await;
        let synced = match synced {
            Ok(Ok(synced)) => synced,
            Ok(Err(e)) => return Outcome::failed(format!("{e}; nothing was written.")),
            Err(e) => return Outcome::failed(format!("The pass stopped: {e}")),
        };
        let mut errors = clashes;
        errors.extend(synced.errors);
        Outcome {
            state: if errors.is_empty() { "ok" } else { "error" },
            message: format!(
                "Wrote {} and removed {} files; {} failed.",
                synced.written,
                synced.removed,
                errors.len()
            ),
            written: synced.written,
            removed: synced.removed,
            errors,
        }
    }

    /// Runs the pass for request `n`, unless a pass that started after `n`
    /// was asked for already covered it. Passes run one at a time.
    pub async fn run_request(&self, n: u64) -> Option<Outcome> {
        let mut done = self.done.lock().await;
        if *done >= n && n > 0 {
            return None;
        }
        let target = self.requested.load(Ordering::SeqCst);
        let outcome = self.run_once().await;
        *done = target.max(n);
        Some(outcome)
    }

    /// Starts the `export_strm` job (or joins the active one) for a new
    /// pass. Each request gets its own task, so a change made while a pass
    /// runs gets a pass of its own; requests that queue up behind one pass
    /// share the next.
    pub async fn request(
        &self,
        scheduler: &Arc<Scheduler>,
        created_by: &str,
        priority: Priority,
    ) -> tasks::Result<(Job, bool)> {
        scheduler
            .start_job(&spec(priority, created_by), vec![self.next_task()])
            .await
    }

    /// The task of a new request.
    fn next_task(&self) -> NewTask {
        let n = self.requested.fetch_add(1, Ordering::SeqCst) + 1;
        NewTask::new(KIND, &format!("{JOB}:{n}"))
    }

    /// A timer pass: the job when the export is on, else the "off" status.
    /// A timed pass that wrote and removed nothing leaves no history.
    async fn tick(&self, scheduler: &Arc<Scheduler>) -> Option<Job> {
        if !self.settings().enabled {
            self.record(&Outcome::off());
            return None;
        }
        match scheduler
            .start_timed(&spec(Priority::Background, ""), vec![self.next_task()])
            .await
        {
            Ok(started) => started.map(|(job, _)| job),
            Err(e) => {
                tracing::warn!(error = %e, "strm export: cannot start the job");
                None
            }
        }
    }

    fn wake_signal(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }
}

impl moss_platform::config::SettingsCheck for Export {
    fn covers(&self, key: &str) -> bool {
        key.starts_with(KEY_PREFIX) || key == PUBLIC_URL_KEY
    }

    fn check<'a>(
        &'a self,
        resolved: &'a [Resolved],
    ) -> moss_platform::config::BoxFuture<'a, Result<(), (String, String)>> {
        Box::pin(async move { Export::check(self, &Settings::of_resolved(resolved)).await })
    }
}

/// "Rebuild now": `POST /api/v1/admin/exports/strm/rebuild`.
pub struct Starter {
    export: Arc<Export>,
    scheduler: Arc<Scheduler>,
}

impl Starter {
    /// Starts passes of `export` on `scheduler`.
    pub fn new(export: Arc<Export>, scheduler: Arc<Scheduler>) -> Starter {
        Starter { export, scheduler }
    }

    /// Starts a pass: the job and whether it already existed and was raised;
    /// `None` when the export is off. Admin's jobs API reaches it through
    /// moss's adapter (`app::starters`).
    pub async fn start(&self, created_by: &str) -> tasks::Result<Option<(Job, bool)>> {
        if !self.export.settings().enabled {
            return Ok(None);
        }
        self.export
            .request(&self.scheduler, created_by, Priority::Background)
            .await
            .map(Some)
    }
}

/// The export job.
fn spec(priority: Priority, created_by: &str) -> JobSpec {
    JobSpec {
        kind: JOB.to_string(),
        key: JOB.to_string(),
        subject: None,
        priority,
        created_by: created_by.to_string(),
        params: None,
    }
}

/// Adds the job's task kind to `scheduler`. Call it before the scheduler
/// runs.
pub fn register(scheduler: &Arc<Scheduler>, export: &Arc<Export>) -> tasks::Result<()> {
    let export = Arc::clone(export);
    scheduler.register(Kind {
        max_attempts: 1,
        ..Kind::new(KIND, move |task, rt| {
            let export = Arc::clone(&export);
            Box::pin(async move {
                let n = task
                    .key
                    .rsplit(':')
                    .next()
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or(0);
                let Some(outcome) = export.run_request(n).await else {
                    return Ok(());
                };
                rt.set_result(|_| tasks::to_raw(&outcome)).await;
                if outcome.state == "error" {
                    return Err(TaskFailure::plain(outcome.message));
                }
                // A pass that changed no file leaves no history when a timer
                // started it ([`Scheduler::start_timed`]).
                if outcome.written + outcome.removed > 0 {
                    rt.log(
                        tasks::Level::Info,
                        "wrote .strm files",
                        vec![
                            ("written", serde_json::json!(outcome.written)),
                            ("removed", serde_json::json!(outcome.removed)),
                        ],
                    );
                }
                Ok(())
            })
        })
    })
}

/// Starts the timer: a pass at start, every [`EVERY`], and after each wake
/// ([`DEBOUNCE`] of quiet, at most [`DEBOUNCE_MAX`] after the first wake).
/// Runs on `background` until it is cancelled.
pub fn start_timer(
    export: Arc<Export>,
    scheduler: Arc<Scheduler>,
    schedules: Arc<Registry>,
    background: &moss_platform::background::Background,
) -> tokio::task::JoinHandle<()> {
    schedules.register(
        SCHEDULE_ID,
        "Write .strm files",
        &moss_platform::schedule::Schedule::Every(EVERY),
        true,
    );
    export.set_schedules(Arc::clone(&schedules));
    schedules.set_runner(
        SCHEDULE_ID,
        run_now(Arc::clone(&export), Arc::clone(&scheduler)),
    );
    pass_timer(export.wake_signal()).spawn(background, Some(schedules), move |_| {
        let export = Arc::clone(&export);
        let scheduler = Arc::clone(&scheduler);
        async move {
            export.tick(&scheduler).await;
        }
    })
}

/// "Run now" for the export: a pass at `requested` for the user.
fn run_now(export: Arc<Export>, scheduler: Arc<Scheduler>) -> moss_jobs::schedules::Runner {
    Arc::new(move |user| {
        let (export, scheduler) = (Arc::clone(&export), Arc::clone(&scheduler));
        Box::pin(async move {
            if !export.settings().enabled {
                return Err(RunError::Off(
                    moss_platform::api::codes::EXPORT_OFF,
                    "the .strm export is off; turn on KOWNIP_EXPORT_STRM_ENABLED first".to_string(),
                ));
            }
            // One start at `requested`: a start and then a separate promote
            // failed with "job is not active" when the pass ended between
            // the two.
            let started = export
                .request(&scheduler, &user, Priority::Requested)
                .await
                .map_err(RunError::failed)?;
            Ok(vec![started])
        })
    })
}

/// The pass timer: a pass at once, then [`EVERY`] after each pass ends, and
/// after each burst of wakes on `wake` ([`DEBOUNCE`] after the last wake, at
/// most [`DEBOUNCE_MAX`] after the first). A wake during a pass gives one more
/// pass. The pass records its own runs (a pass while the export is off is not
/// a run).
pub(crate) fn pass_timer(wake: Arc<Notify>) -> Timer {
    Timer::new(SCHEDULE_ID, When::Every(EVERY.std()))
        .first(First::Now)
        .wake(wake)
        .debounce(DEBOUNCE, DEBOUNCE_MAX)
        .run_records_ran()
}

#[cfg(test)]
mod tests;
