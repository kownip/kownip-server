// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/queue/src/import.rs at ec0ec457. See LICENSES/infinidysk-MIT.txt.
//! Usenet import planner: turns a parsed [`Nzb`] into playable [`PlannedFile`]s with
//! exact segment [`Layout`]s or stored archive [`Member`]s, PAR2 name recovery, name
//! scoring & deobfuscation, article STAT verification, and a [`Release`] record.

pub(crate) mod archive;
mod compact;
#[cfg(test)]
mod compact_tests;
mod keys;
pub(crate) mod names;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{self, SeekFrom};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures_util::stream::{self, StreamExt as _};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeek, AsyncSeekExt, ReadBuf};
use tokio::sync::watch;

use crate::archive::{detect, Format, Member, MemberError, MemberReader};
use crate::layout::{Layout, Segment};
use crate::nntp::{self, Body, BodyOpts, Client, Received, Workload};
use crate::nzb::{self, Nzb};
use crate::password::Passwords;
use crate::reader::{BlockingReader, Budget, Cache, Gaps, ReaderOpts, Report, SegmentReader};

use archive::{nntp_to_plan_error, PlannedEntry, Volume};
use keys::Keys;
use names::{Kind, NameOrigin};

pub use compact::{CompactError, VERSION as COMPACT_VERSION};
pub use names::{is_checkable, SAMPLE_PERCENT};

/// Requests in flight per plan call, across all steps.
pub(crate) const CONCURRENCY: usize = 16;

const PAR2_MAGIC: &[u8] = b"PAR2\0PKT";
const PAR2_MAX_BYTES: usize = 32_000_000;
const PAR2_MAX_ARTICLES: usize = 64;
const PAR2_TOTAL_BYTES: usize = 128_000_000;
const PAR2_TOTAL_ARTICLES: usize = 256;
/// What a post without importable media is refused with.
pub(crate) const NOTHING_PLAYABLE: &str = "No playable files found.";
pub(crate) const ONLY_NZB: &str = "the post holds only another NZB";
const STAT_ATTEMPTS: usize = 3;
/// A video named like a sample and smaller than 1/5 of the largest video is dropped.
const SAMPLE_FRACTION: u64 = 5;
/// Memory budget for temporary probe readers during planning.
const PROBE_BUDGET_BYTES: usize = 32 * 1024 * 1024;
/// Cache capacity for decoded headers during planning.
const PROBE_CACHE_BYTES: u64 = 64 * 1024 * 1024;

const ETA_MIN_PERCENT: u8 = 3;
const ETA_MIN_ELAPSED: Duration = Duration::from_secs(5);
const ETA_MAX: Duration = Duration::from_secs(24 * 60 * 60);

/// Where a playable file's bytes are. Serialized as JSON (`kind` tag; layouts keep their
/// `version` check) in stream markers and job files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    /// A posted file (or split parts combined). Shared, so a reader never copies it.
    Plain { layout: Arc<Layout> },
    /// A stored RAR or 7z member; crypt key stored as derived.
    Member {
        volumes: Vec<Arc<Layout>>,
        member: Member,
    },
}

impl Source {
    /// Serializes this source to JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Deserializes a source from JSON, enforcing each layout's `version` check.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// The compact binary form (see `compact.rs`): about half the size of the JSON.
    #[must_use]
    pub fn to_compact(&self) -> Vec<u8> {
        compact::encode(self)
    }

    /// Reads the compact binary form written by [`to_compact`](Self::to_compact).
    pub fn from_compact(bytes: &[u8]) -> Result<Self, CompactError> {
        compact::decode(bytes)
    }

    /// Plaintext byte length.
    #[must_use]
    pub fn len(&self) -> u64 {
        match self {
            Self::Plain { layout } => layout.len(),
            Self::Member { member, .. } => member.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Distinct segments needed to read this file, in file order, including alternates.
    pub fn segments(&self) -> impl Iterator<Item = &Segment> + '_ {
        enum Iter<'a> {
            Plain(std::slice::Iter<'a, Segment>),
            Member(std::vec::IntoIter<&'a Segment>),
        }
        impl<'a> Iterator for Iter<'a> {
            type Item = &'a Segment;

            fn next(&mut self) -> Option<Self::Item> {
                match self {
                    Self::Plain(it) => it.next(),
                    Self::Member(it) => it.next(),
                }
            }
        }
        match self {
            Self::Plain { layout } => Iter::Plain(layout.segments().iter()),
            Self::Member { volumes, member } => {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for part in &member.parts {
                    let Some(layout) = volumes.get(part.volume) else {
                        continue;
                    };
                    let mut at = 0u64;
                    for (idx, seg) in layout.segments().iter().enumerate() {
                        let end = at.saturating_add(seg.size);
                        if end > part.data.start
                            && at < part.data.end
                            && seen.insert((part.volume, idx))
                        {
                            out.push(seg);
                        }
                        at = end;
                        if at >= part.data.end {
                            break;
                        }
                    }
                }
                Iter::Member(out.into_iter())
            }
        }
    }

    /// Opens an async reader (`SegmentReader` for `Plain`, `MemberReader` for `Member`).
    pub fn open(
        &self,
        client: Arc<Client>,
        opts: ReaderOpts,
        budget: Budget,
    ) -> Result<SourceReader, MemberError> {
        match self {
            Self::Plain { layout } => Ok(SourceReader::Plain(Box::new(SegmentReader::new(
                client,
                Arc::clone(layout),
                opts,
                budget,
            )))),
            Self::Member { volumes, member } => Ok(SourceReader::Member(MemberReader::new(
                client, volumes, member, opts, budget,
            )?)),
        }
    }

    /// Opens a [`SegmentReader`] when `self` is [`Source::Plain`].
    #[must_use]
    pub fn open_plain(
        &self,
        client: Arc<Client>,
        opts: ReaderOpts,
        budget: Budget,
    ) -> Option<SegmentReader> {
        match self {
            Self::Plain { layout } => {
                Some(SegmentReader::new(client, Arc::clone(layout), opts, budget))
            }
            Self::Member { .. } => None,
        }
    }

    /// Opens a [`MemberReader`] when `self` is [`Source::Member`].
    pub fn open_member(
        &self,
        client: Arc<Client>,
        opts: ReaderOpts,
        budget: Budget,
    ) -> Result<Option<MemberReader>, MemberError> {
        match self {
            Self::Plain { .. } => Ok(None),
            Self::Member { volumes, member } => Ok(Some(MemberReader::new(
                client, volumes, member, opts, budget,
            )?)),
        }
    }
}

/// Unified [`AsyncRead`] + [`AsyncSeek`] over a [`Source`].
pub enum SourceReader {
    Plain(Box<SegmentReader>),
    Member(MemberReader),
}

impl SourceReader {
    /// File size in bytes.
    #[must_use]
    pub fn len(&self) -> u64 {
        match self {
            Self::Plain(r) => r.len(),
            Self::Member(r) => r.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Segments the reader has moved onto to read them (see
    /// [`SegmentReader::segments_read`]).
    #[must_use]
    pub fn segments_read(&self) -> u64 {
        match self {
            Self::Plain(r) => r.segments_read(),
            Self::Member(r) => r.segments_read(),
        }
    }

    /// Drops the fetches ahead of the read position, for a reader that will not read
    /// for a while (see [`SegmentReader::release_ahead`]).
    pub fn release_ahead(&mut self) {
        match self {
            Self::Plain(r) => r.release_ahead(),
            Self::Member(r) => r.release_ahead(),
        }
    }

    /// Takes back the fetches ahead that no provider was asked for yet, for a reader whose
    /// player seems to have left (see [`SegmentReader::stop_ahead`]).
    pub fn stop_ahead(&mut self) {
        match self {
            Self::Plain(r) => r.stop_ahead(),
            Self::Member(r) => r.stop_ahead(),
        }
    }

    /// Serves and keeps segments through `cache`, shared with other readers.
    #[must_use]
    pub fn with_cache(self, cache: Arc<Cache>) -> Self {
        match self {
            Self::Plain(r) => Self::Plain(Box::new(r.with_cache(cache))),
            Self::Member(r) => Self::Member(r.with_cache(cache)),
        }
    }

    /// Tells `report` about every segment filled, padded or cut for a fault.
    #[must_use]
    pub fn with_report(self, report: Report) -> Self {
        match self {
            Self::Plain(r) => Self::Plain(Box::new(r.with_report(report))),
            Self::Member(r) => Self::Member(r.with_report(report)),
        }
    }

    /// Tells `received` the size of every article providers deliver for this reader (see
    /// [`SegmentReader::with_received`]).
    #[must_use]
    pub fn with_received(self, received: Received) -> Self {
        match self {
            Self::Plain(r) => Self::Plain(Box::new(r.with_received(received))),
            Self::Member(r) => Self::Member(r.with_received(received)),
        }
    }

    /// Shares the file's holes with its other readers.
    #[must_use]
    pub fn with_gaps(self, gaps: Arc<Gaps>) -> Self {
        match self {
            Self::Plain(r) => Self::Plain(Box::new(r.with_gaps(gaps))),
            Self::Member(r) => Self::Member(r.with_gaps(gaps)),
        }
    }

    /// Bounds read-ahead to `end`.
    pub fn set_end(&mut self, end: u64) {
        match self {
            Self::Plain(r) => r.set_end(end),
            Self::Member(r) => r.set_end(end),
        }
    }

    /// Wraps this reader in a [`BlockingReader`] driven on `runtime`.
    #[must_use]
    pub fn into_blocking(self, runtime: tokio::runtime::Handle) -> BlockingReader<Self> {
        BlockingReader::new(self, runtime)
    }
}

impl AsyncRead for SourceReader {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(r) => Pin::new(r).poll_read(cx, buf),
            Self::Member(r) => Pin::new(r).poll_read(cx, buf),
        }
    }
}

impl AsyncSeek for SourceReader {
    fn start_seek(self: Pin<&mut Self>, position: SeekFrom) -> io::Result<()> {
        match self.get_mut() {
            Self::Plain(r) => Pin::new(r).start_seek(position),
            Self::Member(r) => Pin::new(r).start_seek(position),
        }
    }

    fn poll_complete(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<u64>> {
        match self.get_mut() {
            Self::Plain(r) => Pin::new(r).poll_complete(cx),
            Self::Member(r) => Pin::new(r).poll_complete(cx),
        }
    }
}

/// One planned file ready for download or on-demand streaming.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFile {
    /// `/`-joined sanitized path in the post.
    pub path: String,
    pub source: Source,
}

/// One segment in the [`Release`] record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseSegment {
    /// Message-id without angle brackets.
    pub id: String,
    /// Encoded article size from the NZB.
    pub bytes: u32,
    /// Decoded size; `None` when not known.
    #[serde(default)]
    pub size: Option<u32>,
    /// Repost alternate message-ids.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternates: Vec<String>,
}

/// One PAR2 volume in the [`Release`] record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Par2Volume {
    /// File name from the NZB subject.
    pub name: String,
    /// Decoded size of the whole file from its first article; `None` on read error.
    pub size: Option<u64>,
    pub segments: Vec<ReleaseSegment>,
}

/// One non-PAR2 data file in the [`Release`] record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataFile {
    /// File name from the NZB subject.
    pub name: String,
    pub segments: Vec<ReleaseSegment>,
}

/// The parts of an NZB kept after planning for health checks and PAR2 repair.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// Earliest file date in the NZB, in Unix milliseconds.
    pub posted_at: Option<i64>,
    /// PAR2 volumes in NZB order.
    pub par2: Vec<Par2Volume>,
    /// Non-PAR2 data files in NZB order.
    pub files: Vec<DataFile>,
}

impl Release {
    /// The record of `nzb` alone, without the sizes [`plan`] reads from the articles.
    #[must_use]
    pub fn of_nzb(nzb: &Nzb) -> Self {
        let mut release = Self {
            posted_at: posted_at(nzb),
            ..Self::default()
        };
        for file in nzb.files.iter().filter(|f| !f.segments.is_empty()) {
            let name = file.name().to_owned();
            let segments = release_segments(file, |_| None);
            if names::classify(&name) == Kind::Par2 {
                release.par2.push(Par2Volume {
                    name,
                    size: None,
                    segments,
                });
            } else {
                release.files.push(DataFile { name, segments });
            }
        }
        release
    }
}

/// The earliest file date of `nzb`, in Unix milliseconds.
fn posted_at(nzb: &Nzb) -> Option<i64> {
    let first = nzb.files.iter().filter_map(|f| f.date).min()?;
    Some(first.saturating_mul(1000))
}

/// The segments of `file`, each with the decoded `size` of its position.
fn release_segments(file: &nzb::File, size: impl Fn(usize) -> Option<u32>) -> Vec<ReleaseSegment> {
    file.segments
        .iter()
        .enumerate()
        .map(|(i, seg)| ReleaseSegment {
            id: seg.id.clone(),
            bytes: seg.bytes,
            size: size(i),
            alternates: seg.alternates.clone(),
        })
        .collect()
}

/// Result of [`plan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPlan {
    pub files: Vec<PlannedFile>,
    pub release: Release,
    /// The passwords that opened an archive of the post; none when nothing was
    /// encrypted. Keep them with the release: the posts stay encrypted.
    pub passwords: Passwords,
}

/// Policy knobs for [`plan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    /// Share of distinct segments probed by STAT (`0..=100`; `100` probes every segment).
    pub check_percent: u8,
    /// Extra filename globs to drop.
    pub blocklist: Vec<String>,
    /// Passwords to try on encrypted archives, after those of the NZB itself.
    pub passwords: Passwords,
}

impl Rules {
    /// Probes every segment (`100%`).
    #[must_use]
    pub fn full() -> Self {
        Self {
            check_percent: 100,
            ..Self::default()
        }
    }

    /// Probes a 5% sample (the default).
    #[must_use]
    pub fn sample() -> Self {
        Self::default()
    }
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            check_percent: SAMPLE_PERCENT,
            blocklist: Vec::new(),
            passwords: Passwords::default(),
        }
    }
}

/// Why [`plan`] rejected or could not complete the NZB.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// Providers could not answer or timed out; the engine should retry later.
    #[error("providers unavailable: {0}")]
    Unavailable(String),
    /// The post itself is unusable (missing articles, compressed or encrypted archive,
    /// nested NZB only, nothing playable, etc.); shown and blocklisted.
    #[error("{0}")]
    Refused(Refusal),
}

impl PlanError {
    /// A refusal of the whole post.
    pub(crate) fn refused(reason: impl Into<String>) -> PlanError {
        PlanError::Refused(Refusal {
            file: None,
            reason: reason.into(),
            cause: Cause::Other,
        })
    }

    /// A refusal because of one file of the post.
    pub(crate) fn refused_in(file: &str, reason: impl Into<String>) -> PlanError {
        PlanError::Refused(Refusal {
            file: Some(file.to_string()),
            reason: reason.into(),
            cause: Cause::Other,
        })
    }

    /// The same refusal, for `cause`.
    pub(crate) fn because(self, cause: Cause) -> PlanError {
        match self {
            PlanError::Refused(refusal) => PlanError::Refused(Refusal { cause, ..refusal }),
            unavailable @ PlanError::Unavailable(_) => unavailable,
        }
    }

    /// What kind of refusal it is; `None` when the providers were unavailable.
    #[must_use]
    pub fn cause(&self) -> Option<Cause> {
        match self {
            PlanError::Refused(refusal) => Some(refusal.cause),
            PlanError::Unavailable(_) => None,
        }
    }
}

/// What kind of fault a [`Refusal`] is about: a download to disk can still repair a
/// damaged post and unpack a compressed one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Articles, or whole files of the post, are missing or corrupt.
    Damaged,
    /// The content can be read only by unpacking an archive.
    Compressed,
    /// An archive is encrypted and no known password opens it.
    Password,
    /// Anything else: no download helps.
    Other,
}

/// Why the post is unusable: the reason, and the file it names, if any. It
/// shows as `file: reason`; the blocklist keeps only the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The file of the post that failed; `None` when the reason is about the
    /// whole post.
    pub file: Option<String>,
    /// The reason, without the file name.
    pub reason: String,
    pub cause: Cause,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.file {
            Some(file) => write!(f, "{file}: {}", self.reason),
            None => f.write_str(&self.reason),
        }
    }
}

/// What a planning attempt is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Starting,
    Headers,
    Par2,
    Layouts,
    Archives,
    Checking,
    Verifying,
    Saving,
}

impl Step {
    /// Human-readable label shown in the client items view.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::Headers => "Reading file headers",
            Self::Par2 => "Reading PAR2",
            Self::Layouts => "Measuring files",
            Self::Archives => "Reading archives",
            Self::Checking => "Checking articles",
            Self::Verifying => "Verifying media",
            Self::Saving => "Saving",
        }
    }
}

/// Point-in-time view of [`Progress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    /// `0..=99`; `100` is only reached when the job completes.
    pub percent: u8,
    pub step: Step,
    /// Estimated time remaining once enough work has been observed.
    pub eta: Option<Duration>,
}

/// A step and when it began.
pub type StepAt = (Step, Instant);

/// Thread-safe progress tracker updated by [`plan`] while running.
#[derive(Debug)]
pub struct Progress {
    started: Instant,
    answered: AtomicU64,
    issued: AtomicU64,
    expected: AtomicU64,
    /// Every step entered so far, in order; the last one is the current step.
    steps: watch::Sender<Vec<StepAt>>,
    shown: AtomicU8,
}

impl Default for Progress {
    fn default() -> Self {
        let started = Instant::now();
        Self {
            started,
            answered: AtomicU64::new(0),
            issued: AtomicU64::new(0),
            expected: AtomicU64::new(0),
            steps: watch::Sender::new(vec![(Step::Starting, started)]),
            shown: AtomicU8::new(0),
        }
    }
}

impl Progress {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Provider requests answered so far.
    #[must_use]
    pub fn answered(&self) -> u64 {
        self.answered.load(Ordering::Relaxed)
    }

    /// Provider requests issued so far.
    #[must_use]
    pub fn issued(&self) -> u64 {
        self.issued.load(Ordering::Relaxed)
    }

    /// Current step.
    #[must_use]
    pub fn step(&self) -> Step {
        self.steps
            .borrow()
            .last()
            .map_or(Step::Starting, |(step, _)| *step)
    }

    /// Every step entered so far with the time it began, in order. The channel changes
    /// when a new step begins; a receiver that comes late still reads every step.
    #[must_use]
    pub fn steps(&self) -> watch::Receiver<Vec<StepAt>> {
        self.steps.subscribe()
    }

    /// How long each step took up to `end`, as one line for a log:
    /// `Reading file headers 120ms, Reading PAR2 45ms`.
    #[must_use]
    pub fn step_times(&self, end: Instant) -> String {
        let steps = self.steps.borrow();
        let ends = steps.iter().skip(1).map(|(_, at)| *at).chain([end]);
        let parts: Vec<String> = steps
            .iter()
            .zip(ends)
            .map(|((step, at), until)| {
                let took = until.saturating_duration_since(*at).as_millis();
                format!("{} {took}ms", step.label())
            })
            .collect();
        parts.join(", ")
    }

    pub(crate) fn request(&self) {
        let issued = self.issued.fetch_add(1, Ordering::Relaxed) + 1;
        self.expected.fetch_max(issued, Ordering::Relaxed);
    }

    pub(crate) fn answer(&self) {
        self.answered.fetch_add(1, Ordering::Relaxed);
    }

    /// Enters `step`, expecting `remaining` more requests after those already issued.
    pub fn enter(&self, step: Step, remaining: usize) {
        self.steps.send_if_modified(|steps| {
            let new = steps.last().is_none_or(|(current, _)| *current != step);
            if new {
                steps.push((step, Instant::now()));
            }
            new
        });
        let issued = self.issued.load(Ordering::Relaxed);
        self.expected
            .store(issued + remaining as u64, Ordering::Relaxed);
    }

    /// Snapshot of progress, monotonically non-decreasing in percent and capped at `99`.
    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        let step = self.step();
        let expected = self.expected.load(Ordering::Relaxed).max(1);
        let answered = self.answered().min(expected);
        let now = u8::try_from(answered * 100 / expected).map_or(99, |p| p.min(99));
        let percent = self.shown.fetch_max(now, Ordering::Relaxed).max(now);
        let elapsed = self.started.elapsed();
        let eta = (percent >= ETA_MIN_PERCENT && elapsed >= ETA_MIN_ELAPSED).then(|| {
            elapsed
                .mul_f64(f64::from(100 - percent) / f64::from(percent))
                .min(ETA_MAX)
        });
        Snapshot { percent, step, eta }
    }
}

struct Input {
    name: String,
    kind: Kind,
    segments: Vec<nzb::Segment>,
    first: Option<Body>,
    par2_length: Option<u64>,
}

fn missing(name: &str) -> PlanError {
    PlanError::refused_in(
        name,
        "Missing articles on every provider. The NZB is likely taken down or expired.",
    )
    .because(Cause::Damaged)
}

fn lacks(name: &str) -> PlanError {
    PlanError::refused_in(name, "the NZB lacks segments of this file").because(Cause::Damaged)
}

fn estimate_checks(segments: usize, media: usize, percent: u8) -> usize {
    names::sample(segments, percent).len() + 2 * media
}

/// Fetches a segment body, trying `segment.id` then `segment.alternates`.
/// Returns `Ok(None)` when every provider lacks the article or holds it corrupt.
async fn fetch_segment(
    client: &Client,
    cache: &Cache,
    progress: &Progress,
    seg: &nzb::Segment,
    begin: Option<u64>,
) -> Result<Option<Body>, PlanError> {
    let ids = std::iter::once(seg.id.as_str())
        .chain(seg.alternates.iter().map(String::as_str))
        .filter(|id| !id.is_empty());
    let mut had_any = false;
    for id in ids {
        had_any = true;
        progress.request();
        let opts = BodyOpts {
            begin,
            ..BodyOpts::default()
        };
        let res = client.body(id, Workload::Queue, opts).await;
        progress.answer();
        match res {
            Ok(body) => {
                if !seg.id.is_empty() {
                    cache.insert(&seg.id, body.data.clone());
                }
                return Ok(Some(body));
            }
            Err(
                nntp::Error::NotFound
                | nntp::Error::CrcMismatch { .. }
                | nntp::Error::Yenc(_)
                | nntp::Error::TooLarge
                | nntp::Error::InvalidArgument(_),
            ) => continue,
            Err(err) => return Err(nntp_to_plan_error(&err)),
        }
    }
    if !had_any {
        return Ok(None);
    }
    Ok(None)
}

/// Checks whether a segment exists via STAT, trying `id` then `alternates` and retrying
/// transient errors up to [`STAT_ATTEMPTS`].
async fn stat_segment(
    client: &Client,
    progress: &Progress,
    seg: &Segment,
) -> Result<bool, PlanError> {
    let ids = std::iter::once(seg.message_id.as_str())
        .chain(seg.alternates.iter().map(String::as_str))
        .filter(|id| !id.is_empty());
    for id in ids {
        let mut attempt = 0;
        loop {
            progress.request();
            let res = client.stat(id, Workload::Queue).await;
            progress.answer();
            match res {
                Ok(()) => return Ok(true),
                Err(nntp::Error::NotFound | nntp::Error::InvalidArgument(_)) => break,
                Err(err) => {
                    attempt += 1;
                    if attempt >= STAT_ATTEMPTS {
                        return Err(nntp_to_plan_error(&err));
                    }
                }
            }
        }
    }
    Ok(false)
}

async fn read_par2(
    client: &Arc<Client>,
    cache: &Arc<Cache>,
    progress: &Progress,
    nzb: &Nzb,
    firsts: &[Option<Body>],
) -> Result<Vec<moss_par2::File>, PlanError> {
    let mut candidates: Vec<usize> = (0..firsts.len())
        .filter(|&i| {
            firsts[i]
                .as_ref()
                .is_some_and(|b| b.data.starts_with(PAR2_MAGIC))
        })
        .collect();
    candidates.sort_by_key(|&i| {
        let file = &nzb.files[i];
        (
            file.name().to_ascii_lowercase().contains(".vol"),
            file.segments.len(),
        )
    });
    let mut files: Vec<moss_par2::File> = Vec::new();
    let mut seen: HashMap<(Option<moss_par2::Id>, moss_par2::Id), usize> = HashMap::new();
    let (mut articles, mut bytes) = (0usize, 0usize);

    for i in candidates {
        let vol = nzb.files[i].name().to_ascii_lowercase().contains(".vol");
        if vol && !files.is_empty() {
            break;
        }
        let mut reader = moss_par2::Reader::default();
        let limit = PAR2_MAX_BYTES.min(PAR2_TOTAL_BYTES - bytes);
        if let Some(b) = &firsts[i] {
            if !reader.push_bounded(&b.data, limit) {
                continue;
            }
        }
        for seg in nzb.files[i]
            .segments
            .iter()
            .skip(1)
            .take(PAR2_MAX_ARTICLES - 1)
        {
            if reader.reached_recovery()
                || reader.buffered() >= PAR2_MAX_BYTES
                || articles >= PAR2_TOTAL_ARTICLES
            {
                break;
            }
            let Some(body) = fetch_segment(client, cache, progress, seg, None).await? else {
                break;
            };
            articles += 1;
            if !reader.push_bounded(&body.data, limit) {
                break;
            }
        }
        bytes += reader.buffered();
        let index = reader.index();
        for f in index.files {
            let key = (index.set_id, f.id);
            if let Some(&at) = seen.get(&key) {
                let prev = &mut files[at];
                if (prev.hash, prev.hash_16k, prev.length) == (f.hash, f.hash_16k, f.length)
                    && prev.slices.is_empty()
                {
                    prev.slices = f.slices;
                }
            } else {
                seen.insert(key, files.len());
                files.push(f);
            }
        }
    }
    Ok(files)
}

async fn build_release(
    client: &Client,
    cache: &Cache,
    progress: &Progress,
    nzb: &Nzb,
    firsts: &[Option<Body>],
) -> Release {
    let mut par2 = Vec::new();
    let mut files = Vec::new();
    for (i, file) in nzb.files.iter().enumerate() {
        if file.segments.is_empty() {
            continue;
        }
        if file.name().to_ascii_lowercase().ends_with(".par2") {
            let first = match &firsts[i] {
                Some(b) => Some((b.file_size, b.data.len() as u64)),
                // If begin=0 probe failed, try without offset requirement like release_of does;
                // a read error leaves sizes None.
                None => fetch_segment(client, cache, progress, &file.segments[0], None)
                    .await
                    .ok()
                    .flatten()
                    .map(|b| (b.file_size, b.data.len() as u64)),
            };
            let (size, part) = match first {
                Some((s, p)) => (Some(s), Some(p)),
                None => (None, None),
            };
            let n = file.segments.len() as u64;
            let segments = release_segments(file, |j| {
                let decoded = match (size, part) {
                    (Some(_), Some(part)) if (j as u64) + 1 < n => Some(part),
                    (Some(total), Some(part)) => Some(total.saturating_sub(part * (n - 1))),
                    _ => None,
                };
                decoded.and_then(|d| u32::try_from(d).ok())
            });
            par2.push(Par2Volume {
                name: file.name().to_owned(),
                size,
                segments,
            });
        } else {
            files.push(DataFile {
                name: file.name().to_owned(),
                segments: release_segments(file, |_| None),
            });
        }
    }
    Release {
        posted_at: posted_at(nzb),
        par2,
        files,
    }
}

async fn match_par2<'a>(
    client: &Client,
    cache: &Cache,
    progress: &Progress,
    par2: &'a [moss_par2::File],
    segments: &[nzb::Segment],
    first: &Body,
) -> Result<Option<&'a moss_par2::File>, PlanError> {
    if par2.is_empty() || first.offset != 0 {
        return Ok(None);
    }
    const NEED: usize = 16 << 10;
    let target = usize::try_from(first.file_size).unwrap_or(NEED).min(NEED);
    let hash = if first.data.len() >= target {
        moss_par2::hash_16k(&first.data)
    } else {
        let mut prefix = Vec::with_capacity(target);
        prefix.extend_from_slice(&first.data);
        for seg in segments.iter().skip(1) {
            if prefix.len() >= target {
                break;
            }
            let expected = prefix.len() as u64;
            let Some(body) = fetch_segment(client, cache, progress, seg, Some(expected)).await?
            else {
                return Ok(None);
            };
            prefix.extend_from_slice(&body.data);
        }
        if prefix.len() < target {
            return Ok(None);
        }
        moss_par2::hash_16k(&prefix)
    };
    let decoded = u128::from(first.file_size);
    // 95-100% size guard against decoded yEnc file size.
    Ok(par2.iter().find(|f| {
        f.hash_16k == hash
            && f.length <= first.file_size
            && u128::from(f.length) * 100 >= decoded * 95
    }))
}

/// How a posted file takes part, by its name and its first bytes (when they are known).
pub(crate) fn kind_of(name: &str, head: Option<&[u8]>) -> Kind {
    match (names::classify(name), head) {
        (Kind::Par2, _) => Kind::Par2,
        (kind, None) => kind,
        (kind, Some(head)) => match (kind, detect(head)) {
            (kind @ Kind::Rar { .. }, Some(Format::Rar4 | Format::Rar5)) => kind,
            (Kind::Rar { .. }, _) => Kind::Plain,
            (Kind::Plain, Some(Format::Rar4 | Format::Rar5)) => Kind::Rar {
                set: String::new(),
                volume: u32::MAX,
            },
            (Kind::Plain, Some(Format::SevenZip)) => Kind::SevenZip {
                set: name.to_ascii_lowercase(),
                volume: 0,
            },
            (kind, _) => kind,
        },
    }
}

#[allow(clippy::too_many_arguments)]
async fn build_layout(
    client: &Client,
    cache: &Cache,
    progress: &Progress,
    name: &str,
    nzb_segments: &[nzb::Segment],
    first: Body,
    par2_length: Option<u64>,
    gap: bool,
    archive: bool,
) -> Result<Arc<Layout>, PlanError> {
    let n = nzb_segments.len() as u64;
    if n == 0 {
        return Err(lacks(name));
    }
    let part = first.data.len() as u64;
    let total = first.file_size;
    let last = total
        .checked_sub(part * (n - 1))
        .filter(|&last| first.offset == 0 && last > 0 && last <= part);
    let complete = |end: u64| end == total || par2_length == Some(end) || (archive && end > total);
    let mut short = gap || first.total.is_some_and(|t| u64::from(t) > n);
    let tail = usize::try_from(n - 1).expect("segment count came from a slice");

    let build_uniform = |last_size: u64, trusted: bool| -> Result<Arc<Layout>, PlanError> {
        let segments = nzb_segments
            .iter()
            .enumerate()
            .map(|(i, seg)| Segment {
                message_id: seg.id.clone(),
                size: if (i as u64) + 1 == n { last_size } else { part },
                begin: trusted.then_some((i as u64) * part),
                alternates: seg.alternates.clone(),
            })
            .collect();
        Layout::new(segments)
            .map(Arc::new)
            .map_err(|e| PlanError::refused_in(name, e.to_string()))
    };

    match last {
        Some(last_size) if n == 1 => build_uniform(last_size, true),
        _ if n > 1 && first.offset == 0 && (last.is_some() || archive || par2_length.is_some()) => {
            match (
                last,
                fetch_segment(client, cache, progress, &nzb_segments[tail], None).await?,
            ) {
                (Some(last_size), Some(b))
                    if b.offset == part * (n - 1) && b.data.len() as u64 == last_size =>
                {
                    build_uniform(last_size, true)
                }
                (Some(last_size), None) => build_uniform(last_size, false),
                (_, Some(b))
                    if b.offset == part * (n - 1)
                        && (1..=part).contains(&(b.data.len() as u64))
                        && b.offset + b.data.len() as u64 > total
                        && complete(b.offset + b.data.len() as u64) =>
                {
                    tracing::debug!(file = name, claimed = total, "posted size disproved");
                    build_uniform(b.data.len() as u64, true)
                }
                (_, b) => {
                    if (archive || par2_length.is_some())
                        && b.is_some_and(|b| b.offset + b.data.len() as u64 > total)
                    {
                        short = gap;
                    }
                    measure(client, cache, progress, name, nzb_segments, complete, short).await
                }
            }
        }
        _ => measure(client, cache, progress, name, nzb_segments, complete, short).await,
    }
}

async fn measure(
    client: &Client,
    cache: &Cache,
    progress: &Progress,
    name: &str,
    nzb_segments: &[nzb::Segment],
    complete: impl Fn(u64) -> bool,
    short: bool,
) -> Result<Arc<Layout>, PlanError> {
    if short {
        return Err(lacks(name));
    }
    let bodies: Vec<Result<Option<Body>, PlanError>> = stream::iter(0..nzb_segments.len())
        .map(|i| fetch_segment(client, cache, progress, &nzb_segments[i], None))
        .buffered(CONCURRENCY)
        .collect()
        .await;

    let mut segments = Vec::with_capacity(nzb_segments.len());
    let mut end = 0u64;
    let mut lost = false;
    let fail = |lost: bool| if lost { missing(name) } else { lacks(name) };

    for (seg, body) in nzb_segments.iter().zip(bodies) {
        let Some(body) = body? else {
            lost = true;
            continue;
        };
        let (mut offset, mut len) = (body.offset, body.data.len() as u64);
        if offset != end {
            if let Some(b) = fetch_segment(client, cache, progress, seg, Some(end)).await? {
                (offset, len) = (b.offset, b.data.len() as u64);
            }
        }
        if offset != end && offset + len <= end {
            tracing::debug!(file = name, "dropped a segment that repeats earlier bytes");
            continue;
        }
        if offset != end {
            return Err(fail(lost));
        }
        end += len;
        segments.push(Segment {
            message_id: seg.id.clone(),
            size: len,
            begin: Some(offset),
            alternates: seg.alternates.clone(),
        });
    }
    if !complete(end) {
        return Err(fail(lost));
    }
    Layout::new(segments)
        .map(Arc::new)
        .map_err(|e| PlanError::refused_in(name, e.to_string()))
}

/// A file found in a post, before it is known whether it is worth importing.
pub(crate) trait Found {
    fn path(&self) -> &[String];
    fn size(&self) -> u64;

    /// Whether it is media a library takes.
    fn is_media(&self) -> bool {
        self.path()
            .last()
            .and_then(|name| names::media_kind(name))
            .is_some()
    }
}

impl Found for PlannedEntry {
    fn path(&self) -> &[String] {
        &self.path
    }

    fn size(&self) -> u64 {
        self.source.len()
    }
}

/// Leaves out the blocked files and the samples.
pub(crate) fn filter_entries<E: Found>(entries: Vec<E>, blocklist: &[String]) -> Vec<E> {
    let video_size = |e: &E| {
        e.path()
            .last()
            .filter(|n| names::is_video(n))
            .map(|_| e.size())
    };
    let largest = entries.iter().filter_map(video_size).max().unwrap_or(0);
    entries
        .into_iter()
        .filter(|entry| {
            let Some((file, dirs)) = entry.path().split_last() else {
                return false;
            };
            if names::is_blocked(file, blocklist) {
                return false;
            }
            let Some(size) = video_size(entry) else {
                return true;
            };
            let in_sample_dir = dirs
                .iter()
                .any(|d| d.eq_ignore_ascii_case("sample") || d.eq_ignore_ascii_case("samples"));
            let stem = file.rsplit_once('.').map_or(file.as_str(), |(s, _)| s);
            let small = size.saturating_mul(SAMPLE_FRACTION) < largest;
            !(in_sample_dir || (names::is_sample(stem) && small))
        })
        .collect()
}

pub(crate) fn only_nested_nzbs<E: Found>(entries: &[E], blocklist: &[String]) -> bool {
    let mut saw_nzb = false;
    for entry in entries {
        let Some(name) = entry.path().last() else {
            continue;
        };
        if names::is_blocked(name, blocklist) {
            continue;
        }
        if !names::is_nzb(name) {
            return false;
        }
        saw_nzb = true;
    }
    saw_nzb
}

async fn check_articles(
    client: &Client,
    progress: &Progress,
    entries: Vec<PlannedEntry>,
    percent: u8,
) -> Result<Vec<PlannedEntry>, PlanError> {
    let mut segments: Vec<&Segment> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let uses: Vec<Vec<usize>> = entries
        .iter()
        .map(|entry| {
            let mut used = Vec::new();
            for seg in entry.source.segments() {
                let idx = *index.entry(seg.message_id.clone()).or_insert_with(|| {
                    segments.push(seg);
                    segments.len() - 1
                });
                if used.last() != Some(&idx) {
                    used.push(idx);
                }
            }
            used
        })
        .collect();

    let fatal: HashSet<usize> = entries
        .iter()
        .zip(&uses)
        .filter(|(e, _)| e.is_media())
        .flat_map(|(_, used)| used.iter().copied())
        .collect();

    let mut probes = names::sample(segments.len(), percent);
    for (i, seg) in segments.iter().enumerate() {
        if seg.message_id.is_empty() && seg.alternates.is_empty() {
            probes.push(i);
        }
    }
    probes.sort_unstable();
    probes.dedup();

    let media_count = entries.iter().filter(|e| e.is_media()).count();
    progress.enter(Step::Checking, probes.len() + 2 * media_count);

    let mut missed = stat_all(client, progress, &segments, &probes, &fatal).await?;
    if !missed.is_empty() && missed.is_disjoint(&fatal) {
        let probed: HashSet<usize> = probes.into_iter().collect();
        let more: Vec<usize> = uses
            .iter()
            .flat_map(|u| {
                let n = u.len();
                names::spread(n, 1, 1, 2 + n / 100)
                    .into_iter()
                    .map(|s| u[s])
            })
            .filter(|k| !probed.contains(k))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        missed.extend(stat_all(client, progress, &segments, &more, &fatal).await?);
    }

    let mut kept = Vec::with_capacity(entries.len());
    let mut dropped = None;
    for (entry, used) in entries.into_iter().zip(&uses) {
        if !used.iter().any(|k| missed.contains(k)) {
            kept.push(entry);
            continue;
        }
        let name = entry.path.join("/");
        if entry.is_media() {
            return Err(missing(&name));
        }
        tracing::warn!(
            file = %name,
            reason = "articles missing on every provider",
            "dropping file"
        );
        dropped.get_or_insert_with(|| missing(&name));
    }

    let has_playable = kept.iter().any(Found::is_media);
    if kept.is_empty() || !has_playable {
        return Err(dropped.unwrap_or_else(|| PlanError::refused(NOTHING_PLAYABLE)));
    }
    Ok(kept)
}

async fn stat_all(
    client: &Client,
    progress: &Progress,
    segments: &[&Segment],
    probes: &[usize],
    fatal: &HashSet<usize>,
) -> Result<HashSet<usize>, PlanError> {
    let mut pending = stream::iter(probes.iter().copied().enumerate().map(
        |(pos, idx)| async move {
            let found = stat_segment(client, progress, segments[idx]).await;
            (pos, idx, found)
        },
    ))
    .buffer_unordered(CONCURRENCY);

    let mut missed = HashSet::new();
    let mut inconclusive: Option<(usize, PlanError)> = None;
    while let Some((pos, idx, found)) = pending.next().await {
        match found {
            Ok(true) => {}
            Ok(false) => {
                missed.insert(idx);
                if fatal.contains(&idx) {
                    return Ok(missed);
                }
            }
            Err(err) => {
                if inconclusive.as_ref().is_none_or(|(first, _)| pos < *first) {
                    inconclusive = Some((pos, err));
                }
            }
        }
    }
    if let Some((_, err)) = inconclusive {
        return Err(err);
    }
    Ok(missed)
}

pub(crate) type Signature = fn(&[u8]) -> bool;

/// The bytes to read from the start of a media file, and whether they are its type's.
pub(crate) fn signature(name: &str) -> Option<(u64, Signature)> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mkv" | "mk3d" | "mka" | "webm" => (4, |b| b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])),
        "mp4" | "m4v" | "mov" | "m4a" | "m4b" => (8, |b| {
            b.len() == 8 && {
                let size = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                (size >= 8 || size <= 1) && b[4..].iter().all(|c| (0x20..=0x7E).contains(c))
            }
        }),
        "ts" => (189, |b| b.len() == 189 && b[0] == 0x47 && b[188] == 0x47),
        "m2ts" | "mts" => (197, |b| b.len() == 197 && b[4] == 0x47 && b[196] == 0x47),
        _ => return None,
    })
}

async fn verify_ready(
    client: &Arc<Client>,
    cache: &Arc<Cache>,
    budget: &Budget,
    progress: &Progress,
    entries: &[PlannedEntry],
) -> Result<(), PlanError> {
    let media_entries: Vec<&PlannedEntry> = entries.iter().filter(|e| e.is_media()).collect();
    progress.enter(Step::Verifying, 2 * media_entries.len());

    let checks: Vec<Result<(), PlanError>> = stream::iter(0..media_entries.len())
        .map(|i| check_ready(client, cache, budget, progress, media_entries[i]))
        .buffered(CONCURRENCY)
        .collect()
        .await;
    for res in checks {
        res?;
    }
    Ok(())
}

async fn check_ready(
    client: &Arc<Client>,
    cache: &Arc<Cache>,
    budget: &Budget,
    progress: &Progress,
    entry: &PlannedEntry,
) -> Result<(), PlanError> {
    let name = entry.path.join("/");
    let mut reader = match &entry.source {
        Source::Plain { layout } => SourceReader::Plain(Box::new(
            SegmentReader::new(
                Arc::clone(client),
                Arc::clone(layout),
                ReaderOpts::probe(),
                budget.clone(),
            )
            .with_cache(Arc::clone(cache)),
        )),
        Source::Member { volumes, member } => SourceReader::Member(
            MemberReader::new(
                Arc::clone(client),
                volumes,
                member,
                ReaderOpts::probe(),
                budget.clone(),
            )
            .map_err(|e| PlanError::refused_in(&name, e.to_string()))?
            .with_cache(Arc::clone(cache)),
        ),
    };

    if let Some((need, valid)) = signature(&name) {
        let len = entry.source.len().min(need);
        reader.set_end(len);
        progress.request();
        let mut head = vec![0u8; usize::try_from(len).unwrap_or(0)];
        let read_res = async {
            reader.seek(SeekFrom::Start(0)).await?;
            let mut filled = 0;
            while filled < head.len() {
                let n = reader.read(&mut head[filled..]).await?;
                if n == 0 {
                    break;
                }
                filled += n;
            }
            head.truncate(filled);
            Ok::<_, io::Error>(())
        }
        .await;
        progress.answer();
        read_res.map_err(archive::io_to_plan_error)?;
        if !valid(&head) {
            let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
            return Err(PlanError::refused_in(
                &name,
                format!("not a valid {ext} file"),
            ));
        }
    }

    let size = entry.source.len();
    if size > 0 {
        reader.set_end(size);
        progress.request();
        let mut byte = [0u8; 1];
        let read_res = async {
            reader.seek(SeekFrom::Start(size - 1)).await?;
            reader.read_exact(&mut byte).await?;
            Ok::<_, io::Error>(())
        }
        .await;
        progress.answer();
        read_res.map_err(archive::io_to_plan_error)?;
    }
    Ok(())
}

/// Plans `nzb` into playable [`PlannedFile`]s and a [`Release`] record.
///
/// Fetches first articles, recovers PAR2 filenames (16 KB MD5 with 95-100% decoded size
/// guard), scores & deobfuscates names using `release`, resolves exact yEnc segment
/// layouts (preserving `alternates`), expands stored RAR/7z/split sets, filters samples
/// and blocked files, verifies segment availability via STAT per `rules`, and checks
/// media container signatures.
pub async fn plan(
    client: &Arc<Client>,
    nzb: &Nzb,
    release: &str,
    rules: &Rules,
    progress: &Progress,
) -> Result<ImportPlan, PlanError> {
    if nzb.files.is_empty() {
        return Err(PlanError::refused("NZB contains no files."));
    }

    let cache = Arc::new(Cache::new(PROBE_CACHE_BYTES));
    let budget = Budget::new(PROBE_BUDGET_BYTES);
    let keys = Keys::new(&Passwords::of_nzb(nzb).and(&rules.passwords));
    let probe = archive::Probe {
        client,
        cache: &cache,
        budget: &budget,
        keys: &keys,
        blocklist: &rules.blocklist,
        progress,
    };

    let data_files: Vec<_> = nzb
        .files
        .iter()
        .filter(|f| names::classify(f.name()) != Kind::Par2)
        .collect();
    let est_rest = data_files.iter().filter(|f| f.segments.len() > 1).count()
        + estimate_checks(
            data_files.iter().map(|f| f.segments.len()).sum(),
            data_files
                .iter()
                .filter(|f| names::media_kind(f.name()).is_some())
                .count()
                .max(1),
            rules.check_percent,
        );

    progress.enter(Step::Headers, nzb.files.len() + est_rest);
    let firsts: Vec<Result<Option<Body>, PlanError>> = stream::iter(0..nzb.files.len())
        .map(|i| {
            let file = &nzb.files[i];
            let client = Arc::clone(client);
            let cache = Arc::clone(&cache);
            async move {
                match file.segments.first() {
                    Some(seg) => fetch_segment(&client, &cache, progress, seg, Some(0)).await,
                    None => Ok(None),
                }
            }
        })
        .buffered(CONCURRENCY)
        .collect()
        .await;
    let firsts: Vec<Option<Body>> = firsts.into_iter().collect::<Result<Vec<_>, _>>()?;

    progress.enter(Step::Par2, est_rest);
    let par2_files = read_par2(client, &cache, progress, nzb, &firsts).await?;
    let release_record = build_release(client, &cache, progress, nzb, &firsts).await;

    let mut inputs = Vec::with_capacity(nzb.files.len());
    for (file, first) in nzb.files.iter().zip(firsts) {
        if names::classify(file.name()) == Kind::Par2 {
            inputs.push(Input {
                name: file.name().to_owned(),
                kind: Kind::Par2,
                segments: file.segments.clone(),
                first,
                par2_length: None,
            });
            continue;
        }
        let matched = match first.as_ref() {
            Some(b) => match_par2(client, &cache, progress, &par2_files, &file.segments, b).await?,
            None => None,
        };
        let par2_name = matched.map(|f| f.name.as_str());
        let yenc_name = first.as_ref().and_then(|b| b.name.as_deref());
        let (chosen, origin) = names::pick_name(par2_name, file.name(), yenc_name);
        let name = chosen.to_owned();
        let kind = kind_of(&name, first.as_ref().map(|b| b.data.as_ref()));
        let par2_length = if origin == NameOrigin::Par2 {
            matched.map(|f| f.length)
        } else {
            None
        };
        inputs.push(Input {
            name,
            kind,
            segments: file.segments.clone(),
            first,
            par2_length,
        });
    }

    let wanted: Vec<usize> = (0..inputs.len())
        .filter(|&i| match inputs[i].kind {
            Kind::Par2 => false,
            Kind::Plain => !names::is_blocked(&inputs[i].name, &rules.blocklist),
            _ => true,
        })
        .collect();

    let wanted_media = wanted
        .iter()
        .filter(|&&i| names::media_kind(&inputs[i].name).is_some())
        .count()
        .max(1);
    let wanted_segments: usize = wanted.iter().map(|&i| inputs[i].segments.len()).sum();
    let downstream = estimate_checks(wanted_segments, wanted_media, rules.check_percent);
    progress.enter(
        Step::Layouts,
        wanted
            .iter()
            .filter(|&&i| inputs[i].segments.len() > 1)
            .count()
            + downstream,
    );

    let cache_ref = &cache;
    let layout_results: Vec<Result<Arc<Layout>, PlanError>> = stream::iter(0..wanted.len())
        .map(|idx| {
            let i = wanted[idx];
            let input = &inputs[i];
            let gap = nzb.files[i].gap;
            let is_archive = matches!(input.kind, Kind::Rar { .. });
            async move {
                let Some(first) = input.first.clone() else {
                    return Err(match input.segments.first() {
                        Some(seg) => {
                            match fetch_segment(client, cache_ref, progress, seg, None).await? {
                                Some(b) if b.offset != 0 => lacks(&input.name),
                                _ => missing(&input.name),
                            }
                        }
                        None => lacks(&input.name),
                    });
                };
                build_layout(
                    client,
                    cache_ref,
                    progress,
                    &input.name,
                    &input.segments,
                    first,
                    input.par2_length,
                    gap,
                    is_archive,
                )
                .await
            }
        })
        .buffered(CONCURRENCY)
        .collect()
        .await;

    let mut volumes: BTreeMap<usize, Volume> = BTreeMap::new();
    let mut dropped_missing: Option<PlanError> = None;
    for (&i, res) in wanted.iter().zip(layout_results) {
        match res {
            Ok(layout) => {
                volumes.insert(i, Volume::from_layout(inputs[i].name.clone(), layout));
            }
            Err(err @ PlanError::Refused(_))
                if inputs[i].kind == Kind::Plain
                    && names::media_kind(&inputs[i].name).is_none() =>
            {
                tracing::warn!(file = %inputs[i].name, reason = %err, "dropping file");
                dropped_missing.get_or_insert(err);
            }
            Err(err) => return Err(err),
        }
    }

    let mut sets: BTreeMap<(u8, String), Vec<(u32, usize)>> = BTreeMap::new();
    let mut entries: Vec<PlannedEntry> = Vec::new();
    for &i in &wanted {
        match &inputs[i].kind {
            Kind::Rar { set, volume } => {
                sets.entry((0, set.clone())).or_default().push((*volume, i));
            }
            Kind::SevenZip { set, volume } => {
                sets.entry((1, set.clone())).or_default().push((*volume, i));
            }
            Kind::Split { set, volume } => {
                sets.entry((2, set.clone())).or_default().push((*volume, i));
            }
            Kind::Par2 => {}
            Kind::Plain => {
                if let Some(vol) = volumes.remove(&i) {
                    let path = names::path_of(&vol.name);
                    if !path.is_empty() {
                        if let Some(layout) = vol.layout_volumes.into_iter().next() {
                            entries.push(PlannedEntry {
                                path,
                                source: Source::Plain { layout },
                            });
                        }
                    }
                }
            }
        }
    }

    progress.enter(Step::Archives, sets.len() + downstream);
    for ((kind, _), mut members) in sets {
        members.sort_unstable();
        let numbers: Vec<u32> = members.iter().map(|(n, _)| *n).collect();
        let vols: Vec<Volume> = members
            .iter()
            .filter_map(|(_, i)| volumes.remove(i))
            .collect();
        let found = match kind {
            0 => archive::rar_set(&vols, probe).await?,
            1 => archive::sevenzip_set(&vols, &numbers, probe).await?,
            _ => archive::split_set(vols, &numbers)?.into_iter().collect(),
        };
        entries.extend(archive::expand(found, 1, probe).await?);
    }

    if only_nested_nzbs(&entries, &rules.blocklist) {
        return Err(PlanError::refused(ONLY_NZB));
    }

    let mut entries = filter_entries(entries, &rules.blocklist);
    let has_playable = entries.iter().any(Found::is_media);
    if entries.is_empty() || !has_playable {
        let sealed = entries.iter().find(|e| archive::is_sealed_archive(e));
        return Err(dropped_missing
            .or_else(|| sealed.map(|e| archive::sealed_error(&e.path.join("/"))))
            .unwrap_or_else(|| PlanError::refused(NOTHING_PLAYABLE)));
    }

    let mut paths: Vec<Vec<String>> = entries.iter().map(|e| e.path.clone()).collect();
    names::deobfuscate(&mut paths, release);
    names::dedup_paths(&mut paths);
    for (entry, path) in entries.iter_mut().zip(paths) {
        entry.path = path;
    }

    let entries = check_articles(client, progress, entries, rules.check_percent).await?;
    verify_ready(client, &cache, &budget, progress, &entries).await?;

    progress.enter(Step::Saving, 0);
    let files = entries
        .into_iter()
        .map(|entry| PlannedFile {
            path: entry.path.join("/"),
            source: entry.source,
        })
        .collect();

    Ok(ImportPlan {
        files,
        release: release_record,
        passwords: keys.opened(),
    })
}
