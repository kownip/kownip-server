//! The Go tests of `internal/admin/dashboard`, ported.

use std::sync::Arc;

use axum::body::Body;
use axum::handler::Handler as _;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};

use super::http::{BoxFuture, Handler, JobsSummary, MetadataProvider, ServerInfo, Sources};
use super::resources::{
    dir_readable, disk_space, resources_source as resources_source_fn, DataDirSpace, LibraryRoot,
    Memory, NoMemory, Resources,
};
use crate::jobsapi::{JobJson, TaskCounts};
use moss_catalog::{Library, LibraryCounts};
use moss_jobs::tasks::to_raw;
use moss_platform::timestamp::Timestamp;

fn library(id: &str, name: &str, kind: &str, root: &str) -> Library {
    Library {
        id: id.to_string(),
        name: name.to_string(),
        kind: kind.to_string(),
        storage_type: "local".to_string(),
        root_path: root.to_string(),
        scan_interval_s: 0,
        scan_schedule: String::new(),
        watch_party_sharing: true,
        auto_metadata: false,
        last_scan_at: Timestamp::ZERO,
        created_at: Timestamp(1_700_000_000_000),
    }
}

fn jobs_json(id: &str, state: &str) -> JobJson {
    JobJson {
        id: id.to_string(),
        kind: "reindex".to_string(),
        state: state.to_string(),
        priority: "normal".to_string(),
        created_at: Timestamp(1_700_000_000_000),
        tasks: TaskCounts {
            total: 1,
            ..TaskCounts::default()
        },
        ..JobJson::default()
    }
}

fn sources() -> Sources {
    Sources {
        ping: Arc::new(|| Box::pin(async { Ok(()) }) as BoxFuture<'static, _>),
        libraries: Arc::new(|| {
            Box::pin(async {
                Ok(vec![
                    library("l1", "Films", "movies", "/films"),
                    library("l2", "Shows", "shows", "/shows"),
                ])
            }) as BoxFuture<'static, _>
        }),
        library_counts: Some(Arc::new(|| {
            Box::pin(async {
                Ok(vec![
                    LibraryCounts {
                        library_id: "l1".to_string(),
                        movies: 3,
                        files: 4,
                        unprobed: 1,
                        unmatched: 2,
                        size_bytes: 400,
                        ..LibraryCounts::default()
                    },
                    LibraryCounts {
                        library_id: "l2".to_string(),
                        series: 2,
                        seasons: 5,
                        episodes: 10,
                        files: 9,
                        unmatched: 1,
                        size_bytes: 900,
                        ..LibraryCounts::default()
                    },
                ])
            }) as BoxFuture<'static, _>
        })),
        server: Some(Arc::new(|| ServerInfo {
            name: String::new(),
            version: "1.2.3".to_string(),
            spec_version: "0.5.0".to_string(),
            started_at: Timestamp(1_792_753_200_000),
        })),
        jobs: Some(Arc::new(|recent| {
            Box::pin(async move {
                let all = [
                    jobs_json("j4", "queued"),
                    jobs_json("j3", "running"),
                    jobs_json("j2", "paused"),
                    jobs_json("j1", "running"),
                ];
                Ok(JobsSummary {
                    running: 2,
                    paused: 1,
                    queued: 1,
                    recent: all[..recent.min(all.len())].to_vec(),
                })
            }) as BoxFuture<'static, _>
        })),
        activity: Arc::new(|_limit| (Vec::new(), 4)),
        resources: Some(Arc::new(|| {
            Box::pin(async {
                Ok(Resources {
                    memory: Some(Memory {
                        alloc_bytes: 1000,
                        sys_bytes: 2000,
                    }),
                    data_dir: Some(DataDirSpace {
                        free_bytes: 3000,
                        total_bytes: 4000,
                    }),
                    library_roots: Some(vec![
                        LibraryRoot {
                            library_id: "l1".to_string(),
                            readable: true,
                        },
                        LibraryRoot {
                            library_id: "l2".to_string(),
                            readable: false,
                        },
                    ]),
                })
            }) as BoxFuture<'static, _>
        })),
        metadata_providers: Some(Arc::new(|| {
            Ok(vec![MetadataProvider {
                name: "tmdb".to_string(),
                configured: true,
                in_use: true,
            }])
        })),
        streams: Some(Arc::new(|| {
            Box::pin(async { Ok(to_raw(&json!({"active": 2}))) }) as BoxFuture<'static, _>
        })),
        watching: None,
    }
}

async fn body_json(response: axum::response::Response) -> (StatusCode, Value, Vec<u8>) {
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value, bytes.to_vec())
}

async fn get_raw(sources: Sources, query: &str) -> (StatusCode, Value, Vec<u8>) {
    // 2026-10-23 12:00 UTC.
    let handler = Handler::new(sources).with_now(|| Timestamp(1_792_756_800_000));
    let request = Request::builder()
        .method(Method::GET)
        .uri(format!("/api/v1/admin/dashboard{query}"))
        .body(Body::empty())
        .unwrap();
    body_json(super::http::get.call(request, Arc::new(handler)).await).await
}

#[tokio::test]
async fn dashboard_resources_partial() {
    let mut src = sources();
    src.resources = Some(Arc::new(|| {
        Box::pin(async { Ok(Resources::default()) }) as BoxFuture<'static, _>
    }));
    let (status, _body, raw) = get_raw(src, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        String::from_utf8_lossy(&raw).contains(r#""resources":{}"#),
        "empty resources is not an empty object: {}",
        String::from_utf8_lossy(&raw)
    );
}

// --- resources --------------------------------------------------------

#[tokio::test]
async fn resources_source_omits_unreadable_parts() {
    let libraries: super::http::LibrariesFn =
        Arc::new(|| Box::pin(async { Err("boom".to_string()) }) as BoxFuture<'static, _>);
    let source = resources_source_fn(String::new(), Some(libraries), Arc::new(NoMemory));
    let resources = source().await.expect("resources");
    assert!(resources.memory.is_none());
    assert!(resources.data_dir.is_none());
    assert!(resources.library_roots.is_none());

    // A missing directory is not readable, and an empty path never is.
    assert!(!dir_readable(""));
    assert!(!dir_readable("/definitely/not/here"));
    assert!(disk_space("/").is_ok());
}

/// Two watches, newest first; it records the limit it was asked for.
struct Watches {
    asked: std::sync::Mutex<Option<usize>>,
    fail: bool,
}

impl super::watching::Source for Watches {
    fn recent(&self, limit: usize) -> BoxFuture<'_, Result<Vec<super::watching::Watch>, String>> {
        *self.asked.lock().unwrap() = Some(limit);
        let fail = self.fail;
        Box::pin(async move {
            if fail {
                return Err("progress store down".to_string());
            }
            let episode = super::watching::Watch {
                user: crate::streams::User {
                    id: "u1".into(),
                    name: "Ada".into(),
                },
                item: crate::streams::Item {
                    id: "e1".into(),
                    kind: "episode".into(),
                    title: "Pilot".into(),
                    series_id: "s1".into(),
                    series_title: "Lost".into(),
                    season: Some(1),
                    episode: Some(1),
                    year: Some(2004),
                },
                position_ms: 600_000,
                duration_ms: 2_400_000,
                watched: false,
                updated_at: Timestamp(1_792_756_000_000),
            };
            let movie = super::watching::Watch {
                user: crate::streams::User {
                    id: "u2".into(),
                    name: "Bo".into(),
                },
                item: crate::streams::Item {
                    id: "m1".into(),
                    kind: "movie".into(),
                    title: "Heat".into(),
                    year: Some(1995),
                    ..Default::default()
                },
                position_ms: 10_000,
                duration_ms: 0,
                watched: true,
                updated_at: Timestamp(1_792_755_000_000),
            };
            Ok(vec![episode, movie])
        })
    }
}

#[tokio::test]
async fn dashboard_watching_lists_who_watched_what() {
    let watches = Arc::new(Watches {
        asked: Default::default(),
        fail: false,
    });
    let mut src = sources();
    src.watching = Some(watches.clone());
    let (status, body, _raw) = get_raw(src, "?watching=7").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(*watches.asked.lock().unwrap(), Some(7));
    let items = body["watching"]["items"]
        .as_array()
        .expect("watching.items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["user"]["name"], "Ada");
    assert_eq!(items[0]["item"]["series_id"], "s1");
    assert_eq!(items[0]["item"]["series_title"], "Lost");
    assert_eq!(items[0]["item"]["season"], 1);
    assert_eq!(items[0]["position_ms"], 600_000);
    assert_eq!(items[0]["duration_ms"], 2_400_000);
    assert_eq!(items[0]["watched"], false);
    assert_eq!(items[1]["item"]["title"], "Heat");
    assert_eq!(items[1]["watched"], true);
    // an unknown duration is omitted, never sent as zero
    assert!(items[1].get("duration_ms").is_none());
}

#[tokio::test]
async fn dashboard_watching_default_count_and_absent_source() {
    let watches = Arc::new(Watches {
        asked: Default::default(),
        fail: false,
    });
    let mut src = sources();
    src.watching = Some(watches.clone());
    let _ = get_raw(src, "").await;
    assert_eq!(
        *watches.asked.lock().unwrap(),
        Some(super::http::DEFAULT_COUNT)
    );

    let (_, body, _) = get_raw(sources(), "").await;
    assert!(body.get("watching").is_none(), "no source, no section");
    assert!(!body["unavailable"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "watching"));
}

#[tokio::test]
async fn dashboard_watching_failure_is_unavailable() {
    let mut src = sources();
    src.watching = Some(Arc::new(Watches {
        asked: Default::default(),
        fail: true,
    }));
    let (status, body, _) = get_raw(src, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.get("watching").is_none());
    assert!(body["unavailable"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v == "watching"));
}

#[tokio::test]
async fn dashboard_watching_count_out_of_range_is_400() {
    let (status, _, _) = get_raw(sources(), "?watching=51").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
