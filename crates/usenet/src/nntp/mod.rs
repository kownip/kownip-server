// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/nntp/src/lib.rs at aef7af05. See LICENSES/infinidysk-MIT.txt.
//! NNTP client: yEnc article bodies from the configured Usenet providers.
//!
//! A [`Client`] holds one connection pool per [`Provider`]. Requests go to the primary
//! providers first (lowest [`Provider::priority`], least busy first within a level) and
//! move to the next provider when one misses the article (430, 423, 451), sends it
//! damaged or fails; backups are asked only after every primary. Each pool pipelines
//! requests, shrinks its connection limit when the provider refuses connects (502 "too
//! many connections" included) and regrows it every 5 s, and sits behind a circuit
//! breaker. Request slots are shared by all pools and handed out by [`Workload`]:
//! playback before probes before the download queue before health checks.

mod article;
mod breaker;
mod client;
mod connection;
mod downloads;
mod metrics;
mod missing;
mod pool;
mod resolve;
mod tls;

#[cfg(test)]
mod tests;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

pub use article::{Body, MAX_DECODED_LEN};
pub use client::{BodyOpts, BodySink, Client, ProviderState, Received, RepairFuture, RepairLookup};
pub use connection::Progress;
pub use metrics::{Metrics, NoMetrics, Outcome, Reason, Workload};

/// One Usenet provider account, from moss's client settings.
#[derive(Clone, Debug)]
pub struct Provider {
    /// Stable across settings edits (never holds the password), so a
    /// [`Client::replace`] keeps the account's connections counted together.
    pub key: String,
    pub host: String,
    pub port: u16,
    /// Implicit TLS with certificate and hostname verification.
    pub tls: bool,
    /// Empty: no login.
    pub user: String,
    pub secret: Secret,
    /// The account's connection limit; never exceeded.
    pub max_connections: usize,
    /// Connections kept open while idle, within `max_connections`.
    pub min_connections: usize,
    /// Lower is asked first; providers sharing a priority share the load.
    pub priority: u32,
    /// Asked only after every primary provider missed or failed.
    pub backup: bool,
}

impl Provider {
    /// Request order between providers: primaries before backups, then by priority.
    pub(crate) const fn level(&self) -> (bool, u32) {
        (self.backup, self.priority)
    }
}

/// Settings every pool of a [`Client`] shares.
#[derive(Clone, Copy, Debug)]
pub struct ClientOptions {
    /// Requests in flight per connection.
    pub pipeline_depth: usize,
    /// Bounds a whole connect and login, and every later single read or write.
    pub timeout: Duration,
    /// Connections idle this long close, down to [`Provider::min_connections`].
    pub idle_timeout: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            pipeline_depth: 4,
            timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(60),
        }
    }
}

/// A provider password. `Debug` never prints it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    #[must_use]
    pub const fn new(secret: String) -> Self {
        Self(secret)
    }

    pub(crate) fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// Where one request is (a [`Step`] holds it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    /// Not yet admitted.
    #[default]
    Queued,
    /// Waiting for a request slot.
    Permit,
    /// Waiting for a provider connection.
    Connection,
    /// Waiting behind earlier pipelined replies on its connection.
    Pipeline,
    /// Waiting for the provider to answer.
    Reply,
    /// Receiving the body.
    Transfer,
    /// Ended, with or without an article.
    Done,
}

impl Stage {
    /// Sent but not yet answered.
    #[must_use]
    pub const fn awaiting_reply(self) -> bool {
        matches!(self, Self::Pipeline | Self::Reply)
    }

    /// Handed to a provider connection and not yet ended: the request is sent, or is
    /// about to be, and once sent its reply is read even if the caller stops waiting.
    #[must_use]
    pub const fn sent(self) -> bool {
        matches!(self, Self::Pipeline | Self::Reply | Self::Transfer)
    }
}

/// Whether a read waits for a body, or it is only fetched ahead of one. It starts as
/// read-ahead and may become needed while its request still waits for a slot: needed
/// requests go first.
#[derive(Clone, Debug, Default)]
pub struct Need(Arc<watch::Sender<bool>>);

impl Need {
    /// A need a read already waits for.
    #[must_use]
    pub fn now() -> Self {
        Self(Arc::new(watch::Sender::new(true)))
    }

    /// A read waits for the body from now on.
    pub fn raise(&self) {
        self.0.send_if_modified(|now| !std::mem::replace(now, true));
    }

    #[must_use]
    pub fn is_now(&self) -> bool {
        *self.0.borrow()
    }

    /// Waits until a read waits for the body.
    pub async fn raised(&self) {
        // Cannot fail: `self` keeps the sender.
        let _ = self.0.subscribe().wait_for(|now| *now).await;
    }
}

/// Where one request is and since when, for a caller that watches it (a reader deciding
/// whether to hedge). Sent on a `tokio::sync::watch` channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub stage: Stage,
    /// When the request last moved: reached `stage`, saw the reply ahead of it on its
    /// connection end, or received body bytes. A request that has not moved for long is
    /// stuck.
    pub moved: Instant,
    /// When it was handed to the connection it is on, or was on when it ended.
    pub sent: Option<Instant>,
}

impl Default for Step {
    fn default() -> Self {
        Self {
            stage: Stage::Queued,
            moved: Instant::now(),
            sent: None,
        }
    }
}

impl Step {
    /// How long the request took from its send to its end, once it ended; `None` while it
    /// runs, or when it was never sent.
    #[must_use]
    pub fn took(&self) -> Option<Duration> {
        let sent = self.sent.filter(|_| self.stage == Stage::Done)?;
        Some(self.moved - sent)
    }

    /// The step after moving to `stage` now.
    #[must_use]
    pub fn to(self, stage: Stage) -> Self {
        let now = Instant::now();
        let sent = match stage {
            Stage::Done => self.sent,
            stage if stage.sent() => self.sent.filter(|_| self.stage.sent()).or(Some(now)),
            _ => None,
        };
        Self {
            stage,
            moved: now,
            sent,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("connection i/o failed")]
    Io(#[from] std::io::Error),
    #[error("timed out waiting for the server")]
    Timeout,
    #[error("server closed the connection")]
    Closed,
    #[error("malformed server response")]
    Protocol,
    #[error("article not found")]
    NotFound,
    /// Some provider was skipped or unreachable, so a miss is not conclusive.
    #[error("provider unavailable")]
    Unavailable,
    #[error("unexpected server response {code} {reply}")]
    Status { code: u16, reply: Box<str> },
    #[error("authentication rejected ({code} {reply})")]
    AuthRejected { code: u16, reply: Box<str> },
    #[error("invalid {0}")]
    InvalidArgument(&'static str),
    #[error("local repair unavailable: {0}")]
    Repair(&'static str),
    #[error("tls setup failed")]
    Tls(#[from] rustls::Error),
    #[error("article body exceeds {} bytes", article::MAX_DECODED_LEN)]
    TooLarge,
    #[error("invalid yEnc article: {0}")]
    Yenc(&'static str),
    #[error("yEnc CRC mismatch (expected {expected:08x}, got {actual:08x})")]
    CrcMismatch { expected: u32, actual: u32 },
}

impl Error {
    /// Why a connect failed, worded for the person who set the provider up.
    #[must_use]
    pub fn connect_problem(&self) -> String {
        match self {
            Self::AuthRejected { code, reply } => {
                format!("The server rejected the username or password: {code} {reply}")
            }
            Self::Timeout => "The server did not answer in time.".to_owned(),
            Self::Closed => "The server closed the connection.".to_owned(),
            Self::Protocol => {
                "The server did not answer like a news server; check the port and TLS setting."
                    .to_owned()
            }
            Self::Status { code, reply } => {
                format!("The server refused the connection: {code} {reply}")
            }
            Self::Tls(error) => format!("The TLS handshake failed: {error}"),
            Self::Io(error) => match error
                .get_ref()
                .and_then(|inner| inner.downcast_ref::<rustls::Error>())
            {
                Some(tls) => format!("The TLS handshake failed: {tls}"),
                None => format!("Could not reach the server: {error}"),
            },
            Self::InvalidArgument(what) => format!("Invalid {what}."),
            other => other.to_string(),
        }
    }

    /// Whether the connection is still in a clean command state after this error. A 400
    /// is not: the server ends the session with it (RFC 3977 section 3.2.1).
    #[must_use]
    pub const fn is_connection_reusable(&self) -> bool {
        match self {
            Self::Status { code, .. } => *code != 400,
            _ => matches!(
                self,
                Self::NotFound
                    | Self::InvalidArgument(_)
                    | Self::Yenc(_)
                    | Self::CrcMismatch { .. }
            ),
        }
    }
}
