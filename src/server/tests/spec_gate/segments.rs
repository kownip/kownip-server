//! Intros and credits: what a file has, edits by hand, what is read, and
//! detection on request.

use serde_json::json;

use super::world::World;
use super::{delete, get, post, put, Report};

pub(super) async fn run() -> Report {
    // Detection needs an ffmpeg path to be on. This one reads no file: it
    // writes the bytes of `strip`, and fails without it.
    let dir = tempfile::tempdir().expect("dir");
    let strip = dir.path().join("strip");
    let ffmpeg = fake_ffmpeg(dir.path(), &strip);
    let w = World::build_with(|cfg| cfg.ffmpeg_path = ffmpeg).await;
    let g = &w.g;
    moss_metadata::segments::store::import_chapters(&g.env.app.db)
        .await
        .expect("chapters");
    let file = "/api/v1/admin/segments/files/{id}";
    let kind = "/api/v1/admin/segments/files/{id}/{kind}";
    let lock = "/api/v1/admin/segments/files/{id}/{kind}/lock";
    let resolved = g
        .send(
            post("/api/v1/admin/segments/files/{id}/resolve").p("id", &w.episode_file),
            200,
        )
        .await;
    assert!(
        resolved.json["segments"]
            .as_array()
            .is_some_and(|s| s.len() == 2),
        "{}",
        resolved.json
    );
    super::playback::saves(&w).await;
    g.send(get(file).p("id", &w.episode_file), 200).await;
    let intro = |template: &'static str, method: fn(&'static str) -> super::Req| {
        method(template).p("id", &w.episode_file).p("kind", "intro")
    };
    let nonsense = |template: &'static str, method: fn(&'static str) -> super::Req| {
        method(template)
            .p("id", &w.episode_file)
            .p("kind", "nonsense")
    };
    let spans = json!({"spans": [{"start_ms": 2_000, "end_ms": 50_000, "final": false}]});
    g.send(intro(kind, put).json(spans.clone()), 200).await;
    g.send(nonsense(kind, put).json(spans.clone()), 400).await;
    g.send(
        get("/api/v1/admin/segments/series/{id}").p("id", &w.series),
        200,
    )
    .await;
    g.send(intro(kind, delete), 200).await;
    g.send(nonsense(kind, delete), 400).await;
    g.send(intro(lock, post), 200).await;
    g.send(nonsense(lock, post), 400).await;
    let frames = |id: &str, count: &str| {
        get("/api/v1/admin/segments/files/{id}/frames")
            .p("id", id)
            .q(&format!("start_ms=0&len_ms=1000&count={count}"))
    };
    g.send(frames(&w.episode_file, "5"), 409).await;
    std::fs::write(&strip, b"\xff\xd8strip").expect("strip");
    let read = g.send(frames(&w.episode_file, "5"), 200).await;
    assert_eq!(read.bytes, b"\xff\xd8strip");
    assert_eq!(read.header("content-type"), "image/jpeg");
    g.send(frames(&w.episode_file, "0"), 400).await;
    g.send(frames("gone", "5"), 404).await;
    // Segments need the file's length.
    let db = &g.env.app.db;
    db.query("UPDATE video_files SET duration_ms = NULL WHERE id = ?")
        .bind(w.batman_file.clone())
        .execute(db)
        .await
        .expect("no length");
    g.send(
        put(kind)
            .p("id", &w.batman_file)
            .p("kind", "intro")
            .json(spans),
        409,
    )
    .await;
    g.send(post(lock).p("id", &w.batman_file).p("kind", "intro"), 409)
        .await;

    let library = put("/api/v1/admin/segments/scope/libraries/{id}").p("id", &w.shows);
    g.send(
        library
            .clone()
            .json(json!({"mode": "new", "budget_bytes": 1_000_000})),
        200,
    )
    .await;
    g.send(library.json(json!({"mode": "sometimes"})), 400)
        .await;
    let series = put("/api/v1/admin/segments/scope/series/{id}").p("id", &w.series);
    g.send(series.clone().json(json!({"include": false})), 200)
        .await;
    g.send(series.json(json!({"include": "no"})), 400).await;
    g.send(get("/api/v1/admin/segments/scope"), 200).await;

    let detect = post("/api/v1/admin/segments/detect");
    g.send(
        detect
            .clone()
            .json(json!({"kind": "series", "id": w.series})),
        202,
    )
    .await;
    for kind in ["series", "season", "movie", "file"] {
        g.send(
            detect.clone().json(json!({"kind": kind, "id": "gone"})),
            404,
        )
        .await;
    }
    g.send(detect.json(json!({"kind": "library", "id": w.shows})), 400)
        .await;
    g.send(get("/api/v1/items/{id}/segments").p("id", &w.episode), 200)
        .await;
    g.send(
        post("/api/v1/items/{id}/playback")
            .p("id", &w.episode)
            .json(json!({"profile": super::playback::profile()})),
        200,
    )
    .await;
    w.g.report()
}

/// An ffmpeg that copies `strip` to the output named last.
fn fake_ffmpeg(dir: &std::path::Path, strip: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    let path = dir.join("ffmpeg");
    let script = format!(
        "#!/bin/sh\nfor out; do :; done\nexec cp '{}' \"$out\"\n",
        strip.display()
    );
    std::fs::write(&path, script).expect("ffmpeg");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
    path.to_string_lossy().into_owned()
}

/// Without detection there is nothing to start.
pub(super) async fn detection_off() -> Report {
    let g = super::Gate::new().await;
    let detect = post("/api/v1/admin/segments/detect");
    g.send(detect.json(json!({"kind": "series", "id": "s"})), 409)
        .await;
    g.report()
}
