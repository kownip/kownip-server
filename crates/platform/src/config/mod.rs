//! What a KOWNIP_* setting is, and the settings and defaults the crates name.
//! The list of every setting, the configuration and its loader are in
//! moss-config.

mod check;
pub mod discovery;
pub mod jellyfin;
mod list;
pub mod nfs;
pub mod publicurl;
mod setting;
pub mod tls;

use std::path::Path;

use thiserror::Error;

use crate::timestamp::{Duration, HOUR};

pub use check::{BoxFuture, SettingsCheck};
pub use list::Settings;
pub use setting::{env_name, sentence, Resolved, Rule, Setting, SettingType, SettingValue, Source};

/// The memory vod may keep parsed media files in, in bytes
/// (KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES): 1 GiB.
pub const DEFAULT_MEDIA_CACHE_BYTES: i64 = 1 << 30;

/// The stored log's size cap in MB (KOWNIP_LOGS_MAX_SIZE_MB).
pub const DEFAULT_LOGS_MAX_SIZE_MB: i64 = 256;
/// How long debug and trace rows are kept (KOWNIP_LOGS_MAX_AGE_LOW).
pub const DEFAULT_LOGS_MAX_AGE_LOW: Duration = Duration(2 * 24 * HOUR.nanos());
/// How long info and request rows are kept (KOWNIP_LOGS_MAX_AGE_NORMAL).
pub const DEFAULT_LOGS_MAX_AGE_NORMAL: Duration = Duration(14 * 24 * HOUR.nanos());
/// How long warnings, errors and panics are kept (KOWNIP_LOGS_MAX_AGE_HIGH).
pub const DEFAULT_LOGS_MAX_AGE_HIGH: Duration = Duration(90 * 24 * HOUR.nanos());
/// The settings key of the debug logging window.
pub const LOGS_DEBUG_UNTIL: &str = "KOWNIP_LOGS_DEBUG_UNTIL";

/// The log folder when `KOWNIP_SERVER_LOG_DIR` is unset: `logs` in the data
/// directory.
pub fn default_log_dir(data_dir: &str) -> String {
    Path::new(data_dir)
        .join("logs")
        .to_string_lossy()
        .into_owned()
}

/// The sign-in session lifetime, renewed by activity.
pub const DEFAULT_AUTH_SESSION_TTL: Duration = Duration(720 * HOUR.nanos());
/// The hard cap on a sign-in session, counted from sign-in.
pub const DEFAULT_AUTH_SESSION_MAX_AGE: Duration = Duration(2160 * HOUR.nanos());

/// A configuration problem. Several validation problems are joined with a
/// newline, as Go's `errors.Join` renders them.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct Error(String);

impl Error {
    /// An error with `message`.
    pub fn msg(message: impl Into<String>) -> Self {
        Error(message.into())
    }

    /// The message, for callers that need to match on it.
    pub fn message(&self) -> &str {
        &self.0
    }

    /// One error of several, or none.
    pub fn join(errors: Vec<Error>) -> Option<Error> {
        if errors.is_empty() {
            return None;
        }
        Some(Error(
            errors
                .into_iter()
                .map(|e| e.0)
                .collect::<Vec<_>>()
                .join("\n"),
        ))
    }
}

/// Which ways to sign in are on (`KOWNIP_ACCOUNTS_SIGNIN_METHODS`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SigninMethods {
    /// Passwords and passkeys.
    #[default]
    Both,
    /// Passwords only: no passkey sign-in and no new passkeys.
    Password,
    /// Passkeys only: password sign-in is refused while passkeys can work.
    Passkey,
}

impl SigninMethods {
    /// The setting's text form; None for an unknown value.
    pub fn parse(raw: &str) -> Option<SigninMethods> {
        match raw.trim() {
            "both" => Some(SigninMethods::Both),
            "password" => Some(SigninMethods::Password),
            "passkey" => Some(SigninMethods::Passkey),
            _ => None,
        }
    }

    /// The setting's text form.
    pub fn as_str(self) -> &'static str {
        match self {
            SigninMethods::Both => "both",
            SigninMethods::Password => "password",
            SigninMethods::Passkey => "passkey",
        }
    }
}

/// What the sign-in page shows beside the form (`KOWNIP_SIGNIN_ARTWORK`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SigninArtwork {
    /// The forest photo that ships with the web app.
    #[default]
    Forest,
    /// Posters from the library, served on `/images/signin/{slot}`.
    Posters,
}

impl SigninArtwork {
    /// The setting's text form; None for an unknown value.
    pub fn parse(raw: &str) -> Option<SigninArtwork> {
        match raw.trim() {
            "forest" => Some(SigninArtwork::Forest),
            "posters" => Some(SigninArtwork::Posters),
            _ => None,
        }
    }

    /// The setting's text form.
    pub fn as_str(self) -> &'static str {
        match self {
            SigninArtwork::Forest => "forest",
            SigninArtwork::Posters => "posters",
        }
    }
}
