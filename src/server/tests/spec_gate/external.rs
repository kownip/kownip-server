//! Signing in to kownip with an outside provider: the admin's provider and
//! approval routes, the start and the callback, against the mock provider.

use serde_json::{json, Value};

use super::{delete, get, post, put, Answer, Gate, Report, Req};
use kownip_mocks::oidc::Provider as MockProvider;

const PUBLIC: &str = "https://media.example.com";
const PROVIDERS: &str = "/api/v1/admin/sign-in-providers";
const PROVIDER: &str = "/api/v1/admin/sign-in-providers/{id}";
const START: &str = "/api/v1/auth/external/{id}/start";
const CALLBACK: &str = "/auth/external/{provider}/callback";

fn provider(label: &str, issuer: &str, enabled: bool, unknown: &str) -> Value {
    json!({
        "label": label,
        "issuer": issuer,
        "client_id": "moss",
        "client_secret": "s3cret",
        "allow_http": true,
        "enabled": enabled,
        "unknown_users": unknown,
    })
}

/// A whole sign-in of `sub` at `mock` through provider `id`; answers where
/// the callback sends the browser.
async fn sign_in(g: &Gate, mock: &MockProvider, id: &str, sub: &str) -> String {
    let start = post(START)
        .p("id", id)
        .anon()
        .header("origin", PUBLIC)
        .json(json!({"next": "/"}));
    finish(g, mock, id, sub, start).await.header("location")
}

/// The session token a callback answer sets, if any.
fn session_token(answer: &Answer) -> Option<String> {
    answer
        .headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|c| c.split(';').next()?.split_once('='))
        .find(|(name, value)| name.ends_with("moss_session") && !value.is_empty())
        .map(|(_, value)| value.to_string())
}

/// Runs the flow `start` begins: `sub` signs in at `mock`, and the browser
/// comes back to the callback of provider `id`.
async fn finish(g: &Gate, mock: &MockProvider, id: &str, sub: &str, start: Req) -> Answer {
    let started = g.send(start, 200).await;
    let cookie = started.header("set-cookie");
    let binding = cookie.split(';').next().expect("cookie pair").to_string();
    let back = mock.authorize(&started.s("redirect_to"), sub, json!({}));
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("code", &back.code)
        .append_pair("state", &back.state)
        .append_pair("iss", &mock.issuer)
        .finish();
    g.send(
        get(CALLBACK)
            .p("provider", id)
            .q(&query)
            .anon()
            .header("cookie", &binding),
        303,
    )
    .await
}

pub(super) async fn run() -> Report {
    let mock = MockProvider::start("moss", "s3cret").await;
    let other = MockProvider::start("moss", "s3cret").await;
    let g = Gate::with(crate::app::Deps::default(), |cfg| {
        cfg.public_url = PUBLIC.into();
    })
    .await;

    // Administration.
    g.send(
        post(PROVIDERS).json(provider("", &mock.issuer, false, "create")),
        400,
    )
    .await;
    let id = g
        .send(
            post(PROVIDERS).json(provider("Home ID", &mock.issuer, false, "create")),
            201,
        )
        .await
        .s("id");
    g.send(
        post(PROVIDERS).json(provider("Home ID", &other.issuer, false, "create")),
        409,
    )
    .await;
    other.faults(|f| f.discovery_status = Some(503));
    g.send(
        post(PROVIDERS).json(provider("Other", &other.issuer, true, "create")),
        502,
    )
    .await;
    let other_id = g
        .send(
            post(PROVIDERS).json(provider("Other", &other.issuer, false, "refuse")),
            201,
        )
        .await
        .s("id");
    g.send(
        post("/api/v1/admin/sign-in-providers/{id}/test").p("id", &other_id),
        502,
    )
    .await;
    other.faults(|f| f.discovery_status = None);
    g.send(
        post("/api/v1/admin/sign-in-providers/{id}/test").p("id", &id),
        200,
    )
    .await;
    g.send(get(PROVIDERS), 200).await;
    g.send(get(PROVIDER).p("id", &id), 200).await;
    g.send(
        put(PROVIDER)
            .p("id", &id)
            .json(provider("Home ID", &mock.issuer, true, "create")),
        200,
    )
    .await;
    g.send(
        put(PROVIDER)
            .p("id", &id)
            .json(provider("Home ID", "not a url", true, "create")),
        400,
    )
    .await;
    g.send(
        put(PROVIDER)
            .p("id", &other_id)
            .json(provider("Other", &mock.issuer, false, "refuse")),
        409,
    )
    .await;

    // The button shows, and starts are checked.
    let info = g.send(get("/api/v1/server").anon(), 200).await;
    assert_eq!(
        info.json["signin"]["providers"][0]["id"],
        json!(id),
        "{}",
        info.json
    );
    g.send(
        post(START)
            .p("id", &id)
            .anon()
            .header("origin", "https://evil.example.com")
            .json(json!({})),
        403,
    )
    .await;
    g.send(
        post(START)
            .p("id", &other_id)
            .anon()
            .header("origin", PUBLIC)
            .json(json!({})),
        409,
    )
    .await;

    // A first sign-in makes an account; one with the wrong cookie fails.
    let start = post(START)
        .p("id", &id)
        .anon()
        .header("origin", PUBLIC)
        .json(json!({"next": "/"}));
    let first = finish(&g, &mock, &id, "sub-1", start).await;
    assert_eq!(first.header("location"), format!("{PUBLIC}/app/#/"));
    let carol = session_token(&first).expect("a session cookie");
    links(&g, &mock, &id, &other_id, &carol).await;
    let refused = g
        .send(
            get(CALLBACK).p("provider", &id).q("state=made-up").anon(),
            303,
        )
        .await;
    assert_eq!(
        refused.header("location"),
        format!("{PUBLIC}/app/#/login?signin_error=signin_expired&provider={id}")
    );

    // Approvals.
    g.send(
        put(PROVIDER)
            .p("id", &id)
            .json(provider("Home ID", &mock.issuer, true, "pending")),
        200,
    )
    .await;
    for sub in ["sub-2", "sub-3"] {
        let to = sign_in(&g, &mock, &id, sub).await;
        assert!(
            to.ends_with(&format!(
                "signin_error=signin_pending_approval&provider={id}"
            )),
            "{to}"
        );
    }
    let waiting = g.send(get("/api/v1/admin/sign-in-approvals"), 200).await;
    let user = |n: usize| {
        waiting.json["items"][n]["user_id"]
            .as_str()
            .expect("user id")
            .to_string()
    };
    g.send(
        post("/api/v1/admin/sign-in-approvals/{user_id}/approve").p("user_id", user(0)),
        204,
    )
    .await;
    g.send(
        delete("/api/v1/admin/sign-in-approvals/{user_id}").p("user_id", user(1)),
        204,
    )
    .await;

    // Deleting a provider people depend on.
    g.send(delete(PROVIDER).p("id", &id), 409).await;
    g.send(delete(PROVIDER).p("id", &id).q("dependents=keep"), 400)
        .await;
    g.send(delete(PROVIDER).p("id", &id).q("dependents=remove"), 204)
        .await;
    g.send(delete(PROVIDER).p("id", &other_id), 204).await;
    g.report()
}

const MY_LINKS: &str = "/api/v1/me/sign-in-links";
const MY_LINK: &str = "/api/v1/me/sign-in-links/{id}";
const LINK_START: &str = "/api/v1/me/sign-in-links/{provider_id}/start";

/// Links and unlinks: `carol` is the session of a user the provider made,
/// whose only way in is the link.
async fn links(g: &Gate, mock: &MockProvider, id: &str, off_id: &str, carol: &str) {
    let carol_id = g
        .send(get("/api/v1/auth/me").token(carol), 200)
        .await
        .s("id");
    let mine = g.send(get(MY_LINKS).token(carol), 200).await;
    let carol_link = mine.json["items"][0]["id"]
        .as_str()
        .expect("link id")
        .to_string();
    g.send(delete(MY_LINK).p("id", &carol_link).token(carol), 409)
        .await;

    // The admin links an account of their own (their session is fresh).
    let start = post(LINK_START)
        .p("provider_id", id)
        .header("origin", PUBLIC);
    let linked = finish(g, mock, id, "admin-sub", start).await;
    assert_eq!(
        linked.header("location"),
        format!("{PUBLIC}/app/#/preferences/security?linked={id}")
    );
    g.send(
        post(LINK_START)
            .p("provider_id", id)
            .header("origin", "https://evil.example.com"),
        403,
    )
    .await;
    g.send(
        post(LINK_START)
            .p("provider_id", off_id)
            .header("origin", PUBLIC),
        409,
    )
    .await;
    let own = g.send(get(MY_LINKS), 200).await;
    let own_link = own.json["items"][0]["id"]
        .as_str()
        .expect("link id")
        .to_string();
    g.send(delete(MY_LINK).p("id", &own_link), 204).await;

    let user_links = "/api/v1/admin/users/{id}/sign-in-links";
    g.send(get(user_links).p("id", &carol_id), 200).await;
    // As an administrator she still cannot remove her own last way in.
    g.env
        .app
        .users
        .set_admin(&carol_id, true)
        .await
        .expect("admin");
    g.send(
        delete("/api/v1/admin/users/{id}/sign-in-links/{link_id}")
            .token(carol)
            .p("id", &carol_id)
            .p("link_id", &carol_link),
        409,
    )
    .await;
    g.send(
        delete("/api/v1/admin/users/{id}/sign-in-links/{link_id}")
            .p("id", &carol_id)
            .p("link_id", &carol_link),
        204,
    )
    .await;
    // Carol's session came from that link: the admin unlink ended it.
    g.send(get("/api/v1/auth/me").token(carol), 401).await;
}
