//! Who reaches the bug reports (the `bug-reports` feature): admins, and nobody
//! at all in a build without the feature. The routes themselves are tested in
//! `moss_admin::bug_reports`.

use http::Method;

use super::app_tests::new_env;

const BASE: &str = "/api/v1/admin/bug-reports";

#[cfg(not(feature = "bug-reports"))]
#[tokio::test]
async fn a_plain_build_has_no_bug_reports() {
    let env = new_env().await;
    for path in ["", "/drafts/new", "/drafts/new/images"] {
        for method in [Method::GET, Method::POST, Method::PUT] {
            let (status, body, _) = env.call(method, &format!("{BASE}{path}"), None).await;
            assert_eq!(status, 404);
            assert_eq!(body["error"]["details"]["resource"], "endpoint");
        }
    }
    assert!(!std::path::Path::new(&env.app.config.data_dir)
        .join("bug-reports")
        .exists());
}

#[cfg(feature = "bug-reports")]
mod with_the_feature {
    use super::*;
    use crate::server::app_tests::sign_in;
    use crate::server::tests::test_server;
    use axum::body::Body;
    use http::{header, Request};
    use serde_json::json;

    #[tokio::test]
    async fn only_admins_reach_them() {
        let env = new_env().await;
        let viewer = sign_in(&env, "carol", false).await;
        let text = || Some(json!({ "text": "Broken" }));
        for (token, want) in [(None, 401), (Some(viewer.as_str()), 403)] {
            let (status, ..) = env.call_with(token, Method::POST, BASE, text()).await;
            assert_eq!(status, want);
            let (status, ..) = env.call_with(token, Method::GET, BASE, None).await;
            assert_eq!(status, want);
        }
        let (status, ticket, _) = env.call(Method::POST, BASE, text()).await;
        assert_eq!(status, 201);
        assert_eq!(ticket["reporter"]["name"], "admin");
        let (_, list, _) = env.call(Method::GET, BASE, None).await;
        assert_eq!(list["items"][0]["id"], ticket["id"]);
    }

    /// The image upload takes a body that is not JSON, so only the check of the
    /// page's address stops another site from sending one with the cookie.
    #[tokio::test]
    async fn another_site_cannot_send_an_image() {
        let server = test_server(false).await;
        server.create_user("alice", true).await;
        let token = server.token("alice").await;
        let upload = |origin: &'static str| {
            Request::builder()
                .method(Method::POST)
                .uri(format!("{BASE}/drafts/new/images"))
                .header(header::HOST, "moss.lan:8080")
                .header(header::COOKIE, format!("moss_session={token}"))
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("not an image"))
                .expect("request")
        };
        assert_eq!(server.send(upload("http://evil.lan")).await.status, 403);
        // The own page passes that check, and gets as far as the image's bytes.
        assert_eq!(
            server.send(upload("http://moss.lan:8080")).await.status,
            415
        );
    }
}
