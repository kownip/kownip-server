//! The service routes: health, server information, the spec itself, metrics.

use serde_json::json;

use crate::app::Deps;

use super::{get, post, Gate, Report};

pub(super) async fn run() -> Report {
    let g = Gate::with(Deps::default(), |cfg| {
        cfg.public_url = "https://media.example.com".into();
    })
    .await;
    g.send(get("/healthz").anon(), 200).await;
    let info = g.send(get("/api/v1/server").anon(), 200).await;
    assert_eq!(info.s("name"), info.json["name"].as_str().unwrap_or(""));
    assert_eq!(info.s("id").len(), 32);
    let ways = g.send(get("/api/v1/server/addresses").viewer(), 200).await;
    assert_eq!(ways.s("id"), info.s("id"));
    g.send(get("/api/v1/server/addresses").anon(), 401).await;
    let proof = |address: &str| {
        let body = json!({ "challenge": "a0".repeat(32), "address": address });
        post("/api/v1/server/proof").anon().json(body)
    };
    g.send(proof("https://media.example.com"), 200).await;
    g.send(proof("media"), 400).await;
    g.send(proof("http://192.168.1.10:23976").remote(), 403)
        .await;
    g.send(get("/api/v1/auth/setup").anon(), 200).await;
    g.send(get("/openapi.json"), 200).await;
    g.send(get("/openapi.yaml"), 200).await;
    g.send(get("/metrics"), 200).await;
    g.send(get("/metrics").anon().remote(), 404).await;
    g.report()
}
