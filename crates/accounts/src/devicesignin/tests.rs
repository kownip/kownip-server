//! Device sign-in tests, with an injectable clock.

use std::sync::{Arc, Mutex};

use super::*;
use moss_platform::db::dbtest;
use moss_platform::timestamp::SECOND;

const PASSWORD: &str = "correct horse battery";
const START: i64 = 1_772_600_767_000;

struct Harness {
    service: Service,
    users: Arc<users::Service>,
    clock: Arc<Mutex<Timestamp>>,
    db: Db,
    _test_db: dbtest::TestDb,
}

impl Harness {
    async fn new() -> Harness {
        let test_db = dbtest::open_test_db().await;
        let db = test_db.db().clone();
        let clock = Arc::new(Mutex::new(Timestamp(START)));
        let read = Arc::clone(&clock);
        let now: users::Clock = Arc::new(move || *read.lock().expect("clock"));
        let users = Arc::new(users::Service::with_clock(
            users::Store::new(db.clone()),
            Arc::clone(&now),
        ));
        let auth = Arc::new(auth::Service::new(
            Arc::clone(&users),
            auth::Config {
                now: Arc::clone(&now),
                ..auth::Config::default()
            },
        ));
        let service = Service::new(db.clone(), Arc::clone(&users), auth, now);
        Harness {
            service,
            users,
            clock,
            db,
            _test_db: test_db,
        }
    }

    async fn user(&self, name: &str) -> users::User {
        self.users
            .create(name, "", PASSWORD, false)
            .await
            .expect("create user")
    }

    fn advance(&self, by: Duration) {
        let mut now = self.clock.lock().expect("clock");
        *now = now.add(by);
    }

    async fn start(&self) -> Started {
        self.service.start(tv(), None).await.expect("start")
    }
}

fn tv() -> Device {
    Device {
        app_name: "Infuse".into(),
        app_version: "8.1".into(),
        device_id: "device-1".into(),
        device_name: "Living room TV".into(),
    }
}

fn address(last: u8) -> Option<IpAddr> {
    Some(IpAddr::from([192, 0, 2, last]))
}

#[tokio::test]
async fn approve_then_redeem() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    assert_eq!(started.code.len(), CODE_DIGITS);
    assert!(started.code.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(started.expires_at, Timestamp(START).add(TTL));

    let polled = h.service.poll(&started.secret).await.expect("poll");
    assert_eq!(polled.state, State::Pending);
    assert_eq!(polled.code, started.code);
    assert_eq!(polled.device, tv());
    assert!(matches!(
        h.service.redeem(&started.secret).await,
        Err(Error::Pending)
    ));

    let found = h
        .service
        .find(&alice.id, &started.code)
        .await
        .expect("find");
    assert_eq!(found.device, tv());
    assert_eq!(found.state, State::Pending);
    let approved = h
        .service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    assert_eq!(approved.state, State::Approved);
    for _ in 0..2 {
        let polled = h.service.poll(&started.secret).await.expect("poll");
        assert_eq!(polled.state, State::Approved);
        assert_eq!(polled.code, started.code);
    }

    let redeemed = h.service.redeem(&started.secret).await.expect("redeem");
    assert_eq!(redeemed.session.user.id, alice.id);
    assert_eq!(redeemed.device, tv());
    let (_, user) = h
        .users
        .lookup_session(&redeemed.session.token)
        .await
        .expect("the session works");
    assert_eq!(user.id, alice.id);
}

#[tokio::test]
async fn a_retry_of_the_redeem_gives_the_same_session() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    h.service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    let first = h.service.redeem(&started.secret).await.expect("redeem");
    let again = h.service.redeem(&started.secret).await.expect("retry");
    assert_eq!(again.session.token, first.session.token);
    assert_eq!(again.session.expires_at, first.session.expires_at);
    let n: i64 =
        h.db.query("SELECT COUNT(*) AS n FROM auth_sessions WHERE user_id = ?")
            .bind(alice.id.clone())
            .fetch_one(&h.db)
            .await
            .expect("count")
            .get("n")
            .expect("n");
    assert_eq!(n, 1, "one sign-in gives one session");
    // The token is not stored as plain text.
    let seal: String =
        h.db.query("SELECT session_seal FROM device_signins")
            .fetch_one(&h.db)
            .await
            .expect("row")
            .get("session_seal")
            .expect("seal");
    assert!(!seal.contains(&first.session.token));
    assert_ne!(seal, hex::encode(&first.session.token));
}

#[tokio::test]
async fn redeems_at_the_same_time_give_one_session() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    h.service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    let (a, b) = tokio::join!(
        h.service.redeem(&started.secret),
        h.service.redeem(&started.secret)
    );
    let (a, b) = (a.expect("first"), b.expect("second"));
    assert_eq!(a.session.token, b.session.token);
    let open: i64 = h
        .db
        .query("SELECT COUNT(*) AS n FROM auth_sessions WHERE user_id = ? AND revoked_at IS NULL")
        .bind(alice.id.clone())
        .fetch_one(&h.db)
        .await
        .expect("count")
        .get("n")
        .expect("n");
    assert_eq!(open, 1);
}

#[tokio::test]
async fn an_ended_session_is_not_given_again() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    h.service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    let first = h.service.redeem(&started.secret).await.expect("redeem");
    h.service
        .auth
        .logout(&first.session.token)
        .await
        .expect("logout");
    assert!(matches!(
        h.service.redeem(&started.secret).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn a_sign_in_expires() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let waiting = h.start().await;
    let approved = h.start().await;
    h.service
        .approve(&alice.id, &approved.code)
        .await
        .expect("approve");
    h.advance(TTL);
    for secret in [&waiting.secret, &approved.secret] {
        assert!(matches!(h.service.poll(secret).await, Err(Error::NotFound)));
        assert!(matches!(
            h.service.redeem(secret).await,
            Err(Error::NotFound)
        ));
    }
    assert!(matches!(
        h.service.approve(&alice.id, &waiting.code).await,
        Err(Error::NotFound)
    ));
    // The next start deletes the expired rows.
    h.start().await;
    let n: i64 =
        h.db.query("SELECT COUNT(*) AS n FROM device_signins")
            .fetch_one(&h.db)
            .await
            .expect("count")
            .get("n")
            .expect("n");
    assert_eq!(n, 1);
}

#[tokio::test]
async fn another_user_cannot_take_an_approved_sign_in() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let bob = h.user("bob").await;
    let started = h.start().await;
    h.service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    assert!(matches!(
        h.service.approve(&bob.id, &started.code).await,
        Err(Error::Approved)
    ));
    assert!(matches!(
        h.service.deny(&bob.id, &started.code).await,
        Err(Error::Approved)
    ));
    assert!(matches!(
        h.service.find(&bob.id, &started.code).await,
        Err(Error::Approved)
    ));
    let redeemed = h.service.redeem(&started.secret).await.expect("redeem");
    assert_eq!(redeemed.session.user.id, alice.id);
}

#[tokio::test]
async fn a_denied_sign_in_is_gone() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    h.service
        .deny(&alice.id, &started.code)
        .await
        .expect("deny");
    assert!(matches!(
        h.service.poll(&started.secret).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        h.service.redeem(&started.secret).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        h.service.approve(&alice.id, &started.code).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn wrong_codes_are_limited_per_user() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let bob = h.user("bob").await;
    let started = h.start().await;
    let wrong = if started.code == "000000" {
        "000001"
    } else {
        "000000"
    };
    for _ in 0..10 {
        assert!(matches!(
            h.service.approve(&alice.id, wrong).await,
            Err(Error::NotFound)
        ));
    }
    // A blocked user is refused even with the right code.
    assert!(matches!(
        h.service.approve(&alice.id, &started.code).await,
        Err(Error::TooManyAttempts(_))
    ));
    assert!(matches!(
        h.service.find(&alice.id, &started.code).await,
        Err(Error::TooManyAttempts(_))
    ));
    // Another user is not blocked.
    h.service
        .approve(&bob.id, &started.code)
        .await
        .expect("approve");
    // The wait ends.
    h.advance(MINUTE);
    let next = h.start().await;
    h.service
        .find(&alice.id, &next.code)
        .await
        .expect("find after the wait");
}

#[tokio::test]
async fn right_codes_do_not_count() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    for _ in 0..12 {
        let started = h.start().await;
        h.service
            .find(&alice.id, &started.code)
            .await
            .expect("find");
        h.service
            .deny(&alice.id, &started.code)
            .await
            .expect("deny");
    }
}

/// Wrong codes of an hour ago are forgotten, also when the user looked at
/// right ones since.
#[tokio::test]
async fn right_codes_do_not_keep_old_wrong_ones() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    for n in 0..20 {
        assert!(
            matches!(
                h.service.find(&alice.id, "not a code").await,
                Err(Error::NotFound)
            ),
            "wrong code {n}"
        );
        for _ in 0..2 {
            h.advance(31 * MINUTE);
            let started = h.start().await;
            h.service
                .find(&alice.id, &started.code)
                .await
                .unwrap_or_else(|e| panic!("a right code after wrong code {n}: {e}"));
        }
    }
}

#[tokio::test]
async fn a_user_without_a_password_signs_in_a_device() {
    let h = Harness::new().await;
    let carol = h.user("carol").await;
    h.db.query("DELETE FROM credentials WHERE user_id = ?")
        .bind(carol.id.clone())
        .execute(&h.db)
        .await
        .expect("drop the password");
    let started = h.start().await;
    h.service
        .approve(&carol.id, &started.code)
        .await
        .expect("approve");
    let redeemed = h.service.redeem(&started.secret).await.expect("redeem");
    assert_eq!(redeemed.session.user.id, carol.id);
}

#[tokio::test]
async fn a_disabled_user_gets_no_session() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    h.service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    h.users
        .set_disabled(&alice.id, true)
        .await
        .expect("disable");
    assert!(matches!(
        h.service.redeem(&started.secret).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn starts_are_limited_per_address() {
    let h = Harness::new().await;
    for _ in 0..STARTS_PER_WINDOW {
        h.service.start(tv(), address(1)).await.expect("start");
    }
    assert!(matches!(
        h.service.start(tv(), address(1)).await,
        Err(Error::RateLimited(_))
    ));
    h.service
        .start(tv(), address(2))
        .await
        .expect("another address");
}

#[tokio::test]
async fn device_fields_are_checked() {
    let h = Harness::new().await;
    let cases = [
        (
            Device {
                app_name: " ".into(),
                ..tv()
            },
            "app_name",
        ),
        (
            Device {
                app_version: "1".repeat(129),
                ..tv()
            },
            "app_version",
        ),
        (
            Device {
                device_id: String::new(),
                ..tv()
            },
            "device_id",
        ),
        (
            Device {
                device_name: "Living\u{7}room".into(),
                ..tv()
            },
            "device_name",
        ),
    ];
    for (device, field) in cases {
        match h.service.start(device, None).await {
            Err(Error::InvalidDevice(got)) if got == field => {}
            other => panic!("{field}: {other:?}"),
        }
    }
    let mut padded = tv();
    padded.device_name = "  Living room TV  ".into();
    let started = h.service.start(padded, None).await.expect("start");
    let polled = h.service.poll(&started.secret).await.expect("poll");
    assert_eq!(polled.device.device_name, "Living room TV");
}

#[tokio::test]
async fn unknown_secrets_and_codes_are_not_found() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    assert!(matches!(h.service.poll("").await, Err(Error::NotFound)));
    assert!(matches!(
        h.service.poll(&"x".repeat(200)).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        h.service.redeem("nope").await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        h.service.find(&alice.id, "12ab56").await,
        Err(Error::NotFound)
    ));
}

#[test]
fn a_seal_opens_only_with_its_secret() {
    let token = "a-session-token-of-forty-three-characters-x";
    let sealed = seal("secret", token);
    assert_eq!(unseal("secret", &sealed).as_deref(), Some(token));
    assert_ne!(unseal("other", &sealed).as_deref(), Some(token));
    let long = "t".repeat(100);
    assert_eq!(unseal("secret", &seal("secret", &long)), Some(long));
}

#[tokio::test]
async fn a_late_approval_leaves_time_to_redeem() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    h.advance(Duration(TTL.0 - SECOND.0));
    let approved = h
        .service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    let now = Timestamp(START).add(Duration(TTL.0 - SECOND.0));
    assert_eq!(approved.expires_at, now.add(REDEEM_TIME));
    h.advance(Duration(REDEEM_TIME.0 - SECOND.0));
    let polled = h.service.poll(&started.secret).await.expect("poll");
    assert_eq!(polled.state, State::Approved);
    assert_eq!(polled.expires_at, approved.expires_at);
    h.service.redeem(&started.secret).await.expect("redeem");
    h.advance(SECOND);
    assert!(matches!(
        h.service.poll(&started.secret).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn an_early_approval_keeps_the_expiry() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let started = h.start().await;
    let approved = h
        .service
        .approve(&alice.id, &started.code)
        .await
        .expect("approve");
    assert_eq!(approved.expires_at, started.expires_at);
}

#[tokio::test]
async fn the_session_belongs_to_the_device() {
    let h = Harness::new().await;
    let alice = h.user("alice").await;
    let mut sessions = Vec::new();
    for _ in 0..2 {
        let started = h.start().await;
        h.service
            .approve(&alice.id, &started.code)
            .await
            .expect("approve");
        let redeemed = h.service.redeem(&started.secret).await.expect("redeem");
        assert_eq!(
            redeemed.session.session.device_id.as_deref(),
            Some(tv().device_id.as_str())
        );
        sessions.push(redeemed.session.token);
    }
    // The second sign-in from the device ended the first one's session.
    assert!(matches!(
        h.users.lookup_session(&sessions[0]).await,
        Err(users::Error::NotFound)
    ));
    h.users
        .lookup_session(&sessions[1])
        .await
        .expect("the new session works");
    // A password sign-in from the device ends it too.
    let login = h
        .service
        .auth
        .login_device("alice", PASSWORD, None, &tv().device_id)
        .await
        .expect("password sign-in");
    assert!(matches!(
        h.users.lookup_session(&sessions[1]).await,
        Err(users::Error::NotFound)
    ));
    h.users
        .lookup_session(&login.token)
        .await
        .expect("the password session works");
}
