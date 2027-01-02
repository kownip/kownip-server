//! The decision engine: one release in, the reasons to refuse it out.
//!
//! The checks run in groups, cheap first. The first group that refuses the
//! release ends the run, and every refusal of that group is returned, so a
//! person sees all the reasons of one kind together. The groups are:
//!
//! 1. **Parse**: the name could be read.
//! 2. **Content**: the quality is allowed, the format score reaches the
//!    profile's minimum, the size is inside the limits of the quality and
//!    under the largest size of any release, and the release profile terms
//!    (required and ignored) hold.
//! 3. **Source**: the release is not on the blocklist, its protocol is
//!    allowed, and a Usenet post is neither too new nor past the retention.
//! 4. **File**: the release is an upgrade over the file the title has (only
//!    when there is a file).
//!
//! Pure code: no I/O, no clock. A release says its own age; the caller says
//! what is on disk and on the blocklist.

use super::format::{Candidate, FormatSet};
use super::profile::Profile;
use super::quality::Quality;
use super::reason::Reason;
use super::size::{check_size, SizeCheck, SizeLimits};
use super::terms::TermSet;
use super::upgrade::{is_upgrade, Held, Propers};
use super::{parse, Junk, Parsed, Revision};

const BYTES_PER_MB: u64 = 1_048_576;
const MINUTES_PER_DAY: u64 = 24 * 60;

/// How a release is fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    /// A Usenet post.
    Usenet,
    /// A torrent.
    Torrent,
}

/// Limits that hold for every release, whatever its quality. 0 means no limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReleaseLimits {
    /// How old a Usenet post must be, in minutes.
    pub minimum_age_minutes: u32,
    /// How old a Usenet post may be, in days.
    pub retention_days: u32,
    /// The largest release, in MB.
    pub maximum_size_mb: u32,
}

/// The protocols a release may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Protocols {
    /// Usenet releases are allowed.
    pub usenet: bool,
    /// Torrents are allowed.
    pub torrent: bool,
}

impl Default for Protocols {
    fn default() -> Protocols {
        Protocols {
            usenet: true,
            torrent: true,
        }
    }
}

/// A release from an indexer, as the engine sees it.
#[derive(Debug, Clone)]
pub struct Release {
    /// The name as written.
    pub name: String,
    /// The name, parsed.
    pub parsed: Parsed,
    /// The size, when the feed says.
    pub size_bytes: Option<u64>,
    /// Flags the indexer set (`freeleech`, `internal`).
    pub flags: Vec<String>,
    /// The audio languages the indexer gives. They come before the name's.
    pub languages: Vec<String>,
    /// The languages that `MULTi` in the name stands for at this indexer
    /// ([`super::ORIGINAL`] is the title's own).
    pub multi_languages: Vec<String>,
    /// The torrent info hash, lower or upper case.
    pub info_hash: Option<String>,
    /// How the release is fetched.
    pub protocol: Protocol,
    /// The indexer's priority: 1 is first. Equal releases from a lower number win.
    pub indexer_priority: u8,
    /// Seeders of a torrent.
    pub seeders: Option<u32>,
    /// Peers of a torrent.
    pub peers: Option<u32>,
    /// Age of a Usenet post, in minutes.
    pub age_minutes: Option<u64>,
    /// How many episodes the release holds; a film is one. `None` for a pack
    /// whose season is not known: its size is then not judged.
    pub episode_count: Option<u32>,
}

impl Release {
    /// A release named `name`, parsed. Every other field is empty or default.
    pub fn new(name: &str, protocol: Protocol) -> Release {
        let parsed = parse(name);
        Release {
            name: name.to_string(),
            episode_count: parsed.episodes.count(),
            parsed,
            size_bytes: None,
            flags: Vec::new(),
            languages: Vec::new(),
            multi_languages: Vec::new(),
            info_hash: None,
            protocol,
            indexer_priority: 25,
            seeders: None,
            peers: None,
            age_minutes: None,
        }
    }

    fn candidate(&self) -> Candidate<'_> {
        Candidate {
            name: &self.name,
            parsed: &self.parsed,
            size_bytes: self.size_bytes,
            flags: &self.flags,
            languages: &self.languages,
            multi_languages: &self.multi_languages,
        }
    }
}

/// A release that failed before, and must not be taken again. The caller
/// passes the entries of the title that is wanted.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Blocked {
    /// The release name that failed.
    pub title: String,
    /// The info hash, for a torrent.
    pub info_hash: Option<String>,
}

impl Blocked {
    /// Whether `release` is this entry: a torrent with a hash is matched by
    /// hash, anything else by name (case does not matter).
    fn is(&self, release: &Release) -> bool {
        match (&release.info_hash, &self.info_hash) {
            (Some(a), Some(b)) if release.protocol == Protocol::Torrent => {
                a.eq_ignore_ascii_case(b)
            }
            _ => self.title.trim().eq_ignore_ascii_case(release.name.trim()),
        }
    }
}

/// Everything the engine needs to know about the title that is wanted.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The quality profile of the title.
    pub profile: &'a Profile,
    /// The custom formats that score a release for this title.
    pub formats: &'a FormatSet,
    /// The release profiles (required and ignored terms).
    pub terms: &'a TermSet,
    /// The global size limits per quality, in MB per minute. A quality with no entry has no limits.
    /// The profile's own `sizes` come first.
    pub limits: &'a [(Quality, SizeLimits)],
    /// The limits of every release.
    pub release_limits: ReleaseLimits,
    /// The protocols that are allowed.
    pub protocols: Protocols,
    /// The runtime of the film or of one episode. `None`: the default film runtime.
    pub runtime_minutes: Option<f64>,
    /// Earlier failures of this title.
    pub blocklist: &'a [Blocked],
    /// The file the title has now. `None`: nothing to upgrade.
    pub held: Option<Held>,
    /// What to do with propers and repacks.
    pub propers: Propers,
    /// The protocol that ranks first when releases are otherwise equal.
    pub preferred_protocol: Option<Protocol>,
    /// Whether a release with more indexer flags ranks first among otherwise equal releases.
    pub prefer_indexer_flags: bool,
    /// The title is anime: among otherwise equal releases, more episodes rank
    /// first (a batch beats one episode). Other shows rank fewer episodes first.
    pub anime: bool,
}

impl Context<'_> {
    /// The limits that apply to `quality`: the profile's own, else the global
    /// ones. `None`: no limits.
    pub(super) fn limits_of(&self, quality: Quality) -> Option<&SizeLimits> {
        self.profile
            .sizes
            .iter()
            .find(|s| s.quality == quality)
            .map(|s| &s.limits)
            .or_else(|| {
                self.limits
                    .iter()
                    .find(|(q, _)| *q == quality)
                    .map(|(_, l)| l)
            })
    }
}

/// Why a release was refused. A code is stable (clients may branch on it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RejectionCode {
    /// The name could not be read.
    UnableToParse,
    /// The quality is not allowed in the profile.
    QualityNotAllowed,
    /// The format score is below the profile's minimum.
    BelowMinimumScore,
    /// The size is below the minimum of its quality.
    BelowMinimumSize,
    /// The size is above the maximum of its quality.
    AboveMaximumSize,
    /// The size is above the largest size of any release.
    AboveSizeLimit,
    /// A release profile has required terms and the name has none of them.
    MustContainMissing,
    /// A release profile has an ignored term and the name has it.
    ContainsIgnoredTerm,
    /// The release failed before.
    Blocklisted,
    /// The delay profile does not allow the protocol.
    ProtocolNotAllowed,
    /// The Usenet post is newer than the minimum age.
    BelowMinimumAge,
    /// The Usenet post is older than the provider keeps it.
    PastRetention,
    /// The file the title has should stay. The reason is from the upgrade rules.
    Upgrade(Reason),
}

impl RejectionCode {
    /// The codes that are not upgrade codes.
    const OWN: [RejectionCode; 12] = [
        RejectionCode::UnableToParse,
        RejectionCode::QualityNotAllowed,
        RejectionCode::BelowMinimumScore,
        RejectionCode::BelowMinimumSize,
        RejectionCode::AboveMaximumSize,
        RejectionCode::AboveSizeLimit,
        RejectionCode::MustContainMissing,
        RejectionCode::ContainsIgnoredTerm,
        RejectionCode::Blocklisted,
        RejectionCode::ProtocolNotAllowed,
        RejectionCode::BelowMinimumAge,
        RejectionCode::PastRetention,
    ];

    /// Every code a release can be refused with, in the order of the groups.
    pub fn all() -> Vec<RejectionCode> {
        let mut all = RejectionCode::OWN.to_vec();
        all.extend(
            Reason::ALL
                .iter()
                .filter(|r| !r.accepts())
                .map(|r| RejectionCode::Upgrade(*r)),
        );
        all
    }

    /// The stable code, as it goes on the wire.
    pub fn code(self) -> &'static str {
        match self {
            RejectionCode::UnableToParse => "unable_to_parse",
            RejectionCode::QualityNotAllowed => "quality_not_allowed",
            RejectionCode::BelowMinimumScore => "below_minimum_score",
            RejectionCode::BelowMinimumSize => "below_minimum_size",
            RejectionCode::AboveMaximumSize => "above_maximum_size",
            RejectionCode::AboveSizeLimit => "above_size_limit",
            RejectionCode::MustContainMissing => "must_contain_missing",
            RejectionCode::ContainsIgnoredTerm => "contains_ignored_term",
            RejectionCode::Blocklisted => "blocklisted",
            RejectionCode::ProtocolNotAllowed => "protocol_not_allowed",
            RejectionCode::BelowMinimumAge => "below_minimum_age",
            RejectionCode::PastRetention => "past_retention",
            RejectionCode::Upgrade(reason) => reason.code(),
        }
    }
}

/// One refusal: a stable code and a text for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    /// The stable code.
    pub code: RejectionCode,
    /// What happened, in a sentence.
    pub text: String,
}

fn reject(code: RejectionCode, text: impl Into<String>) -> Rejection {
    Rejection {
        code,
        text: text.into(),
    }
}

/// The result for one release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// The quality read from the name.
    pub quality: Quality,
    /// The revision read from the name.
    pub revision: Revision,
    /// The sum of the scores of the matched formats, under the profile.
    pub score: i32,
    /// The ids of the custom formats the release matches.
    pub matched: Vec<String>,
    /// What the upgrade rules said, when there is a file to compare with and the earlier groups passed.
    pub upgrade: Option<Reason>,
    /// The refusals. Empty: the release is accepted.
    pub rejections: Vec<Rejection>,
}

impl Decision {
    /// Whether the release is accepted.
    pub fn accepted(&self) -> bool {
        self.rejections.is_empty()
    }
}

/// The format score of a name under `profile`, with the ids of the formats it
/// matches. Use it for a file the title has, so that file and a release are
/// scored on the same scale.
pub fn score_of(profile: &Profile, formats: &FormatSet, release: &Release) -> (i32, Vec<String>) {
    let matched: Vec<&str> = formats.matching(&release.candidate());
    (
        profile.format_score(&matched),
        matched.into_iter().map(String::from).collect(),
    )
}

/// Decides if `release` may be taken for the title in `ctx`.
pub fn decide(ctx: &Context<'_>, release: &Release) -> Decision {
    let parsed = &release.parsed;
    let mut decision = Decision {
        quality: parsed.quality,
        revision: parsed.revision,
        score: 0,
        matched: Vec::new(),
        upgrade: None,
        rejections: Vec::new(),
    };

    // Group 1: parse.
    if let Some(junk) = parsed.junk {
        decision.rejections.push(reject(
            RejectionCode::UnableToParse,
            match junk {
                Junk::Empty => "The release name has no letter or digit.",
                Junk::Obfuscated => "The release name is hashed or hidden.",
                Junk::Password => "The release asks for a password.",
            },
        ));
        return decision;
    }

    let (score, matched) = score_of(ctx.profile, ctx.formats, release);
    decision.score = score;
    decision.matched = matched;

    // Group 2: content.
    let content = &mut decision.rejections;
    if !ctx.profile.allows(parsed.quality) {
        content.push(reject(
            RejectionCode::QualityNotAllowed,
            format!(
                "{} is not allowed in the profile {}.",
                parsed.quality, ctx.profile.name
            ),
        ));
    }
    if !ctx.profile.score_allows(score) {
        content.push(reject(
            RejectionCode::BelowMinimumScore,
            format!(
                "The format score {score} is below the minimum {}.",
                ctx.profile.formats.min
            ),
        ));
    }
    if let Some(limits) = ctx.limits_of(parsed.quality) {
        match check_size(
            limits,
            release.size_bytes,
            ctx.runtime_minutes,
            release.episode_count,
        ) {
            SizeCheck::Pass => {}
            SizeCheck::TooSmall => content.push(reject(
                RejectionCode::BelowMinimumSize,
                format!(
                    "The size is below the minimum of {} MB per minute for {}.",
                    limits.min, parsed.quality
                ),
            )),
            SizeCheck::TooLarge => content.push(reject(
                RejectionCode::AboveMaximumSize,
                format!(
                    "The size is above the maximum of {} MB per minute for {}.",
                    limits.max.unwrap_or_default(),
                    parsed.quality
                ),
            )),
        }
    }
    let largest = ctx.release_limits.maximum_size_mb;
    if largest > 0
        && release
            .size_bytes
            .is_some_and(|bytes| bytes > u64::from(largest) * BYTES_PER_MB)
    {
        content.push(reject(
            RejectionCode::AboveSizeLimit,
            format!("The size is above the maximum of {largest} MB."),
        ));
    }
    let verdict = ctx.terms.check(&release.name);
    for (profile, terms) in verdict.missing {
        content.push(reject(
            RejectionCode::MustContainMissing,
            format!(
                "The name has none of the required terms of {profile}: {}.",
                terms.join(", ")
            ),
        ));
    }
    for (profile, terms) in verdict.ignored {
        content.push(reject(
            RejectionCode::ContainsIgnoredTerm,
            format!(
                "The name has an ignored term of {profile}: {}.",
                terms.join(", ")
            ),
        ));
    }
    if !decision.rejections.is_empty() {
        return decision;
    }

    // Group 3: source.
    if ctx.blocklist.iter().any(|b| b.is(release)) {
        decision.rejections.push(reject(
            RejectionCode::Blocklisted,
            "This release failed before and is on the blocklist.",
        ));
    }
    check_source(ctx, release, &mut decision.rejections);
    if !decision.rejections.is_empty() {
        return decision;
    }

    // Group 4: the file the title has.
    if let Some(file) = &ctx.held {
        let new = Held {
            quality: parsed.quality,
            revision: parsed.revision,
            format_score: score,
        };
        let reason = is_upgrade(ctx.profile, file, &new, ctx.propers);
        decision.upgrade = Some(reason);
        if !reason.accepts() {
            let text = match reason {
                Reason::FormatScoreNotHigher => format!(
                    "The format score {score} is not higher than the file's {}.",
                    file.format_score
                ),
                _ => reason.text().into(),
            };
            decision
                .rejections
                .push(reject(RejectionCode::Upgrade(reason), text));
        }
    }
    decision
}

/// Checks the protocol and, for a Usenet post, its age. A post without a date
/// passes.
fn check_source(ctx: &Context<'_>, release: &Release, rejections: &mut Vec<Rejection>) {
    let allowed = match release.protocol {
        Protocol::Usenet => ctx.protocols.usenet,
        Protocol::Torrent => ctx.protocols.torrent,
    };
    if !allowed {
        rejections.push(reject(
            RejectionCode::ProtocolNotAllowed,
            match release.protocol {
                Protocol::Usenet => "The delay profile does not allow Usenet.",
                Protocol::Torrent => "The delay profile does not allow torrents.",
            },
        ));
    }
    let (Protocol::Usenet, Some(age)) = (release.protocol, release.age_minutes) else {
        return;
    };
    let limits = ctx.release_limits;
    if age < u64::from(limits.minimum_age_minutes) {
        rejections.push(reject(
            RejectionCode::BelowMinimumAge,
            format!(
                "The post is {age} minutes old; the minimum is {}.",
                limits.minimum_age_minutes
            ),
        ));
    }
    if limits.retention_days > 0 && age > u64::from(limits.retention_days) * MINUTES_PER_DAY {
        rejections.push(reject(
            RejectionCode::PastRetention,
            format!(
                "The post is {} days old; the retention is {} days.",
                age / MINUTES_PER_DAY,
                limits.retention_days
            ),
        ));
    }
}
