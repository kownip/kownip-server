//! The service routes: health, server information, the spec itself, metrics.

use super::{get, Gate, Report};

pub(super) async fn run() -> Report {
    let g = Gate::new().await;
    g.send(get("/healthz").anon(), 200).await;
    let info = g.send(get("/api/v1/server").anon(), 200).await;
    assert_eq!(info.s("name"), info.json["name"].as_str().unwrap_or(""));
    assert_eq!(info.s("id").len(), 32);
    g.send(get("/api/v1/auth/setup").anon(), 200).await;
    g.send(get("/openapi.json"), 200).await;
    g.send(get("/openapi.yaml"), 200).await;
    g.send(get("/metrics"), 200).await;
    g.send(get("/metrics").anon().remote(), 404).await;
    g.report()
}
