//! Signing in to kownip with an account at an outside OpenID Connect
//! provider the server admin connects (Pocket ID, Authelia, Authentik,
//! Keycloak, a second moss): moss is the relying party. Design:
//! `docs/external-sign-in.md` (local note).
//!
//! No account is ever found, matched or linked by email: an outside account
//! signs in as a user only through a link, which the person makes while
//! signed in, or which a provider's rule for unknown accounts makes with a
//! new user.

use std::sync::Arc;

pub mod admin;
pub mod callback;
pub mod fetch;
pub mod flow;
pub mod links;
pub mod metadata;
pub mod resolve;
pub mod store;
#[cfg(test)]
#[path = "kit_tests.rs"]
mod testkit;

use self::fetch::FetchError;
use self::metadata::Metadata;
use self::store::Store;
use super::signin::SignIn;
use super::users::{self, Clock};
use moss_platform::db::Db;
use moss_platform::http::address::Lookup;
use moss_platform::ratelimit::SlidingWindow;

/// An outside sign-in error.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No such provider or link.
    #[error("sign-in providers: not found")]
    NotFound,
    /// A provider field is invalid.
    #[error("sign-in providers: {field}: {message}")]
    Invalid {
        /// The field.
        field: &'static str,
        /// Why.
        message: String,
    },
    /// Another provider has the label.
    #[error("sign-in providers: another provider has this label")]
    LabelTaken,
    /// Another provider uses the issuer.
    #[error("sign-in providers: another provider uses this issuer")]
    IssuerTaken,
    /// The issuer cannot change while outside accounts of it are linked.
    #[error("sign-in providers: people have linked accounts from this issuer")]
    IssuerHasLinks,
    /// Deleting would leave this many users with no way to sign in.
    #[error("sign-in providers: {0} people can only sign in with this provider")]
    HasDependents(i64),
    /// The public URL is unset.
    #[error("sign-in providers: the public URL is not set")]
    PublicUrlRequired,
    /// The provider could not be reached or answered wrong.
    #[error("sign-in providers: the provider could not be used: {0}")]
    Unreachable(FetchError),
    /// The outside account is linked to another user.
    #[error("sign-in providers: the outside account is linked to another user")]
    LinkTaken,
    /// Removing the link would leave the user with no way to sign in.
    #[error("sign-in providers: it is the last way to sign in")]
    LastSignInMethod,
    /// A replace left the client secret out but moves the issuer to another
    /// scheme, host or port than the stored secret was saved with.
    #[error("sign-in providers: {0}")]
    SecretRequired(moss_platform::secrets::SecretRequired),
    /// The provider is off.
    #[error("sign-in providers: the provider is off")]
    ProviderOff,
    /// The page that started a sign-in is not on the public URL.
    #[error("sign-in providers: start sign-ins from {0}")]
    PublicUrlMismatch(String),
    /// The address started too many sign-ins; retry after the wait.
    #[error("sign-in providers: too many sign-ins started")]
    RateLimited(std::time::Duration),
    /// The provider has the most accounts waiting for approval.
    #[error("sign-in providers: the approval queue is full")]
    ApprovalQueueFull,
    /// Too many flows are in progress.
    #[error("sign-in providers: too many sign-ins in progress")]
    TooManyFlows,
    /// A user store failure.
    #[error(transparent)]
    Users(users::Error),
    /// A store failure.
    #[error(transparent)]
    Store(store::Error),
}

impl From<store::Error> for Error {
    fn from(e: store::Error) -> Error {
        match e {
            store::Error::NotFound => Error::NotFound,
            store::Error::LabelTaken => Error::LabelTaken,
            store::Error::IssuerTaken => Error::IssuerTaken,
            store::Error::IssuerHasLinks => Error::IssuerHasLinks,
            store::Error::HasDependents(n) => Error::HasDependents(n),
            store::Error::LinkTaken => Error::LinkTaken,
            store::Error::LastSignInMethod => Error::LastSignInMethod,
            store::Error::SecretRequired(e) => Error::SecretRequired(e),
            e => Error::Store(e),
        }
    }
}

/// The result of an outside sign-in operation.
pub type Result<T> = std::result::Result<T, Error>;

/// The providers, their metadata, and the sign-in and link flows.
pub struct Service {
    store: Store,
    metadata: Metadata,
    signin: Arc<SignIn>,
    users: Arc<users::Service>,
    flows: flow::Flows,
    /// Sign-in starts per address, as passkey sign-ins.
    starts: SlidingWindow<String>,
    now: Clock,
}

impl Service {
    /// A service over `db` that reads the public URL from `signin`, makes
    /// and reads users through `users`, and reads the clock through `now`.
    pub fn new(db: Db, signin: Arc<SignIn>, users: Arc<users::Service>, now: Clock) -> Service {
        Service {
            store: Store::new(db),
            metadata: Metadata::new(Arc::clone(&now)),
            signin,
            users,
            flows: flow::Flows::default(),
            starts: SlidingWindow::with_clock(
                crate::passkeys::LOGIN_START_WINDOW,
                flow::MAX_FLOWS,
                Arc::clone(&now),
            ),
            now,
        }
    }

    /// This service with provider clients that resolve names through
    /// `lookup`.
    pub fn with_lookup(mut self, lookup: Arc<dyn Lookup>) -> Service {
        self.metadata = Metadata::with_lookup(Arc::clone(&self.now), lookup);
        self
    }

    /// The store.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The metadata cache.
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }
}
