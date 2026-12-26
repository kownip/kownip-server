//! What the outside APIs (the SABnzbd API and the WebDAV job folders,
//! `moss-usenet-api`) read of a downloader's jobs: every job with its files,
//! its NZB, and a stream over one of its files. The downloader's page has its
//! own view ([`snapshot`](super::snapshot)), which lists only the last
//! finished jobs.

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Instant;

use moss_usenet::reader::ReaderOpts;
use moss_vodengine::storage::stream::Stream;

use super::snapshot::PAUSED_STEP;
use super::{safe, JobSnapshot, StoredLayout, UsenetEngine, UsenetRuntime};
use crate::Error;

/// One job and what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobEntry {
    /// Its state.
    pub job: JobSnapshot,
    /// Whether its files are streamed on demand: nothing is in its folder.
    pub on_demand: bool,
    /// The folder a download is written to.
    pub folder: PathBuf,
    /// The size of its NZB as it was added.
    pub nzb_size: u64,
    /// Its files, in the order of the post; none until the check is over, and none for
    /// a post that is `unpacked`.
    pub files: Vec<JobFile>,
    /// Whether the post is repaired or unpacked on disk: what came out of it is known
    /// by its folder alone ([`files_in`]).
    pub unpacked: bool,
}

/// One file of a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobFile {
    /// Its path in the job (`/` between folders), each part safe as a file name.
    /// A download has it at this path in the job's folder.
    pub path: String,
    /// Its size in bytes.
    pub size: u64,
}

impl JobSnapshot {
    /// Whether a pause holds the job (a job can also wait for a provider).
    pub fn is_paused(&self) -> bool {
        self.step.as_deref() == Some(PAUSED_STEP)
    }
}

/// The files under `folder`, sorted by path; none when it is not there (an app can have
/// moved it). A link is not followed or listed: the engine makes none. It blocks.
pub fn files_in(folder: &Path) -> std::io::Result<Vec<JobFile>> {
    let mut files = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(inner) = folders.pop() {
        let entries = match std::fs::read_dir(folder.join(&inner)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            // The engine writes UTF-8 names only.
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let path = match inner.as_str() {
                "" => name,
                inner => format!("{inner}/{name}"),
            };
            // Neither call follows a link.
            let kind = entry.file_type()?;
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                match entry.metadata() {
                    Ok(meta) => files.push(JobFile {
                        path,
                        size: meta.len(),
                    }),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// `path` of a post, as the download writes it.
fn written(path: &str) -> String {
    path.split('/').map(safe).collect::<Vec<_>>().join("/")
}

impl UsenetEngine {
    /// Every job, the oldest first.
    pub fn entries(&self) -> Vec<JobEntry> {
        let (snapshots, _) = self.job_snapshots(Instant::now());
        let jobs = self.jobs.lock().expect("jobs");
        let mut entries: Vec<JobEntry> = snapshots
            .into_iter()
            .filter_map(|job| {
                let j = jobs.get(&job.id)?;
                Some(JobEntry {
                    job,
                    on_demand: j.on_demand,
                    folder: j.dir.clone(),
                    nzb_size: j.nzb.len() as u64,
                    files: j
                        .files
                        .iter()
                        .map(|(path, source)| JobFile {
                            path: written(path),
                            size: source.len(),
                        })
                        .collect(),
                    unpacked: j.unpack.is_some(),
                })
            })
            .collect();
        drop(jobs);
        entries.sort_by(|a, b| (a.job.added_at, &a.job.id).cmp(&(b.job.added_at, &b.job.id)));
        entries
    }

    /// The NZB job `id` was added with.
    pub fn nzb(&self, id: &str) -> Option<Vec<u8>> {
        Some(self.jobs.lock().expect("jobs").get(id)?.nzb.clone())
    }

    /// The post list of the file of job `id` at `path` ([`JobFile::path`]).
    pub fn file_layout(&self, id: &str, path: &str) -> Option<StoredLayout> {
        let source = {
            let jobs = self.jobs.lock().expect("jobs");
            let (_, source) = jobs
                .get(id)?
                .files
                .iter()
                .find(|(p, _)| written(p) == path)?;
            source.clone()
        };
        Some(StoredLayout::of(source))
    }
}

impl UsenetRuntime {
    /// Opens a stream over `layout`, the file of job `job` at `path`. The
    /// downloader's page lists it while it is open.
    pub fn open_job_file(
        &self,
        job: &str,
        path: &str,
        layout: &StoredLayout,
    ) -> Result<Pin<Box<dyn Stream>>, Error> {
        self.open_streams
            .track(&format!("{job}/{path}"), path, |received| {
                self.open_counted(
                    layout,
                    ReaderOpts::playback(),
                    path,
                    Some(job),
                    Some(received),
                )
            })
    }
}
