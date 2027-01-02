//! Size limits of a quality, in MB per minute of runtime, and the check of a
//! release against them.

use serde::{Deserialize, Serialize};

/// The runtime used when a title has none: a film of 110 minutes.
pub const DEFAULT_RUNTIME_MINUTES: f64 = 110.0;

const BYTES_PER_MB: f64 = 1_048_576.0;

/// The size limits of one quality, in MB per minute of runtime.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SizeLimits {
    /// The smallest size that passes. 0 means no minimum.
    pub min: f64,
    /// The size that ranks first when two releases are otherwise equal.
    pub preferred: Option<f64>,
    /// The largest size that passes. `None` means no maximum.
    pub max: Option<f64>,
}

/// Why a set of limits is not valid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitsError {
    /// A number is negative, infinite or not a number.
    NotANumber,
    /// The minimum is above the preferred size or the maximum.
    MinAbove,
    /// The preferred size is above the maximum.
    PreferredAbove,
}

impl LimitsError {
    /// A stable code, for the API.
    pub fn code(self) -> &'static str {
        match self {
            LimitsError::NotANumber => "not_a_number",
            LimitsError::MinAbove => "min_above",
            LimitsError::PreferredAbove => "preferred_above",
        }
    }

    /// A short text for people.
    pub fn text(self) -> &'static str {
        match self {
            LimitsError::NotANumber => "A size must be a number of 0 or more.",
            LimitsError::MinAbove => "The minimum must not be above the preferred size or maximum.",
            LimitsError::PreferredAbove => "The preferred size must not be above the maximum.",
        }
    }
}

impl SizeLimits {
    /// Checks that the numbers are usable and in order.
    pub fn validate(&self) -> Result<(), LimitsError> {
        let ok = |v: f64| v.is_finite() && v >= 0.0;
        if !ok(self.min) || !self.preferred.is_none_or(ok) || !self.max.is_none_or(ok) {
            return Err(LimitsError::NotANumber);
        }
        if let Some(p) = self.preferred {
            if self.min > p {
                return Err(LimitsError::MinAbove);
            }
        }
        if let Some(m) = self.max {
            if self.min > m {
                return Err(LimitsError::MinAbove);
            }
            if self.preferred.is_some_and(|p| p > m) {
                return Err(LimitsError::PreferredAbove);
            }
        }
        Ok(())
    }
}

/// The runtime a release covers, in minutes: `episodes` times the runtime of
/// one, or [`DEFAULT_RUNTIME_MINUTES`] when that is not known.
pub fn total_minutes(runtime_minutes: Option<f64>, episodes: u32) -> f64 {
    let runtime = runtime_minutes
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(DEFAULT_RUNTIME_MINUTES);
    runtime * f64::from(episodes)
}

/// The result of a size check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeCheck {
    /// Inside the limits, or the size is not known.
    Pass,
    /// Below the minimum.
    TooSmall,
    /// Above the maximum.
    TooLarge,
}

/// Checks a release of `size_bytes` against `limits`.
///
/// `runtime_minutes` is the runtime of one episode or film; `None` counts as
/// [`DEFAULT_RUNTIME_MINUTES`]. A season pack of `episodes` episodes has
/// `episodes` times that runtime. An unknown size or number of episodes
/// passes: there is nothing to judge, and the file is checked after it is
/// downloaded. Both bounds are inclusive.
pub fn check_size(
    limits: &SizeLimits,
    size_bytes: Option<u64>,
    runtime_minutes: Option<f64>,
    episodes: Option<u32>,
) -> SizeCheck {
    let (Some(bytes), Some(episodes)) = (size_bytes, episodes.filter(|n| *n > 0)) else {
        return SizeCheck::Pass;
    };
    let per_minute = bytes as f64 / BYTES_PER_MB / total_minutes(runtime_minutes, episodes);
    if per_minute < limits.min {
        SizeCheck::TooSmall
    } else if limits.max.is_some_and(|m| per_minute > m) {
        SizeCheck::TooLarge
    } else {
        SizeCheck::Pass
    }
}

/// How far a release is from the preferred size, in MB per minute (smaller is
/// closer). `None` when the quality has no preferred size or the size is not
/// known. Used to rank releases that are otherwise equal.
pub fn distance_from_preferred(
    limits: &SizeLimits,
    size_bytes: Option<u64>,
    runtime_minutes: Option<f64>,
    episodes: u32,
) -> Option<f64> {
    let preferred = limits.preferred?;
    let bytes = size_bytes?;
    let per_minute = bytes as f64 / BYTES_PER_MB / total_minutes(runtime_minutes, episodes);
    Some((per_minute - preferred).abs())
}
