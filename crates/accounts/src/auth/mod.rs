//! Issues and checks sign-in sessions over the users store. It reads a bearer
//! token or the session cookie and carries the signed-in user through the
//! request. Port of `internal/accounts/auth`.

use std::sync::{Mutex, MutexGuard};

use axum::body::Body;
use axum::response::Response;
use http::header::{HeaderValue, SET_COOKIE};
use http::StatusCode;
use thiserror::Error;

use crate::users;
use moss_platform::config;
use moss_platform::http::OverTls;
use moss_platform::timestamp::{http_time, Duration, Timestamp, MINUTE};

/// The session cookie the web client carries.
pub const COOKIE_NAME: &str = "moss_session";
/// Its name on moss's own HTTPS port. A host's ports share their cookies, and
/// a browser refuses to replace a `Secure` cookie over plain HTTP, so with one
/// name a sign-in on HTTPS would end the sign-in on HTTP. The prefix makes the
/// browser refuse the cookie from anywhere but this host over HTTPS.
pub const TLS_COOKIE_NAME: &str = "__Host-moss_session";

/// How recent a sign-in must be for a change that adds a way in (a new
/// passkey), so a stolen session cannot add one.
pub const RECENT_SIGN_IN: Duration = Duration(10 * MINUTE.0);

/// The sign-in behaviour the service applies.
#[derive(Clone)]
pub struct Config {
    /// How long a session lasts without activity. Zero means
    /// [`config::DEFAULT_AUTH_SESSION_TTL`].
    pub ttl: Duration,
    /// The hard cap from sign-in. Zero means
    /// [`config::DEFAULT_AUTH_SESSION_MAX_AGE`].
    pub max_age: Duration,
    /// Marks the session cookie `Secure`.
    pub cookie_secure: bool,
    /// The clock.
    pub now: users::Clock,
}

impl Config {
    /// The config of a server with `ttl`, `max_age` and cookies.
    pub fn new(ttl: Duration, max_age: Duration, cookie_secure: bool) -> Config {
        Config {
            ttl,
            max_age,
            cookie_secure,
            now: std::sync::Arc::new(Timestamp::now),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config::new(Duration::ZERO, Duration::ZERO, false)
    }
}

/// An auth failure.
#[derive(Debug, Error)]
pub enum Error {
    /// A username locked out by the limiter.
    #[error("auth: too many failed sign-in attempts; retry after {0}")]
    TooManyAttempts(Duration),
    /// A setup attempt after a user exists.
    #[error("auth: already set up")]
    AlreadySetUp,
    /// The users store failed.
    #[error(transparent)]
    Users(#[from] users::Error),
}

/// The result of an auth operation.
pub type Result<T> = std::result::Result<T, Error>;

/// A successful sign-in: the token to hand the client and the user it belongs
/// to.
#[derive(Debug, Clone)]
pub struct LoginResult {
    /// The session token.
    pub token: String,
    /// When the session expires without activity.
    pub expires_at: Timestamp,
    /// The signed-in user.
    pub user: users::User,
    /// The stored session.
    pub session: users::AuthSession,
}

/// A resolved session: the user, the session row and whether this request
/// renewed its expiry.
#[derive(Debug, Clone)]
pub struct Authenticated {
    /// The signed-in user.
    pub user: users::User,
    /// The session row.
    pub session: users::AuthSession,
    /// Whether this request renewed the expiry.
    pub renewed: bool,
}

/// Signs users in, resolves tokens and renews sessions.
pub struct Service {
    users: std::sync::Arc<users::Service>,
    cfg: Config,
    /// Failures per account: per username, or per username and address for a
    /// sign-in from a non-loopback address.
    limiter: Limiter,
    /// Failures per address, across every username.
    addresses: Limiter,
    /// Failures per username, from every address. The address of a request
    /// comes from `X-Forwarded-For` when a trusted proxy sent it, so a client
    /// that can make up addresses would start a fresh count with each one;
    /// this count does not depend on the address.
    usernames: Limiter,
    /// Failures per user and device, for a sign-in from a device the user
    /// has an open session on ([`Service::login_device`]).
    devices: Limiter,
    setup_mu: tokio::sync::Mutex<()>,
}

impl Service {
    /// A service over `users`.
    pub fn new(users: std::sync::Arc<users::Service>, mut cfg: Config) -> Service {
        if cfg.ttl == Duration::ZERO {
            cfg.ttl = config::DEFAULT_AUTH_SESSION_TTL;
        }
        if cfg.max_age == Duration::ZERO {
            cfg.max_age = config::DEFAULT_AUTH_SESSION_MAX_AGE;
        }
        let limiter = Limiter::new(cfg.now.clone());
        let addresses = Limiter::with_free_failures(cfg.now.clone(), ADDRESS_FREE_FAILURES);
        let usernames = Limiter::throttle(
            cfg.now.clone(),
            USERNAME_FREE_FAILURES,
            USERNAME_THROTTLE_MS,
        );
        let devices = Limiter::new(cfg.now.clone());
        Service {
            users,
            cfg,
            limiter,
            addresses,
            usernames,
            devices,
            setup_mu: tokio::sync::Mutex::new(()),
        }
    }

    /// The configured sign-in behaviour.
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// The session cookie of a request with `extensions`: each port has its
    /// own.
    pub fn cookie(&self, extensions: &http::Extensions) -> SessionCookie {
        if extensions.get::<OverTls>().is_some() {
            SessionCookie {
                name: TLS_COOKIE_NAME,
                secure: true,
            }
        } else {
            SessionCookie {
                name: COOKIE_NAME,
                secure: self.cfg.cookie_secure,
            }
        }
    }

    /// The users service.
    pub fn users(&self) -> &std::sync::Arc<users::Service> {
        &self.users
    }

    /// Checks a username (in any case) and password and issues a session. A
    /// locked username is refused before the password is checked, so the wait
    /// applies even to the right password. It is [`Service::login_from`] with
    /// no known address.
    pub async fn login(&self, username: &str, password: &str) -> Result<LoginResult> {
        self.login_from(username, password, None).await
    }

    /// [`Service::login`] from the client address `peer`.
    ///
    /// With a known address, failures count against the username on that
    /// address, so a stranger cannot lock an account for everyone quickly, and
    /// against the address across all usernames, so one client cannot try many
    /// names. With no known address, failures count against the username
    /// alone. Every failure also counts against the username from all
    /// addresses, with a higher allowance, so made-up addresses cannot reset
    /// the count.
    pub async fn login_from(
        &self,
        username: &str,
        password: &str,
        peer: Option<std::net::IpAddr>,
    ) -> Result<LoginResult> {
        // The counts are kept per stored username, so a change of case is
        // not a new count.
        let username = &users::fold_username(username);
        // A name no account can have is refused before it becomes a limiter
        // key. A request body may hold a megabyte and the limiters keep the
        // key of every failure, so without this check anyone could pin
        // MAX_ENTRIES megabytes in each limiter. No password is checked and
        // nothing is counted: the answer says only what the username rule
        // already says.
        if users::validate_username(username).is_err() {
            return Err(users::Error::InvalidCredentials.into());
        }
        let address = peer.map(address_key);
        // Every sign-in key has an `@`, and an unknown address leaves it
        // empty, so no username typed at sign-in can name another key.
        let account = format!("{username}@{}", address.as_deref().unwrap_or(""));
        let verified = self
            .verify_limited(username, password, &account, address.as_deref(), true)
            .await?;
        self.issue_through(&verified.user, None, Some(&verified))
            .await
    }

    /// [`Service::login_from`] from the device `device_id` (the id an app
    /// gives for the device it runs on), which gets a session of its own: a
    /// sign-in ends the user's other session from the device.
    ///
    /// A device the user has an open session on is known. Some apps (Infuse)
    /// sign in several times at once, and again every few minutes, so the
    /// right password from a known device skips the shared sign-in counts:
    /// failures of others do not block it and it takes no slot from them. A
    /// wrong password from a known device still counts on the shared counts,
    /// and also on a count of the user and device, which blocks that device
    /// after [`FREE_FAILURES`]. So a guesser who knows a device id gets no
    /// more tries than a guesser who does not. An empty or over-long
    /// `device_id` names no device: the sign-in is a plain
    /// [`Service::login_from`].
    pub async fn login_device(
        &self,
        username: &str,
        password: &str,
        peer: Option<std::net::IpAddr>,
        device_id: &str,
    ) -> Result<LoginResult> {
        if device_id.is_empty() || device_id.len() > MAX_DEVICE_ID_BYTES {
            return self.login_from(username, password, peer).await;
        }
        let username = &users::fold_username(username);
        // A name no account can have is refused before it becomes a limiter
        // key. A request body may hold a megabyte and the limiters keep the
        // key of every failure, so without this check anyone could pin
        // MAX_ENTRIES megabytes in each limiter. No password is checked and
        // nothing is counted: the answer says only what the username rule
        // already says.
        if users::validate_username(username).is_err() {
            return Err(users::Error::InvalidCredentials.into());
        }
        let address = peer.map(address_key);
        let account = format!("{username}@{}", address.as_deref().unwrap_or(""));
        let Some(known) = self.known_device_user(username, device_id).await? else {
            let verified = self
                .verify_limited(username, password, &account, address.as_deref(), true)
                .await?;
            return self
                .issue_device_session_through(&verified.user, device_id, Some(&verified))
                .await;
        };
        let device = device_key(&known.id, device_id);
        let slot = self
            .devices
            .reserve(&device)
            .map_err(Error::TooManyAttempts)?;
        match self.users.verify_password(username, password).await {
            Ok(verified) => {
                drop(slot);
                self.devices.reset(&device);
                self.issue_device_session_through(&verified.user, device_id, Some(&verified))
                    .await
            }
            Err(e @ users::Error::InvalidCredentials) => {
                slot.keep();
                self.limiter.fail(&account);
                self.usernames.fail(username);
                if let Some(address) = &address {
                    self.addresses.fail(address);
                }
                Err(e.into())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The user `username` names, when it is enabled and has an open session
    /// from `device_id`.
    async fn known_device_user(
        &self,
        username: &str,
        device_id: &str,
    ) -> Result<Option<users::User>> {
        let user = match self.users.by_username(username).await {
            Ok(user) if !user.disabled => user,
            Ok(_) | Err(users::Error::NotFound) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if self.users.device_session_open(&user.id, device_id).await? {
            Ok(Some(user))
        } else {
            Ok(None)
        }
    }

    /// Starts a session for `user` from device `device_id`, a user another
    /// check has already signed in (a password, an approved device code). It
    /// ends the user's other session from the device.
    pub async fn issue_device_session(
        &self,
        user: &users::User,
        device_id: &str,
    ) -> Result<LoginResult> {
        self.issue_device_session_through(user, device_id, None)
            .await
    }

    /// [`Service::issue_device_session`] for a password sign-in: `proof` is
    /// its password check, as in [`Service::issue_through`].
    async fn issue_device_session_through(
        &self,
        user: &users::User,
        device_id: &str,
        proof: Option<&users::Verified>,
    ) -> Result<LoginResult> {
        let issued = self
            .users
            .create_device_session(&user.id, self.session_ttl(), device_id, proof)
            .await?;
        Ok(LoginResult {
            token: issued.token,
            expires_at: issued.session.expires_at,
            user: user.clone(),
            session: issued.session,
        })
    }

    /// How long a new session lasts without activity.
    fn session_ttl(&self) -> Duration {
        if self.cfg.max_age < self.cfg.ttl {
            self.cfg.max_age
        } else {
            self.cfg.ttl
        }
    }

    /// Checks `password` for `username` with a failure slot held on the
    /// account key `account`, when given on the client `address`, and for a
    /// sign-in (`sign_in`) on the username from all addresses, so parallel
    /// guesses are each counted before any is checked. A wrong password keeps
    /// the failures; a right one clears the account and gives the others
    /// their slots back; any other error gives all back.
    ///
    /// A check on an open session (re-authentication, password change) is
    /// not a sign-in: only the session's user can make it, so it counts on
    /// the account alone, and strangers failing to sign in cannot block it.
    async fn verify_limited(
        &self,
        username: &str,
        password: &str,
        account: &str,
        address: Option<&str>,
        sign_in: bool,
    ) -> Result<users::Verified> {
        let account_slot = match self.limiter.reserve(account) {
            Ok(slot) => slot,
            Err(wait) => {
                let address_wait = address.and_then(|a| self.addresses.blocked(a));
                return Err(Error::TooManyAttempts(
                    address_wait.map_or(wait, |a| a.max(wait)),
                ));
            }
        };
        let username_slot = match sign_in
            .then(|| self.usernames.reserve(username))
            .transpose()
        {
            Ok(slot) => slot,
            Err(wait) => return Err(Error::TooManyAttempts(wait)),
        };
        let address_slot = match address.map(|a| self.addresses.reserve(a)).transpose() {
            Ok(slot) => slot,
            Err(wait) => return Err(Error::TooManyAttempts(wait)),
        };
        match self.users.verify_password(username, password).await {
            Ok(verified) => {
                drop(account_slot);
                drop(username_slot);
                // Only the account starts clean: a client that knows one
                // password must not clear its address count by signing in
                // between guesses, and the owner signing in must not give
                // strangers guessing the username a fresh count.
                self.limiter.reset(account);
                drop(address_slot);
                Ok(verified)
            }
            Err(e @ users::Error::InvalidCredentials) => {
                account_slot.keep();
                if let Some(slot) = username_slot {
                    slot.keep();
                }
                if let Some(slot) = address_slot {
                    slot.keep();
                }
                Err(e.into())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Starts a session for `user`.
    async fn issue(&self, user: &users::User) -> Result<LoginResult> {
        self.issue_through(user, None, None).await
    }

    /// Starts a session for `user`. `proof` is the password check of a
    /// password sign-in. A user disabled since the sign-in was checked, or a
    /// password changed since, reports
    /// [`users::Error::InvalidCredentials`].
    async fn issue_through(
        &self,
        user: &users::User,
        signin_link_id: Option<&str>,
        proof: Option<&users::Verified>,
    ) -> Result<LoginResult> {
        let issued = self
            .users
            .create_session_for(&user.id, self.session_ttl(), signin_link_id, proof)
            .await?;
        Ok(LoginResult {
            token: issued.token,
            expires_at: issued.session.expires_at,
            user: user.clone(),
            session: issued.session,
        })
    }

    /// Starts a session for a user another sign-in method has already checked (a passkey).
    pub async fn issue_session(&self, user: &users::User) -> Result<LoginResult> {
        self.issue(user).await
    }

    /// Starts a session for a user who signed in with the outside account
    /// of link `link_id`; unlinking it ends the session.
    pub async fn issue_session_through_link(
        &self,
        user: &users::User,
        link_id: &str,
    ) -> Result<LoginResult> {
        self.issue_through(user, Some(link_id), None).await
    }

    /// Resolves `token` to an enabled user and records activity.
    pub async fn authenticate(&self, token: &str) -> Result<Authenticated> {
        let (mut session, user) = self.users.lookup_session(token).await?;
        let now = (self.cfg.now)();
        let touch = now.since_ms(session.last_seen_at) >= MINUTE.0 / 1_000_000;
        let mut renew_to = now.add(self.cfg.ttl);
        let max_expiry = session.created_at.add(self.cfg.max_age);
        if max_expiry < renew_to {
            renew_to = max_expiry;
        }
        let renew = session.expires_at.since_ms(now) < self.cfg.ttl.0 / 1_000_000 / 2
            && renew_to > session.expires_at;
        if touch || renew {
            let last_seen = if touch { now } else { session.last_seen_at };
            let expires = if renew { renew_to } else { session.expires_at };
            match self
                .users
                .update_session(&session.id, last_seen, expires)
                .await
            {
                Ok(()) => {
                    session.last_seen_at = last_seen;
                    session.expires_at = expires;
                    return Ok(Authenticated {
                        user,
                        session,
                        renewed: renew,
                    });
                }
                Err(e) => {
                    tracing::warn!(session = %session.id, error = %e, "auth: update session");
                }
            }
        }
        Ok(Authenticated {
            user,
            session,
            renewed: false,
        })
    }

    /// Replaces the password of the user `token` belongs to, after checking
    /// `current`. It revokes the user's other sessions and keeps this one. A
    /// wrong current password counts on the user's re-authentication key.
    pub async fn change_password(&self, token: &str, current: &str, password: &str) -> Result<()> {
        let (session, user) = self.users.lookup_session(token).await?;
        self.verify_limited(&user.username, current, &reauth_key(&user.id), None, false)
            .await?;
        self.users
            .change_password(&user.id, password, &session.id)
            .await?;
        Ok(())
    }

    /// Whether a sign-in at `signed_in_at` is recent enough: no more than
    /// [`RECENT_SIGN_IN`] ago; a time after now is not recent.
    pub fn signed_in_recently(&self, signed_in_at: Timestamp) -> bool {
        signed_in_at.within_ms_before((self.cfg.now)(), RECENT_SIGN_IN.0 / 1_000_000)
    }

    /// Checks the password of `username`, the user `user_id` of session
    /// `session_id`, and records the check as a fresh sign-in on that
    /// session. A wrong password counts toward the same limiter key as a
    /// password change.
    pub async fn confirm_password(
        &self,
        session_id: &str,
        user_id: &str,
        username: &str,
        password: &str,
    ) -> Result<()> {
        self.verify_limited(username, password, &reauth_key(user_id), None, false)
            .await?;
        self.users.confirm_sign_in(session_id).await?;
        Ok(())
    }

    /// Revokes the session `token` belongs to. An unknown or invalid token is
    /// not an error.
    pub async fn logout(&self, token: &str) -> Result<()> {
        let (session, _) = match self.users.lookup_session(token).await {
            Ok(found) => found,
            Err(users::Error::NotFound) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        self.users.revoke_session(&session.id).await?;
        Ok(())
    }

    /// Whether no user exists yet.
    pub async fn needs_setup(&self) -> Result<bool> {
        Ok(self.users.count().await? == 0)
    }

    /// Creates the first admin and signs them in. The check and the insert run
    /// under one lock, so concurrent attempts create at most one admin.
    pub async fn setup(
        &self,
        username: &str,
        display_name: &str,
        password: &str,
    ) -> Result<LoginResult> {
        let _guard = self.setup_mu.lock().await;
        if !self.needs_setup().await? {
            return Err(Error::AlreadySetUp);
        }
        let user = self
            .users
            .create(username, display_name, password, true)
            .await?;
        self.issue(&user).await
    }
}

// --- limiter -----------------------------------------------------------

/// The limiter key for password checks on an open session (re-authentication
/// and password change), by user id. A sign-in key always has an `@` and a
/// user id never does, so no sign-in key can match it: failed sign-ins, with
/// or without a client address, cannot block what only the user's own
/// session can do. (In production every request has a client address; only
/// the in-process router used by tests has none.)
fn reauth_key(user_id: &str) -> String {
    format!("reauth:{user_id}")
}

/// The limiter key of a user's device. It has no `@`, so no sign-in key can
/// match it.
fn device_key(user_id: &str, device_id: &str) -> String {
    format!("device:{user_id}:{device_id}")
}

/// The longest device id a sign-in keeps, in bytes. Apps send a UUID or a
/// short hash.
pub const MAX_DEVICE_ID_BYTES: usize = 256;

/// How many consecutive failures a username gets before the limiter blocks it.
const FREE_FAILURES: i64 = 10;
/// How many failures one address gets, across every username, before the
/// address limiter blocks it.
const ADDRESS_FREE_FAILURES: i64 = 30;
/// How many failures one username gets, from every address together, before
/// it is throttled for everyone. Higher than [`FREE_FAILURES`], so one
/// stranger on one address does not reach it.
const USERNAME_FREE_FAILURES: i64 = 30;
/// Past [`USERNAME_FREE_FAILURES`], one wrong password per this long for the
/// username, from all addresses together, and no doubling. Anyone can reach
/// the count (made-up addresses are cheap), so it must not become a lock
/// that grows: a fixed short wait keeps guessing at 120 an hour. It does not
/// promise the owner a slot within this time: the slots are shared, so an
/// attacker with many addresses can take most of them and keep the owner
/// out for longer. The real fix is a device cookie that lets a known browser
/// skip this count (parked in docs/backlog.md).
const USERNAME_THROTTLE_MS: i64 = 30_000;
/// The first block, doubled for every failure after it.
const BASE_LOCK_MS: i64 = MINUTE.0 / 1_000_000;
/// The cap on the doubling.
const MAX_LOCK_MS: i64 = 15 * MINUTE.0 / 1_000_000;
/// The bound on the memory the limiter may use.
pub(crate) const MAX_ENTRIES: usize = 10_000;
/// How long failures count after the last one: a failure later than this
/// starts the count again. Longer than every lock.
const STALE_AFTER_MS: i64 = 60 * MINUTE.0 / 1_000_000;

/// Slows repeated failed sign-ins per username, in memory. State is lost on
/// restart.
pub struct Limiter {
    now: users::Clock,
    free_failures: i64,
    lock: LockPolicy,
    entries: Mutex<std::collections::HashMap<String, Entry>>,
}

/// How long a [`Limiter`] blocks a key past its free failures.
#[derive(Clone, Copy)]
enum LockPolicy {
    /// [`BASE_LOCK_MS`], doubled per failure, up to [`MAX_LOCK_MS`].
    Doubling,
    /// The same wait every time: a throttle, not a lock.
    Every(i64),
}

/// Failures in a row, and when the last one was made.
#[derive(Default, Clone, Copy)]
struct Count {
    failures: i64,
    last_fail: Timestamp,
}

impl Count {
    /// This count after one more failure, made at `at`.
    fn and_fail(self, at: Timestamp) -> Count {
        let failures = if self.stale(at) { 0 } else { self.failures };
        Count {
            failures: failures + 1,
            // Slots finish in any order.
            last_fail: self.last_fail.max(at),
        }
    }

    fn stale(self, now: Timestamp) -> bool {
        now.since_ms(self.last_fail) > STALE_AFTER_MS
    }
}

/// What a [`Limiter`] knows of one key. Wrong passwords and passwords still
/// being checked are apart, so a right password takes back its own slot and
/// changes nothing else: not the count, not its age, not a lock.
#[derive(Default)]
struct Entry {
    /// The attempts that were wrong, each at the time its slot was taken.
    wrong: Count,
    /// When each open slot was taken, oldest first. A new slot waits for the
    /// lock these would make if all were wrong, which also bounds how many
    /// there can be.
    open: Vec<Timestamp>,
}

impl Entry {
    /// The count if every password still being checked is wrong.
    fn worst(&self) -> Count {
        self.open
            .iter()
            .fold(self.wrong, |count, at| count.and_fail(*at))
    }

    /// Closes one slot taken at `at`, if it is open.
    fn close(&mut self, at: Timestamp) {
        if let Some(i) = self.open.iter().position(|open| *open == at) {
            self.open.remove(i);
        }
    }

    fn is_empty(&self) -> bool {
        self.wrong.failures == 0 && self.open.is_empty()
    }
}

impl Limiter {
    /// A limiter that reads the clock through `now` and blocks a key after
    /// [`FREE_FAILURES`] failures.
    pub fn new(now: users::Clock) -> Limiter {
        Limiter::with_free_failures(now, FREE_FAILURES)
    }

    /// A limiter that blocks a key after `free_failures` failures, for a
    /// time that doubles with each failure after them.
    pub fn with_free_failures(now: users::Clock, free_failures: i64) -> Limiter {
        Limiter {
            now,
            free_failures,
            lock: LockPolicy::Doubling,
            entries: Mutex::new(std::collections::HashMap::new()),
        }
    }

    /// A limiter that, after `free_failures` failures, lets one wrong
    /// password through per `every_ms` and never waits longer.
    pub fn throttle(now: users::Clock, free_failures: i64, every_ms: i64) -> Limiter {
        Limiter {
            lock: LockPolicy::Every(every_ms),
            ..Limiter::with_free_failures(now, free_failures)
        }
    }

    /// How long a key waits after its `over`-th failure past the free ones.
    fn lock_ms(&self, over: i64) -> i64 {
        match self.lock {
            LockPolicy::Doubling => lock_for(over),
            LockPolicy::Every(ms) => ms,
        }
    }

    fn entries(&self) -> MutexGuard<'_, std::collections::HashMap<String, Entry>> {
        match self.entries.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// When the lock that `count` makes ends, if it makes one.
    fn locked_until(&self, count: Count) -> Option<Timestamp> {
        let over = count.failures - self.free_failures;
        (over >= 0).then(|| Timestamp(count.last_fail.0 + self.lock_ms(over)))
    }

    /// How long `entry` is locked from `now`.
    fn wait(&self, entry: &Entry, now: Timestamp) -> Option<Duration> {
        let until = self.locked_until(entry.worst())?;
        (now < until).then(|| Duration((until.0 - now.0) * 1_000_000))
    }

    /// Whether `username` is locked out and how long is left.
    pub fn blocked(&self, username: &str) -> Option<Duration> {
        let entries = self.entries();
        self.wait(entries.get(&username.to_lowercase())?, (self.now)())
    }

    /// Records one failed sign-in for `username` and locks it after enough
    /// consecutive failures.
    pub fn fail(&self, username: &str) {
        let mut entries = self.entries();
        let now = (self.now)();
        let entry = entries.entry(username.to_lowercase()).or_default();
        entry.wrong = entry.wrong.and_fail(now);
        self.prune(&mut entries, now);
    }

    /// Takes a slot for `key` before a password is checked: the check and
    /// the count are one step, so guesses sent at once cannot all pass the
    /// check before any of them is counted. A locked key gets the time left
    /// instead, and an open slot locks like a failure. [`Slot::keep`] makes
    /// it one; dropped, it leaves no trace.
    pub fn reserve(&self, key: &str) -> std::result::Result<Slot<'_>, Duration> {
        let key = key.to_lowercase();
        let mut entries = self.entries();
        let now = (self.now)();
        let entry = entries.entry(key.clone()).or_default();
        if let Some(wait) = self.wait(entry, now) {
            return Err(wait);
        }
        entry.open.push(now);
        self.prune(&mut entries, now);
        Ok(Slot {
            limiter: self,
            key,
            at: now,
            held: true,
        })
    }

    /// Closes the slot of `key` taken at `at`: a failure if `wrong`, or as if
    /// it had never been taken.
    fn close(&self, key: &str, at: Timestamp, wrong: bool) {
        let mut entries = self.entries();
        // The entry can be gone, pushed out by other keys. A failure counts
        // all the same.
        let entry = entries.entry(key.to_string()).or_default();
        entry.close(at);
        if wrong {
            entry.wrong = entry.wrong.and_fail(at);
            self.prune(&mut entries, (self.now)());
        } else if entry.is_empty() {
            entries.remove(key);
        }
    }

    /// Keeps `entries` within [`MAX_ENTRIES`].
    fn prune(&self, entries: &mut std::collections::HashMap<String, Entry>, now: Timestamp) {
        if entries.len() <= MAX_ENTRIES {
            return;
        }
        entries.retain(|_, e| !e.worst().stale(now));
        if entries.len() > MAX_ENTRIES {
            // Entries below their free failures go first, fewest
            // failures first, then oldest activity: junk keys with one
            // failure each push out only each other. An entry at or past
            // its free failures (blocked, or throttled and between
            // slots) goes only when nothing below that is left, the one
            // whose wait ends soonest first, so the map stays bounded
            // however many made-up keys reach their count at once.
            //
            // What holds: to push out a counted entry, MAX_ENTRIES other
            // keys must each be at or past their free failures at the
            // same time, and an unblocked one stays until it is stale,
            // so that costs at least MAX_ENTRIES times the free
            // failures in password checks within STALE_AFTER_MS (for
            // the username throttle, 300,000 checks within an hour).
            // What it buys is a fresh count for that key, not an open
            // door: the other counts still apply. A key per account and
            // address can be skipped more cheaply with a new address
            // anyway; the username throttle is the bound that matters.
            let mut order: Vec<(Option<Timestamp>, i64, Timestamp, String)> = entries
                .iter()
                .map(|(k, e)| {
                    let count = e.worst();
                    match self.locked_until(count) {
                        None => (None, count.failures, count.last_fail, k.clone()),
                        until => (until, 0, Timestamp::default(), k.clone()),
                    }
                })
                .collect();
            order.sort();
            let excess = entries.len() - MAX_ENTRIES;
            for (_, _, _, key) in order.into_iter().take(excess) {
                entries.remove(&key);
            }
        }
        entries.shrink_to(MAX_ENTRIES);
    }

    /// Forgets the failures of `username`, so a success starts it clean. A
    /// password still being checked counts when it is wrong.
    pub fn reset(&self, username: &str) {
        let key = username.to_lowercase();
        let mut entries = self.entries();
        if let Some(entry) = entries.get_mut(&key) {
            entry.wrong = Count::default();
            if entry.is_empty() {
                entries.remove(&key);
            }
        }
    }
}

/// A slot taken with [`Limiter::reserve`]. Dropped, it is given back;
/// [`Slot::keep`] turns it into a failure.
pub struct Slot<'a> {
    limiter: &'a Limiter,
    key: String,
    at: Timestamp,
    held: bool,
}

impl Slot<'_> {
    /// Counts the failure: the password was wrong.
    pub fn keep(mut self) {
        self.held = false;
        self.limiter.close(&self.key, self.at, true);
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if self.held {
            self.limiter.close(&self.key, self.at, false);
        }
    }
}

/// The limiter key of a client address. An IPv6 client is keyed by its /64,
/// the block one host is normally given, so it cannot step around the limit by
/// changing the low bits.
pub fn address_key(ip: std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => v4.to_string(),
        std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
    }
}

/// The block length in milliseconds for the given number of failures past the
/// free ones: 1m, 2m, 4m, 8m and then 15m.
fn lock_for(over: i64) -> i64 {
    if over >= 5 {
        return MAX_LOCK_MS;
    }
    let wait = BASE_LOCK_MS << over;
    if wait > MAX_LOCK_MS {
        return MAX_LOCK_MS;
    }
    wait
}

// --- cookies -----------------------------------------------------------

/// The session cookie on one port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionCookie {
    name: &'static str,
    secure: bool,
}

impl SessionCookie {
    /// The `Set-Cookie` text that stores `token`, as Go's `http.Cookie.String`
    /// writes it.
    pub fn set(&self, token: &str, expires_at: Timestamp) -> String {
        format!(
            "{}={token}; Path=/; Expires={}; Max-Age={}; {}",
            self.name,
            http_time(expires_at),
            max_age(expires_at),
            self.flags()
        )
    }

    /// The `Set-Cookie` text that expires the cookie.
    pub fn clear(&self) -> String {
        format!("{}=; Path=/; Max-Age=0; {}", self.name, self.flags())
    }

    fn flags(&self) -> &'static str {
        if self.secure {
            "HttpOnly; Secure; SameSite=Lax"
        } else {
            "HttpOnly; SameSite=Lax"
        }
    }

    /// The session token a request carries and whether it came from the
    /// cookie. A `Bearer` header wins over the cookie; a malformed `Bearer`
    /// header is not retried against the cookie.
    pub fn token_from(&self, headers: &http::HeaderMap) -> (String, bool) {
        if let Some(header) = headers.get(http::header::AUTHORIZATION) {
            if let Ok(text) = header.to_str() {
                if !text.is_empty() {
                    let (scheme, rest) = text.split_once(' ').unwrap_or((text, ""));
                    if scheme.eq_ignore_ascii_case("Bearer") {
                        return (rest.trim().to_string(), false);
                    }
                }
            }
        }
        match cookie_value(headers, self.name) {
            Some(cookie) if !cookie.is_empty() => (cookie, true),
            _ => (String::new(), false),
        }
    }
}

/// The whole seconds until `expires_at`, never below one.
///
/// Go's `int(time.Until(expiresAt).Seconds())` truncates a nanosecond duration,
/// so a whole-second TTL reads one second short after any real elapsed time.
/// The port reads the wall clock at nanosecond precision for the same answer
/// (the harness's `Set-Cookie` records `Max-Age=2591999` for Go's 720 h).
pub fn max_age(expires_at: Timestamp) -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i128::try_from(d.as_nanos()).unwrap_or(i128::MAX))
        .unwrap_or(0);
    max_age_at(expires_at, now)
}

/// [`max_age`] at a given nanosecond clock, for a deterministic test.
fn max_age_at(expires_at: Timestamp, now_nanos: i128) -> i64 {
    let expires_nanos = i128::from(expires_at.0) * 1_000_000;
    let seconds = (expires_nanos - now_nanos) / 1_000_000_000;
    if seconds < 1 {
        return 1;
    }
    i64::try_from(seconds).unwrap_or(i64::MAX)
}

// --- HTTP --------------------------------------------------------------

/// The value of cookie `name` in the `Cookie` headers.
fn cookie_value(headers: &http::HeaderMap, name: &str) -> Option<String> {
    for header in headers.get_all(http::header::COOKIE) {
        let Ok(text) = header.to_str() else {
            continue;
        };
        for part in text.split(';') {
            let part = part.trim();
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            if key.trim() == name {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

/// Adds a `Set-Cookie` header to `response`.
pub fn with_set_cookie(mut response: Response, cookie: &str) -> Response {
    if let Ok(value) = HeaderValue::from_str(cookie) {
        response.headers_mut().append(SET_COOKIE, value);
    }
    response
}

/// A 204 with no body.
pub fn no_content() -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    response
}

/// A 429 `too_many_attempts` carrying Go's `Retry-After` header.
pub fn too_many_attempts(retry_after: Duration, message: &str) -> moss_platform::api::Failure {
    let seconds = (retry_after.0 as f64 / 1_000_000_000.0).ceil() as i64;
    moss_platform::api::Failure::Api(
        moss_platform::api::error(crate::codes::TOO_MANY_ATTEMPTS, message)
            .with_retry_after(seconds),
    )
}

#[cfg(test)]
mod tests;
