//! Device sign-in: a device starts, a user approves or denies its code, and
//! the device polls and redeems.

use serde_json::json;

use super::{get, post, Gate, Report};

const START: &str = "/api/v1/auth/device-sign-in";
const POLL: &str = "/api/v1/auth/device-sign-in/poll";
const REDEEM: &str = "/api/v1/auth/device-sign-in/redeem";
const FIND: &str = "/api/v1/me/device-sign-in/{code}";
const APPROVE: &str = "/api/v1/me/device-sign-in/{code}/approve";
const DENY: &str = "/api/v1/me/device-sign-in/{code}/deny";

fn device() -> serde_json::Value {
    json!({"app_name": "Infuse", "app_version": "8.1", "device_id": "tv-1",
        "device_name": "Living room TV"})
}

/// A code no sign-in has: the started codes are random, so one of two
/// fixed codes is free.
fn other_code(code: &str) -> &'static str {
    if code == "000000" {
        "000001"
    } else {
        "000000"
    }
}

pub(super) async fn run() -> Report {
    let g = Gate::new().await;
    let started = g.send(post(START).anon().json(device()), 201).await;
    let (secret, code) = (started.s("secret"), started.s("code"));
    // Without a public URL there is no address to give, whatever the request
    // says its host is.
    let named = g
        .send(
            post(START)
                .anon()
                .header("host", "evil.example")
                .header("x-forwarded-host", "evil.example")
                .json(device()),
            201,
        )
        .await;
    for body in [&started.json, &named.json] {
        assert!(body.get("verification_url").is_none(), "{body}");
        assert!(body.get("verification_url_complete").is_none(), "{body}");
    }
    let mut bad = device();
    bad["device_name"] = json!("");
    let refused = g.send(post(START).anon().json(bad), 400).await;
    assert_eq!(refused.json["error"]["code"], "invalid_device");

    let poll = || post(POLL).anon().json(json!({"secret": secret}));
    let polled = g.send(poll(), 200).await;
    assert_eq!(polled.s("state"), "pending");
    g.send(post(POLL).anon().json(json!({"secret": "nope"})), 404)
        .await;
    let redeem = || post(REDEEM).anon().json(json!({"secret": secret}));
    let early = g.send(redeem(), 409).await;
    assert_eq!(early.json["error"]["code"], "device_sign_in_pending");

    // The viewer looks at the device, then approves it.
    let found = g.send(get(FIND).p("code", &code).viewer(), 200).await;
    assert_eq!(found.s("device_name"), "Living room TV");
    g.send(get(FIND).p("code", other_code(&code)).viewer(), 404)
        .await;
    let approved = g.send(post(APPROVE).p("code", &code).viewer(), 200).await;
    assert_eq!(approved.s("state"), "approved");
    g.send(post(APPROVE).p("code", other_code(&code)).viewer(), 404)
        .await;
    // Another user cannot take it or deny it.
    g.send(post(APPROVE).p("code", &code), 409).await;
    g.send(post(DENY).p("code", &code), 409).await;
    g.send(get(FIND).p("code", &code), 409).await;
    assert_eq!(g.send(poll(), 200).await.s("state"), "approved");

    let session = g.send(redeem(), 200).await;
    let again = g.send(redeem(), 200).await;
    assert_eq!(session.s("token"), again.s("token"));
    assert_eq!(session.json["user"]["username"], "viewer");
    assert!(
        session.header("set-cookie").is_empty(),
        "a device gets no cookie"
    );
    g.send(get("/api/v1/auth/me").token(&session.s("token")), 200)
        .await;
    g.send(post(REDEEM).anon().json(json!({"secret": "nope"})), 404)
        .await;

    // A denied sign-in is gone.
    let denied = g.send(post(START).anon().json(device()), 201).await;
    g.send(post(DENY).p("code", denied.s("code")).viewer(), 204)
        .await;
    g.send(post(DENY).p("code", denied.s("code")).viewer(), 404)
        .await;
    g.send(
        post(POLL)
            .anon()
            .json(json!({"secret": denied.s("secret")})),
        404,
    )
    .await;

    // Wrong codes: the eleventh guess is refused, even a right one.
    let waiting = g.send(post(START).anon().json(device()), 201).await;
    let wrong = other_code(&waiting.s("code"));
    for _ in 0..10 {
        g.send(get(FIND).p("code", wrong), 404).await;
    }
    let limited = g
        .send(post(APPROVE).p("code", waiting.s("code")), 429)
        .await;
    assert_eq!(limited.json["error"]["code"], "too_many_attempts");
    assert!(!limited.header("retry-after").is_empty());

    // Starts from one client address are limited.
    for _ in 0..10 {
        g.send(post(START).anon().remote().json(device()), 201)
            .await;
    }
    let limited = g
        .send(post(START).anon().remote().json(device()), 429)
        .await;
    assert_eq!(limited.json["error"]["code"], "rate_limited");
    g.report()
}

/// With a public URL the device gets the page to open, from the setting only.
pub(super) async fn verification_url() -> Report {
    let g = Gate::with(crate::app::Deps::default(), |cfg| {
        cfg.public_url = "https://media.example.com/tv/".into();
    })
    .await;
    let started = g
        .send(
            post(START)
                .anon()
                .header("host", "evil.example")
                .header("x-forwarded-host", "evil.example")
                .json(device()),
            201,
        )
        .await;
    let code = started.s("code");
    assert_eq!(
        started.s("verification_url"),
        "https://media.example.com/tv/app/#/device"
    );
    assert_eq!(
        started.s("verification_url_complete"),
        format!("https://media.example.com/tv/app/#/device/{code}")
    );
    // The address approves nothing: the device still waits.
    let polled = g
        .send(
            post(POLL)
                .anon()
                .json(json!({"secret": started.s("secret")})),
            200,
        )
        .await;
    assert_eq!(polled.s("state"), "pending");
    g.report()
}
