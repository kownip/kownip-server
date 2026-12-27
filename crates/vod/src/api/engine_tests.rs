//! The public engine: CORS, the Authorizer, hooks, and the transcode wiring.
use super::capability::{capability_matrix, transcode_targets};
use super::engine::*;
use super::types::*;
use crate::context::Context;
use crate::database::{Column, Database, Value};
use crate::httpx::Request;
use crate::source::Id;
use crate::transcode::initcache;
use crate::transcode::session;
use crate::verr;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

fn corpus_dir() -> Option<String> {
    std::env::var_os("VOD_TEST_CORPUS").map(|path| path.to_string_lossy().into_owned())
}

fn request(method: &str, path: &str, headers: &[(&str, &str)]) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        query: Vec::new(),
        headers: headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect::<crate::httpx::Headers>(),
        ..Default::default()
    }
}

fn corpus_engine(options: Options) -> Option<Arc<Engine>> {
    let root = corpus_dir()?;
    let engine = new(Options {
        root,
        segment_duration_ms: 4000,
        ..options
    })
    .unwrap();
    Some(Arc::new(engine))
}

fn transcode_wiring_target() -> Target {
    Target {
        protocol: PROTOCOL_HLS.into(),
        packager: PACKAGER_MPEGTS.into(),
        video: 1,
        audio: 1,
        only_selected: true,
        transcode: Some(TranscodeSpec {
            video_codec: "h264".into(),
            max_height: 480,
            max_bitrate_bps: 1_000_000,
            burn_subtitle: 0,
        }),
        ..Default::default()
    }
}

/// An HMAC-signed token in the query, a mounted handler, every relative
/// manifest URL followed with the same token, and a Range segment that still
/// authorises.
#[test]
fn authorizer_sees_the_signed_query_token() {
    use sha2::{Digest, Sha256};

    fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
        const BLOCK: usize = 64;
        let mut block = [0u8; BLOCK];
        if key.len() > BLOCK {
            block[..32].copy_from_slice(&Sha256::digest(key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let mut inner = Sha256::new();
        inner.update(block.map(|b| b ^ 0x36));
        inner.update(message);
        let inner = inner.finalize();
        let mut outer = Sha256::new();
        outer.update(block.map(|b| b ^ 0x5c));
        outer.update(inner);
        let mut out = [0u8; 32];
        out.copy_from_slice(&outer.finalize());
        out
    }

    fn sign(key: &[u8], id: &str) -> String {
        hmac_sha256(key, id.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn get(engine: &Engine, path: &str, query: &[u8], range: bool) -> crate::httpx::Response {
        let headers = if range {
            [("range", "bytes=0-99")]
                .into_iter()
                .collect::<crate::httpx::Headers>()
        } else {
            crate::httpx::Headers::new()
        };
        engine.handler().handle(&Request {
            method: "GET".into(),
            path: path.into(),
            query: query.to_vec(),
            headers,
            ..Default::default()
        })
    }

    let Some(_) = corpus_dir() else {
        return;
    };
    let key = b"consumer-test-key";
    let requests = Arc::new(Mutex::new(Vec::new()));
    let loads = Arc::new(Mutex::new(Vec::new()));
    let request_sink = requests.clone();
    let load_sink = loads.clone();
    let engine = corpus_engine(Options {
        authorizer: Some(Arc::new(
            move |request: &crate::httpx::AuthorizerRequest, id: &Id| {
                let Some(token) = request.query_get("token") else {
                    return Err(verr::ERR_UNAUTHORIZED.clone());
                };
                if token != sign(key, &id.to_string()).into_bytes() {
                    return Err(verr::ERR_FORBIDDEN.clone());
                }
                Ok(())
            },
        )),
        hooks: Hooks {
            on_request: Some(Arc::new(move |event: &RequestEvent| {
                request_sink.lock().unwrap().push(event.clone());
            })),
            on_load: Some(Arc::new(move |event: &LoadEvent| {
                load_sink.lock().unwrap().push(event.clone());
            })),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();

    let id = "avc_aac_2audio.mp4";
    let token = sign(key, id);
    let master = format!("/hls/{id}/master.m3u8");
    assert_eq!(get(&engine, &master, b"", false).status, 401);
    assert_eq!(get(&engine, &master, b"token=deadbeef", false).status, 403);
    let signed_query = format!("token={token}");
    let response = get(&engine, &master, signed_query.as_bytes(), false);
    assert_eq!(response.status, 200);

    // Follow every relative URL that the master and the media playlist list.
    let mut fetched = 0;
    let mut queue: Vec<(String, String)> =
        vec![(master.clone(), String::from_utf8(response.body).unwrap())];
    while let Some((path, body)) = queue.pop() {
        let parent = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        for line in body.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let child = format!("{parent}/{line}");
            let response = get(&engine, &child, signed_query.as_bytes(), false);
            assert_eq!(response.status, 200, "{child}");
            fetched += 1;
            if response.body.starts_with(b"#EXTM3U") {
                queue.push((child, String::from_utf8(response.body).unwrap()));
            }
        }
    }
    assert!(fetched > 0, "the master lists no relative URLs");

    // A Range request on a segment also passes the Authorizer.
    let segment = format!("/hls/{id}/seg-1-v1-a1.ts");
    assert_eq!(
        get(&engine, &segment, signed_query.as_bytes(), false).status,
        200
    );
    assert_eq!(
        get(&engine, &segment, signed_query.as_bytes(), true).status,
        206
    );

    let requests = requests.lock().unwrap();
    assert!(!loads.lock().unwrap().is_empty(), "no LoadEvent collected");
    let mut saw_master = false;
    let mut saw_range_segment = false;
    for event in requests.iter() {
        if event.kind == "master" && event.status == 200 {
            saw_master = true;
        }
        if event.kind == "segment" && event.range {
            saw_range_segment = true;
        }
    }
    assert!(
        saw_master && saw_range_segment,
        "hook events missing: master={saw_master} range-segment={saw_range_segment}"
    );
    drop(requests);
    engine.close().unwrap();
}

fn handler_bytes(path: &str) -> i64 {
    let Some(_) = corpus_dir() else {
        return 0;
    };
    let engine = corpus_engine(Options::default()).unwrap();
    engine
        .handler()
        .handle(&request("GET", path, &[]))
        .body
        .len() as i64
}

#[test]
fn new_transcode_availability_matrix() {
    let Some(_) = corpus_dir() else {
        return;
    };
    const MASTER: &str = "/hls/avc_aac.mp4/master-v1-a1-qh480r1000.m3u8";

    // Transcoding off: the matrix stays remux-only, CanServe refuses every
    // transcode track, and a -q URL is a 404.
    let off = corpus_engine(Options::default()).unwrap();
    let caps = off.capabilities();
    assert!(caps.transcode.is_none());
    assert_eq!(caps.entries.len(), capability_matrix().entries.len());
    let info = off.probe(&Context::background(), "avc_aac.mp4").unwrap();
    let verdict = off.can_serve(&info, &transcode_wiring_target()).unwrap();
    assert!(!verdict.ok);
    assert!(!verdict.tracks.is_empty());
    for track in &verdict.tracks {
        assert!(!track.served);
        assert_eq!(track.reason, REASON_TRANSCODE_UNAVAILABLE);
    }
    assert_eq!(
        off.handler().handle(&request("GET", MASTER, &[])).status,
        404
    );

    let Some(ffmpeg) = look_path("ffmpeg") else {
        off.close().unwrap();
        return;
    };
    let on = corpus_engine(Options {
        transcode: TranscodeOptions {
            ffmpeg_path: ffmpeg,
            storage: STORAGE_MEMORY.into(),
            cache_bytes: 64 << 20,
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    let caps = on.capabilities();
    let section = caps.transcode.as_ref().expect("transcode section");
    assert_eq!(section.video_codecs, vec!["h264".to_string()]);
    assert_eq!(section.audio_codecs, vec!["aac".to_string()]);
    assert_eq!(
        section.burn_in,
        vec!["pgs".to_string(), "vobsub".to_string(), "dvb".to_string()]
    );
    assert!(!section.hdr);
    assert_eq!(section.hwaccel, "");
    assert_eq!(section.max_height, 2160);
    assert!(
        section.ffmpeg.contains("ffmpeg version"),
        "{}",
        section.ffmpeg
    );
    let mut rows: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for entry in &caps.entries {
        if entry.mode != MODE_TRANSCODE {
            continue;
        }
        assert_eq!(entry.target.protocol, PROTOCOL_HLS);
        rows.entry((entry.target.protocol.clone(), entry.target.packager.clone()))
            .or_default()
            .push(entry.codec.clone());
    }
    for packager in [PACKAGER_MPEGTS, PACKAGER_FMP4] {
        let codecs = rows
            .get(&(PROTOCOL_HLS.to_string(), packager.to_string()))
            .unwrap_or_else(|| panic!("no transcode rows on {packager}"));
        assert!(codecs.contains(&"h264".to_string()) && codecs.contains(&"aac".to_string()));
    }
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(section.targets, transcode_targets());

    let verdict = on.can_serve(&info, &transcode_wiring_target()).unwrap();
    assert!(verdict.ok);
    assert_eq!(verdict.mode, MODE_TRANSCODE);
    let response = on.handler().handle(&request("GET", MASTER, &[]));
    assert_eq!(response.status, 200);
    let body = String::from_utf8_lossy(&response.body);
    assert!(body.contains("-qh480r1000"), "{body}");
    on.close().unwrap();
    off.close().unwrap();
}

fn init_cache_key() -> initcache::Key {
    initcache::Key {
        stream: "stream".into(),
        ffmpeg: "ffmpeg version 8.1".into(),
        args: "args".into(),
    }
}

fn init_table_exists(db: &Arc<Database>) -> bool {
    let row = db
        .lock()
        .query_one(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'vod_transcode_init'",
            &[],
            &[Column::Int64],
        )
        .unwrap();
    matches!(row.as_deref(), Some([Value::Int(1)]))
}

/// Keeps the level and the message of each line.
#[derive(Clone, Default)]
struct CaptureLog {
    lines: Arc<Mutex<Vec<(String, String)>>>,
}

impl CaptureLog {
    fn logger(&self) -> session::Logger {
        let sink = self.lines.clone();
        session::Logger::new(Arc::new(move |level: &str, message: &str| {
            sink.lock()
                .unwrap()
                .push((level.to_string(), message.to_string()));
        }))
    }
    /// Records at or above `minimum`.
    fn at_least(&self, minimum: &str) -> Vec<(String, String)> {
        fn rank(level: &str) -> u8 {
            match level {
                "DEBUG" => 0,
                "INFO" => 1,
                "WARN" => 2,
                _ => 3,
            }
        }
        self.lines
            .lock()
            .unwrap()
            .iter()
            .filter(|(level, _)| rank(level) >= rank(minimum))
            .cloned()
            .collect()
    }
}
