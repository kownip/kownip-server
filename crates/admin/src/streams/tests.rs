//! The Go tests of `internal/admin/streams`, ported.

use std::sync::Arc;

use ::http::{Method, Request, StatusCode};
use axum::body::Body as HttpBody;
use axum::handler::Handler as _;
use http_body_util::BodyExt as _;
use serde_json::Value;

use super::http::Handler;
use super::*;
use moss_platform::timestamp::Timestamp;

/// 2026-10-29 12:00 UTC.
fn now() -> Timestamp {
    Timestamp(1_793_275_200_000)
}

/// A source that returns a fixed list of sessions.
struct FakeSource(Vec<Session>);

impl Source for FakeSource {
    fn sessions(&self, _now: Timestamp) -> BoxFuture<'_, Vec<Session>> {
        let out = self.0.clone();
        Box::pin(async move { out })
    }
}

fn handler(sessions: Vec<Session>) -> Handler {
    Handler::new(Arc::new(FakeSource(sessions))).with_now(now)
}

async fn get(handler: Handler) -> (StatusCode, Value, String) {
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/v1/admin/streams")
        .body(HttpBody::empty())
        .unwrap();
    let response = super::http::get.call(request, Arc::new(handler)).await;
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value, text)
}

#[tokio::test]
async fn endpoint_json() {
    let episode = Session {
        id: "ep".to_string(),
        user: User {
            id: "local".to_string(),
            name: "local".to_string(),
        },
        item: Item {
            id: "e1".to_string(),
            kind: "episode".to_string(),
            title: "Pilot".to_string(),
            series_id: "show-1".to_string(),
            series_title: "The Show".to_string(),
            season: Some(1),
            episode: Some(0),
            year: Some(2008),
        },
        started_at: now(),
        last_seen_at: now(),
        idle: true,
        mode: "transcode".to_string(),
        play_method: "transcode".to_string(),
        transcode_reason: "burn_subtitle".to_string(),
        ..Session::default()
    };
    let (status, body, _) = get(handler(vec![episode])).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["active"], 1);
    assert_eq!(body["transcodes"], 1);
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item["item"]["kind"], "episode");
    assert_eq!(item["item"]["series_id"], "show-1");
    assert_eq!(item["item"]["series_title"], "The Show");
    assert_eq!(item["idle"], true);
    assert_eq!(item["item"]["season"], 1);
    // Season 0 is specials, so an episode number of 0 is sent.
    assert_eq!(item["item"]["episode"], 0);
    assert_eq!(item["item"]["year"], 2008);
    assert_eq!(item["transcode_reason"], "burn_subtitle");
    assert_eq!(item["mode"], "transcode");
    assert_eq!(item["play_method"], "transcode");
}

/// The playback history calls a stream with copied video a direct stream, also
/// when its audio is converted, so the live list does not count it as a
/// transcode.
#[tokio::test]
async fn an_audio_only_transcode_is_not_counted_as_a_transcode() {
    let session = Session {
        mode: "transcode".to_string(),
        play_method: "direct_stream".to_string(),
        transcode_reason: "codec_unsupported".to_string(),
        ..Session::default()
    };
    let (_, body, _) = get(handler(vec![session])).await;
    assert_eq!(body["active"], 1);
    assert_eq!(body["transcodes"], 0);
    assert_eq!(body["items"][0]["play_method"], "direct_stream");
}
