//! The Go tests of `internal/accounts/auth`, ported at the service level; the
//! HTTP half runs in `server::tests`.

use std::sync::{Arc, Mutex};

use super::*;
use crate::users;
use moss_platform::db::dbtest;
use moss_platform::timestamp::{HOUR, MINUTE};

const TEST_PASSWORD: &str = "correct horse battery";

struct Harness {
    users: Arc<users::Service>,
    service: Service,
    clock: Arc<Mutex<Timestamp>>,
    _db: dbtest::TestDb,
}

impl Harness {
    async fn new(ttl: Duration, max_age: Duration) -> Harness {
        let db = dbtest::open_test_db().await;
        let start = Timestamp(1_772_600_767_000);
        let clock = Arc::new(Mutex::new(start));
        let read = Arc::clone(&clock);
        let users_clock: users::Clock = Arc::new(move || *read.lock().expect("clock"));
        let users = Arc::new(users::Service::with_clock(
            users::Store::new(db.db().clone()),
            Arc::clone(&users_clock),
        ));
        let cfg = Config {
            ttl,
            max_age,
            cookie_secure: false,
            now: users_clock,
        };
        let service = Service::new(Arc::clone(&users), cfg);
        Harness {
            users,
            service,
            clock,
            _db: db,
        }
    }

    fn advance(&self, d: Duration) {
        let mut clock = self.clock.lock().expect("clock");
        *clock = clock.add(d);
    }

    async fn create_user(&self, name: &str, admin: bool) -> users::User {
        self.users
            .create(name, "", TEST_PASSWORD, admin)
            .await
            .expect("create user")
    }
}

const PLAIN: SessionCookie = SessionCookie {
    name: COOKIE_NAME,
    secure: false,
};
const SECURE: SessionCookie = SessionCookie {
    name: COOKIE_NAME,
    secure: true,
};

fn ten_hours() -> Duration {
    10 * HOUR
}

fn thirty_hours() -> Duration {
    30 * HOUR
}

#[tokio::test]
async fn logout_revokes() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let token = h
        .service
        .login("alice", TEST_PASSWORD)
        .await
        .expect("login")
        .token;
    h.service.logout(&token).await.expect("logout");
    assert!(matches!(
        h.service.authenticate(&token).await,
        Err(Error::Users(users::Error::NotFound))
    ));
    h.service.logout(&token).await.expect("logout again");
    h.service
        .logout("not-a-token")
        .await
        .expect("unknown token");
}

#[tokio::test]
async fn setup_invalid_username_and_password() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    assert!(matches!(
        h.service.setup("ADMIN", "", TEST_PASSWORD).await,
        Err(Error::Users(users::Error::InvalidUsername(_)))
    ));
    assert!(matches!(
        h.service.setup("admin", "", "short").await,
        Err(Error::Users(users::Error::InvalidPassword(_)))
    ));
    assert_eq!(h.users.count().await.expect("count"), 0);
}

/// The cookie's fixed text, captured from Go.
#[test]
fn cookie_text_matches_go() {
    // Captured from Go: http.SetCookie with Name moss_session, Path "/",
    // HttpOnly, SameSite=Lax, an Expires in http.TimeFormat and MaxAge in whole
    // seconds, never below one.
    let expires = Timestamp(1_772_600_767_000); // 2026-03-04T05:06:07Z
    assert_eq!(http_time(expires), "Wed, 04 Mar 2026 05:06:07 GMT");
    // A session that has already expired: the whole text is fixed, because
    // Max-Age floors at one whatever the clock says.
    assert_eq!(
        PLAIN.set("tok", expires),
        "moss_session=tok; Path=/; Expires=Wed, 04 Mar 2026 05:06:07 GMT; \
         Max-Age=1; HttpOnly; SameSite=Lax"
    );
    assert_eq!(
        SECURE.set("tok", expires),
        "moss_session=tok; Path=/; Expires=Wed, 04 Mar 2026 05:06:07 GMT; \
         Max-Age=1; HttpOnly; Secure; SameSite=Lax"
    );
    // A live session. `set` reads the clock once, so the TTL is the
    // whole seconds left, and the read can cross a millisecond boundary after
    // the test's own read of the clock: 3599 or 3600 for an hour, as Go's
    // `time.Until(expiresAt).Seconds()` truncates the same way. Every other
    // byte is exact.
    let future = Timestamp::now().add(HOUR);
    let cookie = PLAIN.set("tok", future);
    let head = format!(
        "moss_session=tok; Path=/; Expires={}; Max-Age=",
        http_time(future)
    );
    let tail = "; HttpOnly; SameSite=Lax";
    let ttl = cookie
        .strip_prefix(&head)
        .and_then(|rest| rest.strip_suffix(tail))
        .unwrap_or("not the cookie's shape");
    let seconds: i64 = ttl.parse().unwrap_or(-1);
    assert!(
        seconds == 3600 || seconds == 3599,
        "Max-Age = {ttl:?} for a one-hour session: {cookie}"
    );
    assert_eq!(
        PLAIN.clear(),
        "moss_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax"
    );
    assert_eq!(
        SECURE.clear(),
        "moss_session=; Path=/; Max-Age=0; HttpOnly; Secure; SameSite=Lax"
    );
}

fn ip(text: &str) -> Option<std::net::IpAddr> {
    Some(text.parse().expect("ip"))
}

#[tokio::test]
async fn login_lock_on_one_address_leaves_others_open() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    for _ in 0..10 {
        let _ = h
            .service
            .login_from("alice", "wrong password", ip("203.0.113.9"))
            .await;
    }
    assert!(matches!(
        h.service
            .login_from("alice", TEST_PASSWORD, ip("203.0.113.9"))
            .await,
        Err(Error::TooManyAttempts(_))
    ));
    // The account is not locked for anyone else.
    h.service
        .login_from("alice", TEST_PASSWORD, ip("198.51.100.4"))
        .await
        .expect("another address");
    h.service
        .login("alice", TEST_PASSWORD)
        .await
        .expect("no address");
}

#[tokio::test]
async fn login_address_cap_spans_usernames() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    // 29 earlier failures from this address, each on another username.
    for _ in 1..ADDRESS_FREE_FAILURES {
        h.service.addresses.fail("203.0.113.9");
    }
    let _ = h
        .service
        .login_from("bob", "wrong password", ip("203.0.113.9"))
        .await;
    // A username this address never tried is refused, even with the right
    // password.
    assert!(matches!(
        h.service
            .login_from("alice", TEST_PASSWORD, ip("203.0.113.9"))
            .await,
        Err(Error::TooManyAttempts(_))
    ));
    h.service
        .login_from("alice", TEST_PASSWORD, ip("198.51.100.4"))
        .await
        .expect("another address");
}

/// A client that makes up a new address for every guess still runs into the
/// count per username.
#[tokio::test]
async fn made_up_addresses_do_not_reset_the_username_count() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    for n in 0..USERNAME_FREE_FAILURES {
        let address = format!("203.0.113.{}", n + 1);
        let refused = h
            .service
            .login_from("alice", "wrong password", ip(&address))
            .await;
        assert!(
            matches!(refused, Err(Error::Users(users::Error::InvalidCredentials))),
            "guess {n}: {refused:?}"
        );
    }
    assert!(matches!(
        h.service
            .login_from("alice", TEST_PASSWORD, ip("198.51.100.4"))
            .await,
        Err(Error::TooManyAttempts(_))
    ));
    // Another username is not touched.
    h.create_user("bob", false).await;
    h.service
        .login_from("bob", TEST_PASSWORD, ip("198.51.100.4"))
        .await
        .expect("bob");
}

/// Past the free failures from all addresses, a username gets one guess per
/// 30 s, however many addresses try and however long it goes on; the owner
/// waits at most that long.
#[tokio::test]
async fn the_username_count_throttles_and_never_locks() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let mut address = 0u32;
    let mut guess = |password: &'static str| {
        address += 1;
        let peer = ip(&format!("198.51.{}.{}", address / 250, address % 250 + 1));
        let service = &h.service;
        async move { service.login_from("alice", password, peer).await }
    };
    let wrong =
        |r: &Result<LoginResult>| matches!(r, Err(Error::Users(users::Error::InvalidCredentials)));
    let throttled = |r: &Result<LoginResult>| matches!(r, Err(Error::TooManyAttempts(_)));
    for _ in 0..USERNAME_FREE_FAILURES {
        assert!(wrong(&guess("wrong password").await));
    }
    for round in 0..10 {
        assert!(
            throttled(&guess("wrong password").await),
            "round {round}: at once"
        );
        h.advance(Duration((USERNAME_THROTTLE_MS - 1) * 1_000_000));
        assert!(
            throttled(&guess("wrong password").await),
            "round {round}: 1 ms early"
        );
        h.advance(Duration(1_000_000));
        assert!(
            wrong(&guess("wrong password").await),
            "round {round}: on time"
        );
    }
    // The wait never grew past 30 s, and the owner gets in after it.
    h.advance(Duration(USERNAME_THROTTLE_MS * 1_000_000));
    guess(TEST_PASSWORD)
        .await
        .expect("the owner after the wait");
}

/// Strangers failing to sign in as alice from many addresses cannot block
/// what only alice's own session can do.
#[tokio::test]
async fn session_checks_are_not_blocked_by_strangers() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    let alice = h.create_user("alice", false).await;
    let login = h
        .service
        .login("alice", TEST_PASSWORD)
        .await
        .expect("login");
    for n in 0..USERNAME_FREE_FAILURES + 5 {
        let address = format!("203.0.113.{}", n + 1);
        let _ = h
            .service
            .login_from("alice", "wrong password", ip(&address))
            .await;
    }
    assert!(h.service.usernames.blocked("alice").is_some(), "throttled");
    let (session, _) = h.users.lookup_session(&login.token).await.unwrap();
    h.service
        .confirm_password(&session.id, &alice.id, "alice", TEST_PASSWORD)
        .await
        .expect("re-authentication");
    h.service
        .change_password(&login.token, TEST_PASSWORD, "a new long password")
        .await
        .expect("password change");
    assert_eq!(failures(&h.service.limiter, &reauth_key(&alice.id)), 0);
}

#[tokio::test]
async fn login_from_loopback_is_limited_like_any_address() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    for _ in 0..10 {
        let _ = h
            .service
            .login_from("alice", "wrong", ip("127.0.0.1"))
            .await;
    }
    assert!(matches!(
        h.service
            .login_from("alice", TEST_PASSWORD, ip("127.0.0.1"))
            .await,
        Err(Error::TooManyAttempts(_))
    ));
    h.service
        .login_from("alice", TEST_PASSWORD, ip("198.51.100.4"))
        .await
        .expect("another address");
}

#[test]
fn address_key_groups_ipv6_by_64() {
    let key = |text: &str| address_key(text.parse().expect("ip"));
    assert_eq!(key("203.0.113.9"), "203.0.113.9");
    assert_eq!(key("::ffff:203.0.113.9"), "203.0.113.9");
    assert_eq!(key("2001:db8:1:2:aaaa::1"), "2001:db8:1:2::/64");
    assert_eq!(key("2001:db8:1:2:bbbb::9"), key("2001:db8:1:2:aaaa::1"));
    assert_ne!(key("2001:db8:1:3::1"), key("2001:db8:1:2::1"));
}

#[test]
fn old_failures_are_forgotten() {
    let at = Arc::new(Mutex::new(Timestamp(1_000_000_000)));
    let read = Arc::clone(&at);
    let limiter = Limiter::new(Arc::new(move || *read.lock().expect("clock")));
    for _ in 0..9 {
        limiter.fail("alice");
    }
    {
        let mut clock = at.lock().expect("clock");
        *clock = clock.add(61 * MINUTE);
    }
    limiter.fail("alice");
    assert!(
        limiter.blocked("alice").is_none(),
        "a failure an hour after the last starts a new count"
    );
}

#[test]
fn a_full_limiter_prunes_without_deadlock() {
    let now = Timestamp(1_000_000_000);
    let limiter = Arc::new(Limiter::new(Arc::new(move || now)));
    let (done, finished) = std::sync::mpsc::channel();
    let worker = Arc::clone(&limiter);
    std::thread::spawn(move || {
        for n in 0..MAX_ENTRIES + 5 {
            worker.fail(&format!("user{n}@203.0.113.9"));
        }
        let _ = done.send(());
    });
    finished
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("fail returned");
    assert!(limiter.entries().len() <= MAX_ENTRIES);
}

/// Made-up usernames that are all throttled at once still cannot grow the
/// map past its cap, and the blocks that end soonest are the ones dropped.
#[test]
fn a_full_limiter_stays_bounded_when_every_entry_is_blocked() {
    let at = Arc::new(Mutex::new(Timestamp(1_000_000_000)));
    let read = Arc::clone(&at);
    let limiter = Limiter::throttle(
        Arc::new(move || *read.lock().expect("clock")),
        1,
        USERNAME_THROTTLE_MS,
    );
    for n in 0..MAX_ENTRIES + 50 {
        {
            let mut clock = at.lock().expect("clock");
            *clock = clock.add(Duration(1_000_000));
        }
        limiter.fail(&format!("made-up-{n}"));
    }
    let entries = limiter.entries();
    assert!(entries.len() <= MAX_ENTRIES, "{}", entries.len());
    assert!(
        !entries.contains_key("made-up-0"),
        "the soonest-ending block goes"
    );
    assert!(entries.contains_key(&format!("made-up-{}", MAX_ENTRIES + 49)));
}

#[test]
fn a_full_limiter_keeps_locked_entries() {
    let at = Arc::new(Mutex::new(Timestamp(1_000_000_000)));
    let read = Arc::clone(&at);
    let limiter = Limiter::new(Arc::new(move || *read.lock().expect("clock")));
    for _ in 0..FREE_FAILURES {
        limiter.fail("victim@203.0.113.9");
    }
    assert!(limiter.blocked("victim@203.0.113.9").is_some());
    for n in 0..MAX_ENTRIES + 5 {
        {
            let mut clock = at.lock().expect("clock");
            *clock = clock.add(Duration(1_000_000));
        }
        limiter.fail(&format!("user{n}@198.51.100.4"));
    }
    assert!(limiter.entries().len() <= MAX_ENTRIES);
    assert!(
        limiter.blocked("victim@203.0.113.9").is_some(),
        "a locked entry is not dropped to make room"
    );
}

/// How many failures the limiter holds for `key`, open slots included.
fn failures(limiter: &Limiter, key: &str) -> i64 {
    limiter.entries().get(key).map_or(0, |e| e.worst().failures)
}

/// Twice the free failures, sent at once: each guess takes its failure slot
/// before any password is checked, so exactly the free ones are checked and
/// the rest are refused, and the right password is refused after them.
#[tokio::test]
async fn parallel_wrong_guesses_are_each_counted_before_the_check() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let n = 2 * FREE_FAILURES as usize;
    let peer = ip("203.0.113.9");
    let guesses = (0..n).map(|_| h.service.login_from("alice", "wrong password", peer));
    let results = futures_util::future::join_all(guesses).await;
    let wrong = results
        .iter()
        .filter(|r| matches!(r, Err(Error::Users(users::Error::InvalidCredentials))))
        .count();
    let blocked = results
        .iter()
        .filter(|r| matches!(r, Err(Error::TooManyAttempts(_))))
        .count();
    assert_eq!(
        (wrong, blocked),
        (FREE_FAILURES as usize, FREE_FAILURES as usize)
    );
    assert_eq!(
        failures(&h.service.limiter, "alice@203.0.113.9"),
        FREE_FAILURES
    );
    assert_eq!(failures(&h.service.addresses, "203.0.113.9"), FREE_FAILURES);
    assert!(matches!(
        h.service.login_from("alice", TEST_PASSWORD, peer).await,
        Err(Error::TooManyAttempts(_))
    ));
}

/// The password change and the re-authentication share the same counting.
#[tokio::test]
async fn parallel_guesses_at_the_current_password_are_counted() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    let alice = h.create_user("alice", false).await;
    let login = h
        .service
        .login("alice", TEST_PASSWORD)
        .await
        .expect("login");
    let n = FREE_FAILURES as usize;
    let changes = (0..n).map(|_| {
        h.service
            .change_password(&login.token, "wrong password", "a new long password")
    });
    let results = futures_util::future::join_all(changes).await;
    assert!(results
        .iter()
        .all(|r| matches!(r, Err(Error::Users(users::Error::InvalidCredentials)))));
    assert_eq!(
        failures(&h.service.limiter, &reauth_key(&alice.id)),
        FREE_FAILURES
    );
    let (session, _) = h.users.lookup_session(&login.token).await.unwrap();
    assert!(matches!(
        h.service
            .confirm_password(&session.id, &alice.id, "alice", TEST_PASSWORD)
            .await,
        Err(Error::TooManyAttempts(_))
    ));
}

#[test]
fn a_slot_given_back_is_not_a_failure() {
    let limiter = Limiter::new(Arc::new(|| Timestamp(1_000_000)));
    let kept = limiter.reserve("alice").expect("open");
    kept.keep();
    let given_back = limiter.reserve("alice").expect("open");
    assert_eq!(failures(&limiter, "alice"), 2);
    drop(given_back);
    assert_eq!(failures(&limiter, "alice"), 1);
    for _ in 1..FREE_FAILURES {
        limiter.reserve("alice").expect("open").keep();
    }
    assert!(
        limiter.reserve("alice").is_err(),
        "locked after the free ones"
    );
}

/// A limiter on a clock the test moves.
fn limiter_at(free_failures: i64) -> (Limiter, Arc<Mutex<Timestamp>>) {
    let at = Arc::new(Mutex::new(Timestamp(1_000_000_000)));
    let read = Arc::clone(&at);
    let limiter = Limiter::with_free_failures(
        Arc::new(move || *read.lock().expect("clock")),
        free_failures,
    );
    (limiter, at)
}

/// Moves the clock of [`limiter_at`].
fn pass(clock: &Mutex<Timestamp>, d: Duration) {
    let mut at = clock.lock().expect("clock");
    *at = at.add(d);
}

/// People behind one address sign in all day and mistype now and then. The
/// typing errors of hours ago are forgotten, although no hour goes by without
/// a sign-in.
#[tokio::test]
async fn right_sign_ins_do_not_keep_old_failures_of_an_address() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let home = ip("203.0.113.9");
    for n in 0..ADDRESS_FREE_FAILURES + 5 {
        let typo = h
            .service
            .login_from(&format!("typo{n}"), "wrong password", home)
            .await;
        assert!(
            matches!(typo, Err(Error::Users(users::Error::InvalidCredentials))),
            "typing error {n}: {typo:?}"
        );
        for _ in 0..2 {
            h.advance(31 * MINUTE);
            h.service
                .login_from("alice", TEST_PASSWORD, home)
                .await
                .unwrap_or_else(|e| panic!("alice after typing error {n}: {e}"));
        }
    }
}

/// Once an address has waited its lock out, everyone there signs in with the
/// right password, one after the other: none of them locks it again. The next
/// wrong password does, for longer than the one before.
#[tokio::test]
async fn a_right_password_never_locks_the_address_again() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    let home = ip("203.0.113.9");
    h.create_user("alice", false).await;
    h.create_user("bob", false).await;
    for n in 0..ADDRESS_FREE_FAILURES {
        let _ = h
            .service
            .login_from(&format!("typo{n}"), "wrong password", home)
            .await;
    }
    assert!(matches!(
        h.service.login_from("alice", TEST_PASSWORD, home).await,
        Err(Error::TooManyAttempts(_))
    ));
    h.advance(MINUTE);
    for name in ["alice", "bob", "alice"] {
        h.service
            .login_from(name, TEST_PASSWORD, home)
            .await
            .unwrap_or_else(|e| panic!("{name} after the wait: {e}"));
    }
    let _ = h.service.login_from("typo", "wrong password", home).await;
    match h.service.login_from("alice", TEST_PASSWORD, home).await {
        Err(Error::TooManyAttempts(wait)) => assert_eq!(wait, 2 * MINUTE),
        other => panic!("not locked: {other:?}"),
    }
}

/// A guesser who has an account of their own signs in with it between the
/// guesses. It buys no guess: the address is locked after the same number,
/// each lock lasts as long, and the count is kept as long.
#[tokio::test]
async fn an_account_of_their_own_does_not_help_a_guesser() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("mallory", false).await;
    let from = ip("203.0.113.9");
    let mut victim = 0;
    let mut guess = || {
        victim += 1;
        let service = &h.service;
        async move {
            service
                .login_from(&format!("victim{victim}"), "wrong password", from)
                .await
        }
    };
    let wrong =
        |r: &Result<LoginResult>| matches!(r, Err(Error::Users(users::Error::InvalidCredentials)));
    let own = || h.service.login_from("mallory", TEST_PASSWORD, from);
    for n in 1..ADDRESS_FREE_FAILURES {
        assert!(wrong(&guess().await), "guess {n}");
        own().await.expect("own account");
    }
    // Not yet an hour since the last guess: nothing is forgotten.
    h.advance(30 * MINUTE);
    own().await.expect("own account");
    h.advance(29 * MINUTE);
    own().await.expect("own account");
    assert!(wrong(&guess().await), "the last free guess");
    for minutes in [1, 2, 4, 8, 15, 15] {
        h.advance(Duration(minutes * MINUTE.0 - 1_000_000));
        assert!(
            matches!(guess().await, Err(Error::TooManyAttempts(_))),
            "1 ms before {minutes} minutes"
        );
        assert!(matches!(own().await, Err(Error::TooManyAttempts(_))));
        h.advance(Duration(1_000_000));
        own().await.expect("own account after the lock");
        assert!(wrong(&guess().await), "after {minutes} minutes");
    }
}

/// The owner signs in from one device after the other while strangers have the
/// username throttled: no sign-in uses up a guess, and none gives the
/// strangers one.
#[tokio::test]
async fn the_owner_signing_in_leaves_the_username_throttle_as_it_was() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let mut address = 0u32;
    let mut login = |password: &'static str| {
        address += 1;
        let peer = ip(&format!("198.51.{}.{}", address / 250, address % 250 + 1));
        let service = &h.service;
        async move { service.login_from("alice", password, peer).await }
    };
    let wrong =
        |r: &Result<LoginResult>| matches!(r, Err(Error::Users(users::Error::InvalidCredentials)));
    for _ in 0..USERNAME_FREE_FAILURES {
        assert!(wrong(&login("wrong password").await));
    }
    for round in 0..5 {
        h.advance(Duration(USERNAME_THROTTLE_MS * 1_000_000));
        for _ in 0..3 {
            login(TEST_PASSWORD)
                .await
                .unwrap_or_else(|e| panic!("the owner, round {round}: {e}"));
        }
        assert!(wrong(&login("wrong password").await), "round {round}");
        assert!(
            matches!(
                login("wrong password").await,
                Err(Error::TooManyAttempts(_))
            ),
            "a second guess in round {round}"
        );
    }
    // The owner signs in every half hour; an hour after the last guess the
    // count starts again.
    for _ in 0..3 {
        h.advance(30 * MINUTE);
        login(TEST_PASSWORD).await.expect("the owner");
    }
    for _ in 0..2 {
        assert!(wrong(&login("wrong password").await), "a new count");
    }
}

/// An attempt that one count refuses checks no password, so it leaves the
/// other counts as they were: a locked address cannot hold the throttle of a
/// username.
#[tokio::test]
async fn a_refused_attempt_does_not_hold_the_username_throttle() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    for _ in 0..ADDRESS_FREE_FAILURES + 5 {
        h.service.addresses.fail("203.0.113.9");
    }
    for _ in 0..USERNAME_FREE_FAILURES {
        h.service.usernames.fail("alice");
    }
    h.advance(Duration(USERNAME_THROTTLE_MS * 1_000_000));
    assert!(matches!(
        h.service
            .login_from("alice", "wrong password", ip("203.0.113.9"))
            .await,
        Err(Error::TooManyAttempts(_))
    ));
    h.service
        .login_from("alice", TEST_PASSWORD, ip("198.51.100.4"))
        .await
        .expect("the owner on another address");
}

/// A right password clears the count of the account, but not a guess that is
/// still being checked: that one counts when it turns out wrong.
#[test]
fn a_reset_keeps_the_guesses_being_checked() {
    let (limiter, _clock) = limiter_at(3);
    let guesses = [limiter.reserve("alice"), limiter.reserve("alice")];
    limiter.reset("alice");
    for guess in guesses {
        guess.expect("open").keep();
    }
    limiter.reserve("alice").expect("the third").keep();
    assert!(limiter.blocked("alice").is_some());
}

/// Slots taken at once and finished in any order: whatever happens, a right
/// password leaves the limiter as if it had never come. Every sequence of the
/// steps below runs twice, once without the right passwords.
#[test]
fn right_passwords_leave_no_trace_in_any_order_of_slots() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Step {
        /// Take a slot for a password that is wrong, or right.
        Take {
            wrong: bool,
        },
        FinishOldest,
        FinishNewest,
        Wait(Duration),
    }
    const STEPS: [Step; 6] = [
        Step::Take { wrong: true },
        Step::Take { wrong: false },
        Step::FinishOldest,
        Step::FinishNewest,
        Step::Wait(MINUTE),
        Step::Wait(Duration(31 * MINUTE.0)),
    ];
    const LENGTH: u32 = 7;
    let wait = |l: &Limiter| l.blocked("k").map_or(0, |d| d.0);

    let mut locked_runs = 0;
    for run in 0..STEPS.len().pow(LENGTH) {
        let steps: Vec<Step> = (0..LENGTH)
            .map(|n| STEPS[run / STEPS.len().pow(n) % STEPS.len()])
            .collect();
        let (limiter, clock) = limiter_at(2);
        let (without, other_clock) = limiter_at(2);
        // The slot, and for a wrong password its slot in the other limiter.
        let mut open: Vec<(Slot<'_>, Option<Slot<'_>>)> = Vec::new();
        let finish = |(slot, twin): (Slot<'_>, Option<Slot<'_>>)| match twin {
            Some(twin) => {
                slot.keep();
                twin.keep();
            }
            None => {
                let before = wait(&limiter);
                drop(slot);
                assert!(wait(&limiter) <= before, "a longer lock: {steps:?}");
            }
        };
        for step in &steps {
            match step {
                Step::Take { wrong } => {
                    if let Ok(slot) = limiter.reserve("k") {
                        let twin = wrong.then(|| without.reserve("k").expect("not looser"));
                        open.push((slot, twin));
                    }
                }
                Step::FinishOldest if !open.is_empty() => finish(open.remove(0)),
                Step::FinishNewest => open.pop().into_iter().for_each(finish),
                Step::FinishOldest => {}
                Step::Wait(d) => {
                    pass(&clock, *d);
                    pass(&other_clock, *d);
                }
            }
            if open.is_empty() {
                assert_eq!(wait(&limiter), wait(&without), "{steps:?}");
            }
        }
        open.drain(..).for_each(finish);
        assert_eq!(wait(&limiter), wait(&without), "{steps:?}");
        // The counts are the same too: the next wrong password locks both
        // for the same time, or neither.
        limiter.fail("k");
        without.fail("k");
        assert_eq!(wait(&limiter), wait(&without), "{steps:?}");
        locked_runs += usize::from(wait(&limiter) > 0);
    }
    assert!(locked_runs > 0, "some runs reach a lock");
}

/// A sign-in with a name no account can have (after the case is folded) is
/// refused before it reaches the limiters: it holds no key (a request body may be a megabyte, and a
/// limiter keeps its keys), counts nothing, and is never told to wait.
#[tokio::test]
async fn a_name_no_account_can_have_never_becomes_a_limiter_key() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let megabyte = "a".repeat(1 << 20);
    for name in [megabyte.as_str(), "", "al", "alice smith", "alice@"] {
        for _ in 0..(ADDRESS_FREE_FAILURES + 5) {
            let got = h.service.login_from(name, "wrong", ip("203.0.113.9")).await;
            assert!(
                matches!(got, Err(Error::Users(users::Error::InvalidCredentials))),
                "{} bytes: {got:?}",
                name.len()
            );
        }
    }
    for limiter in [
        &h.service.limiter,
        &h.service.addresses,
        &h.service.usernames,
    ] {
        assert_eq!(limiter.entries().len(), 0);
    }
    // The address was never counted, so a real sign-in from it still works.
    h.service
        .login_from("alice", TEST_PASSWORD, ip("203.0.113.9"))
        .await
        .expect("sign in");
}

/// Every key the sign-in limiters hold is short, whatever is sent: the
/// username rule caps the name and the address key is an address.
#[tokio::test]
async fn limiter_keys_stay_short() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    let longest = "z".repeat(32);
    let _ = h
        .service
        .login_from(
            &longest,
            "wrong",
            ip("2001:db8:ffff:ffff:ffff:ffff:ffff:ffff"),
        )
        .await;
    for limiter in [
        &h.service.limiter,
        &h.service.addresses,
        &h.service.usernames,
    ] {
        let entries = limiter.entries();
        assert_eq!(entries.len(), 1);
        assert!(entries.keys().all(|key| key.len() <= 32 + 1 + 45));
    }
}

// --- devices -----------------------------------------------------------

const DEVICE: &str = "5f0c3a3c-7b1e-4c55-9a52-2f6b1c0e8d11";

#[tokio::test]
async fn a_device_has_one_open_session() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    let alice = h.create_user("alice", false).await;
    let first = h
        .service
        .login_device("alice", TEST_PASSWORD, ip("192.0.2.10"), DEVICE)
        .await
        .expect("first sign-in");
    let other = h
        .service
        .login_device("alice", TEST_PASSWORD, ip("192.0.2.10"), "another-device")
        .await
        .expect("other device");
    let second = h
        .service
        .login_device("alice", TEST_PASSWORD, ip("192.0.2.10"), DEVICE)
        .await
        .expect("second sign-in");
    assert!(
        h.service.authenticate(&first.token).await.is_err(),
        "the old session ended"
    );
    let now = h
        .service
        .authenticate(&second.token)
        .await
        .expect("new session");
    assert_eq!(now.session.device_id.as_deref(), Some(DEVICE));
    h.service
        .authenticate(&other.token)
        .await
        .expect("other device kept");
    assert!(h
        .users
        .device_session_open(&alice.id, DEVICE)
        .await
        .unwrap());
}

#[tokio::test]
async fn sign_ins_at_once_from_one_device_leave_one_session() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let service = &h.service;
    let results = futures_util::future::join_all(
        (0..4).map(|_| service.login_device("alice", TEST_PASSWORD, ip("192.0.2.10"), DEVICE)),
    )
    .await;
    let mut open = 0;
    for result in results {
        let login = result.expect("sign-in");
        if service.authenticate(&login.token).await.is_ok() {
            open += 1;
        }
    }
    assert_eq!(open, 1);
}

#[tokio::test]
async fn a_known_device_signs_in_while_the_account_is_blocked() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let from = ip("192.0.2.10");
    h.service
        .login_device("alice", TEST_PASSWORD, from, DEVICE)
        .await
        .expect("first sign-in");
    for _ in 0..FREE_FAILURES {
        let _ = h
            .service
            .login_from("alice", "wrong password!!", from)
            .await;
    }
    assert!(matches!(
        h.service.login_from("alice", TEST_PASSWORD, from).await,
        Err(Error::TooManyAttempts(_))
    ));
    assert!(matches!(
        h.service
            .login_device("alice", TEST_PASSWORD, from, "unknown-device")
            .await,
        Err(Error::TooManyAttempts(_))
    ));
    // The known device gets in, again and again, and takes no slot.
    for _ in 0..3 {
        h.service
            .login_device("alice", TEST_PASSWORD, from, DEVICE)
            .await
            .expect("known device");
    }
    let account = format!("alice@{}", address_key(from.unwrap()));
    assert_eq!(failures(&h.service.limiter, &account), FREE_FAILURES);
    // A wrong password from it still counts on the account.
    assert!(matches!(
        h.service
            .login_device("alice", "wrong password!!", from, DEVICE)
            .await,
        Err(Error::Users(users::Error::InvalidCredentials))
    ));
    assert_eq!(failures(&h.service.limiter, &account), FREE_FAILURES + 1);
}

#[tokio::test]
async fn wrong_passwords_from_a_known_device_block_that_device() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let from = ip("192.0.2.10");
    h.service
        .login_device("alice", TEST_PASSWORD, from, DEVICE)
        .await
        .expect("first sign-in");
    for _ in 0..FREE_FAILURES {
        assert!(matches!(
            h.service
                .login_device("alice", "wrong password!!", ip("198.51.100.7"), DEVICE)
                .await,
            Err(Error::Users(users::Error::InvalidCredentials))
        ));
    }
    assert!(matches!(
        h.service
            .login_device("alice", TEST_PASSWORD, from, DEVICE)
            .await,
        Err(Error::TooManyAttempts(_))
    ));
    h.advance(16 * MINUTE);
    h.service
        .login_device("alice", TEST_PASSWORD, from, DEVICE)
        .await
        .expect("after the wait");
}

#[tokio::test]
async fn a_device_whose_session_ended_is_not_known() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    let from = ip("192.0.2.10");
    let first = h
        .service
        .login_device("alice", TEST_PASSWORD, from, DEVICE)
        .await
        .expect("first sign-in");
    h.service.logout(&first.token).await.expect("logout");
    for _ in 0..FREE_FAILURES {
        let _ = h
            .service
            .login_from("alice", "wrong password!!", from)
            .await;
    }
    assert!(matches!(
        h.service
            .login_device("alice", TEST_PASSWORD, from, DEVICE)
            .await,
        Err(Error::TooManyAttempts(_))
    ));
}

// --- usernames ---------------------------------------------------------

#[tokio::test]
async fn a_username_matches_in_any_case() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    let alice = h.create_user("alice", false).await;
    for typed in ["alice", "Alice", "ALICE"] {
        let login = h
            .service
            .login_from(typed, TEST_PASSWORD, ip("192.0.2.10"))
            .await
            .expect(typed);
        assert_eq!(login.user.id, alice.id, "{typed}");
        let device = h
            .service
            .login_device(typed, TEST_PASSWORD, ip("192.0.2.10"), DEVICE)
            .await
            .expect(typed);
        assert_eq!(device.user.id, alice.id, "{typed}");
    }
}

#[tokio::test]
async fn a_change_of_case_is_not_a_new_count() {
    let h = Harness::new(ten_hours(), thirty_hours()).await;
    h.create_user("alice", false).await;
    for n in 0..FREE_FAILURES {
        let typed = if n % 2 == 0 { "Alice" } else { "aLiCe" };
        assert!(matches!(
            h.service
                .login_from(typed, "wrong password", ip("203.0.113.9"))
                .await,
            Err(Error::Users(users::Error::InvalidCredentials))
        ));
    }
    assert!(matches!(
        h.service
            .login_from("ALICE", TEST_PASSWORD, ip("203.0.113.9"))
            .await,
        Err(Error::TooManyAttempts(_))
    ));
}
