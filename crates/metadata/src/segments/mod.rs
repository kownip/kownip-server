//! Media segments: intro, recap, credits, post-credits scene and preview spans
//! of a video file, so clients can offer "Skip intro" and wait for the last
//! credits block before autoplay.
//!
//! Every source writes raw candidates to `segment_sources` ([`store`]); the
//! [`resolve`] step picks one set per file and writes it to `media_segments`.
//! Both tables are keyed by a [`content_key`] (size and probed duration), not
//! by the file version, so a remount that changes the inode does not make
//! every segment stale.
//!
//! Sources here: chapter marks from the stored probe ([`chapters`]); the
//! IntroDB export ([`introdb`]) and a Plex database ([`plex`]), both dev tools
//! that feed the gold set; and the evaluation harness ([`eval`]) that scores a
//! source against that gold set.

pub mod cache;
pub mod chapters;
pub mod check;
pub mod community;
pub mod detect;
pub mod eval;
pub mod governor;
pub mod http;
pub mod introdb;
pub mod plex;
pub mod resolve;
pub mod scope;
pub mod store;
pub mod tasks;

#[cfg(test)]
mod community_tests;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod tasks_tests;
#[cfg(test)]
mod tests;

/// Edges closer than this count as the same edge (agreement, gold set).
pub const AGREE_MS: i64 = 5_000;

/// The kind of a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Intro,
    Recap,
    Credits,
    PostCredits,
    Preview,
}

impl Kind {
    /// Every kind, in display order.
    pub const ALL: [Kind; 5] = [
        Kind::Intro,
        Kind::Recap,
        Kind::Credits,
        Kind::PostCredits,
        Kind::Preview,
    ];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Intro => "intro",
            Kind::Recap => "recap",
            Kind::Credits => "credits",
            Kind::PostCredits => "post_credits",
            Kind::Preview => "preview",
        }
    }

    /// Parses a stored name.
    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// Where a candidate came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
    /// An admin edit.
    Manual,
    /// A named chapter mark in the file.
    Chapter,
    Introdb,
    Theintrodb,
    Aniskip,
    /// A Plex database marker. Tuning input only: never resolved.
    Plex,
    /// Native detection: audio fingerprints.
    Fingerprint,
    /// Native detection: frame hashes, black frames.
    Visual,
    /// Native detection: subtitle timing.
    Subtitle,
}

impl Source {
    /// Every source.
    pub const ALL: [Source; 9] = [
        Source::Manual,
        Source::Chapter,
        Source::Introdb,
        Source::Theintrodb,
        Source::Aniskip,
        Source::Plex,
        Source::Fingerprint,
        Source::Visual,
        Source::Subtitle,
    ];

    /// The stored name.
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Manual => "manual",
            Source::Chapter => "chapter",
            Source::Introdb => "introdb",
            Source::Theintrodb => "theintrodb",
            Source::Aniskip => "aniskip",
            Source::Plex => "plex",
            Source::Fingerprint => "fingerprint",
            Source::Visual => "visual",
            Source::Subtitle => "subtitle",
        }
    }

    /// Parses a stored name.
    pub fn parse(s: &str) -> Option<Source> {
        Source::ALL.into_iter().find(|v| v.as_str() == s)
    }

    /// Native detection from the file's own audio, picture or subtitles.
    pub fn is_detection(self) -> bool {
        matches!(
            self,
            Source::Fingerprint | Source::Visual | Source::Subtitle
        )
    }

    /// A community database.
    pub fn is_community(self) -> bool {
        matches!(self, Source::Introdb | Source::Theintrodb | Source::Aniskip)
    }
}

/// One candidate span from one source.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub source: Source,
    pub kind: Kind,
    pub start_ms: i64,
    /// `None` = to the end of the file.
    pub end_ms: Option<i64>,
    /// The last credits block (autoplay waits for it).
    pub is_final: bool,
    /// 0 to 1.
    pub confidence: f64,
    /// Duration of the release the source timed, when the source says (AniSkip
    /// `episodeLength`, TheIntroDB `duration_ms`).
    pub ref_duration_ms: Option<i64>,
    /// Source-specific JSON.
    pub detail: Option<String>,
}

impl Candidate {
    /// A candidate with no final flag, reference duration or detail.
    pub fn new(
        source: Source,
        kind: Kind,
        start_ms: i64,
        end_ms: Option<i64>,
        confidence: f64,
    ) -> Candidate {
        Candidate {
            source,
            kind,
            start_ms,
            end_ms,
            is_final: false,
            confidence,
            ref_duration_ms: None,
            detail: None,
        }
    }

    /// The end, with "to the end of the file" resolved to `duration_ms`.
    pub fn end_or(&self, duration_ms: i64) -> i64 {
        self.end_ms.unwrap_or(duration_ms)
    }
}

/// One resolved segment of a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub kind: Kind,
    pub start_ms: i64,
    pub end_ms: Option<i64>,
    pub is_final: bool,
    pub source: Source,
    pub confidence: f64,
    /// An admin edit no source overwrites.
    pub locked: bool,
}

/// The identity segments are keyed by: size and probed duration. Unlike the
/// file version it does not change when a FUSE remount changes the inode.
pub fn content_key(size: i64, duration_ms: i64) -> String {
    format!("{size}:{duration_ms}")
}
