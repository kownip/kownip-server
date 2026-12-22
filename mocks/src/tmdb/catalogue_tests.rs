//! Seed catalogues in the TMDB and TVDB fake: loading, the image slots, the
//! ids and runtimes a record gives, the change control call, and the errors
//! of a bad layer.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{Catalogue, Server};

/// `seed/base/catalogue` in this checkout.
fn seed_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../seed/base/catalogue")
}

async fn seeded() -> Server {
    Server::with_catalogue(Catalogue::with_layers(&[seed_dir()]).expect("seed catalogue")).await
}

async fn get(url: &str) -> Value {
    let response = reqwest::get(url).await.expect("request");
    assert_eq!(response.status(), 200, "GET {url}");
    response.json().await.expect("json")
}

/// The status, content type and bytes of `url`.
async fn fetch(url: &str) -> (u16, String, Vec<u8>) {
    let response = reqwest::get(url).await.expect("request");
    let status = response.status().as_u16();
    let kind = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    (status, kind, response.bytes().await.expect("body").to_vec())
}

/// The image URL moss builds from a `file_path` (the configuration's base
/// URL, a size, the path).
async fn image_url(server: &Server, file_path: &str) -> String {
    let config = get(&format!("{}/configuration", server.url())).await;
    let base = config["images"]["secure_base_url"].as_str().expect("base");
    format!(
        "{}/w500/{}",
        base.trim_end_matches('/'),
        file_path.trim_start_matches('/')
    )
}

/// A PNG's width and height, from its header.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
    assert_eq!(&png[12..16], b"IHDR");
    let word = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().expect("4 bytes"));
    (word(16), word(20))
}

fn write_layer(dir: &Path, titles: &str) {
    std::fs::write(dir.join("titles.json"), titles).expect("write titles.json");
}

#[test]
fn every_seed_record_loads() {
    let text = std::fs::read_to_string(seed_dir().join("titles.json")).expect("read");
    let raw: Value = serde_json::from_str(&text).expect("json");
    let records = raw["titles"].as_array().expect("titles");
    let catalogue = Catalogue::with_layers(&[seed_dir()]).expect("seed catalogue");
    for record in records {
        let kind = record["kind"].as_str().expect("kind");
        let id = record["id"].as_i64().expect("id");
        let title = catalogue
            .find(kind, id)
            .unwrap_or_else(|| panic!("{kind} {id} not loaded"));
        assert!(title.from_catalogue, "{kind} {id}");
        assert_eq!(title.title, record["title"].as_str().expect("title"));
    }
    let loaded = catalogue
        .titles()
        .iter()
        .filter(|t| t.from_catalogue)
        .count();
    assert_eq!(loaded, records.len());
    // Beside the built-in titles, none of which the seed replaces.
    assert_eq!(
        catalogue.titles().len(),
        super::default_catalogue().len() + records.len()
    );
    let changing = catalogue.title_by_case("metadata-changes").expect("case");
    assert_eq!(
        changing.changed.as_ref().expect("changed").title,
        "Final Title"
    );
    assert_eq!(catalogue.titles_by_case("same-name").len(), 2);
}

#[tokio::test]
async fn a_file_slot_serves_the_file() {
    let server = seeded().await;
    let found = get(&format!("{}/search/movie?query=Sintel", server.url())).await;
    let poster = found["results"][0]["poster_path"]
        .as_str()
        .expect("poster path");
    let (status, kind, bytes) = fetch(&image_url(&server, poster).await).await;
    assert_eq!((status, kind.as_str()), (200, "image/webp"));
    let file = std::fs::read(seed_dir().join("images/sintel-poster.webp")).expect("file");
    assert_eq!(bytes, file);
    server.close();
}

#[tokio::test]
async fn a_status_slot_answers_its_status() {
    let server = seeded().await;
    let lost = server.title_by_case("poster-404").expect("case");
    let details = get(&format!("{}/movie/{}", server.url(), lost.id)).await;
    let poster = details["images"]["posters"][0]["file_path"]
        .as_str()
        .expect("poster");
    let (status, _, _) = fetch(&image_url(&server, poster).await).await;
    assert_eq!(status, 404);
    // Its backdrop is a file and is there.
    let backdrop = details["images"]["backdrops"][0]["file_path"]
        .as_str()
        .expect("backdrop");
    assert_eq!(fetch(&image_url(&server, backdrop).await).await.0, 200);
    server.close();
}

#[tokio::test]
async fn no_slot_is_no_image() {
    let server = seeded().await;
    let bare = server.title_by_case("no-poster").expect("case");
    let details = get(&format!("{}/movie/{}", server.url(), bare.id)).await;
    assert_eq!(details["images"], json!({"posters": [], "backdrops": []}));
    assert_eq!(details["overview"], "");
    let found = get(&format!(
        "{}/search/movie?query=Nothing%20to%20See",
        server.url()
    ))
    .await;
    assert_eq!(found["results"][0]["poster_path"], Value::Null);
    let tvdb = get(&format!(
        "{}/movies/{}/extended",
        server.tvdb_url(),
        bare.tvdb()
    ))
    .await;
    assert_eq!(tvdb["data"]["artworks"], json!([]));
    // The episode without a still has none on either side.
    let show = server.title_by_case("episode-no-still").expect("case");
    let season = get(&format!("{}/tv/{}/season/1", server.url(), show.id)).await;
    assert!(season["episodes"][0]["still_path"].is_string());
    assert_eq!(season["episodes"][1]["still_path"], Value::Null);
    let episodes = get(&format!(
        "{}/series/{}/episodes/official/eng",
        server.tvdb_url(),
        show.tvdb()
    ))
    .await;
    assert_eq!(episodes["data"]["episodes"][1]["image"], Value::Null);
    server.close();
}

#[tokio::test]
async fn generated_slots_have_the_stated_size() {
    let server = seeded().await;
    let show = server.title_by_case("episode-no-still").expect("case");
    let season = get(&format!("{}/tv/{}/season/1", server.url(), show.id)).await;
    let still = season["episodes"][0]["still_path"].as_str().expect("still");
    let (status, kind, plain) = fetch(&image_url(&server, still).await).await;
    assert_eq!((status, kind.as_str()), (200, "image/png"));
    assert_eq!(png_size(&plain), (320, 180));
    assert!(
        plain.len() < 2_000,
        "a plain image is small: {} bytes",
        plain.len()
    );

    let tall = server.title_by_case("huge-poster").expect("case");
    let details = get(&format!("{}/movie/{}", server.url(), tall.id)).await;
    let poster = &details["images"]["posters"][0];
    assert_eq!(
        (poster["width"].clone(), poster["height"].clone()),
        (json!(1000), json!(15000))
    );
    let path = poster["file_path"].as_str().expect("poster");
    let (status, kind, huge) = fetch(&image_url(&server, path).await).await;
    assert_eq!((status, kind.as_str()), (200, "image/png"));
    assert_eq!(png_size(&huge), (1000, 15000));
    // Random pixels do not compress: about one byte a pixel.
    assert!(huge.len() > 15_000_000, "{} bytes", huge.len());
    server.close();
}

#[test]
fn generated_images_repeat() {
    assert_eq!(
        super::pictures::huge(40, 30, 7),
        super::pictures::huge(40, 30, 7)
    );
    assert_ne!(
        super::pictures::huge(40, 30, 7),
        super::pictures::huge(40, 30, 8)
    );
    assert_eq!(
        super::pictures::plain(40, 30, 7),
        super::pictures::plain(40, 30, 7)
    );
}

#[tokio::test]
async fn ids_and_runtimes_come_from_the_record() {
    let server = seeded().await;
    let sintel = get(&format!("{}/movie/45745", server.url())).await;
    assert_eq!(sintel["runtime"], 15);
    assert_eq!(sintel["external_ids"]["imdb_id"], "tt1727587");
    // TVDB knows Sintel by its TVDB id, not its TMDB id.
    let tvdb = get(&format!("{}/movies/9413/extended", server.tvdb_url())).await;
    assert_eq!(tvdb["data"]["name"], "Sintel");
    assert_eq!(tvdb["data"]["id"], 9413);
    assert_eq!(tvdb["data"]["runtime"], 15);
    assert_eq!(
        tvdb["data"]["remoteIds"],
        json!([{"id": "45745", "type": 10, "sourceName": "TheMovieDB.com"},
            {"id": "tt1727587", "type": 2, "sourceName": "IMDB"}])
    );
    let missing = reqwest::get(format!("{}/movies/45745/extended", server.tvdb_url()))
        .await
        .expect("request");
    assert_eq!(missing.status(), 404);
    let found = get(&format!(
        "{}/search?query=pioneer%20one&type=series",
        server.tvdb_url()
    ))
    .await;
    assert_eq!(found["data"][0]["tvdb_id"], "170551");

    // Pioneer One: TVDB 170551, an episode whose runtime says 34 minutes.
    let pioneer = get(&format!("{}/tv/33050", server.url())).await;
    assert_eq!(
        pioneer["external_ids"],
        json!({"imdb_id": "tt1748166", "tvdb_id": 170551})
    );
    let season = get(&format!("{}/tv/33050/season/1", server.url())).await;
    assert_eq!(season["episodes"][3]["runtime"], 34);
    let episodes = get(&format!(
        "{}/series/170551/episodes/official/eng",
        server.tvdb_url()
    ))
    .await;
    let fourth = &episodes["data"]["episodes"][3];
    assert_eq!(fourth["runtime"], 34);
    let still = fourth["image"].as_str().expect("still");
    assert!(still.starts_with("http://127.0.0.1:"), "{still}");
    assert_eq!(fetch(still).await.0, 200);

    // A made-up title has no IMDb id; anime numbering reaches TVDB.
    let rin = server.title_by_case("absolute-numbering").expect("case");
    let episodes = get(&format!(
        "{}/series/{}/episodes/official/eng",
        server.tvdb_url(),
        rin.tvdb()
    ))
    .await;
    let absolute: Vec<Value> = episodes["data"]["episodes"]
        .as_array()
        .expect("episodes")
        .iter()
        .map(|e| e["absoluteNumber"].clone())
        .collect();
    assert_eq!(absolute, (1..=8).map(|n| json!(n)).collect::<Vec<_>>());
    let details = get(&format!("{}/tv/{}", server.url(), rin.id)).await;
    assert_eq!(details["external_ids"]["imdb_id"], Value::Null);

    // The built-in titles keep their made-up values.
    let amelie = get(&format!("{}/movie/194", server.url())).await;
    assert_eq!(amelie["runtime"], 120);
    assert_eq!(amelie["external_ids"], json!({"imdb_id": "tt0000194"}));
    let amelie = get(&format!("{}/movies/194/extended", server.tvdb_url())).await;
    assert_eq!(amelie["data"]["runtime"], 100);
    assert_eq!(amelie["data"]["remoteIds"], json!([]));
    server.close();
}

#[tokio::test]
async fn the_change_call_serves_changes_to() {
    let server = seeded().await;
    let draft = server.title_by_case("metadata-changes").expect("case");
    let control = format!("{}/__stub/titles/movie/{}", server.url(), draft.id);
    let details = format!("{}/movie/{}", server.url(), draft.id);
    let search = |q: &str| format!("{}/search/movie?query={q}", server.url());

    assert_eq!(get(&control).await["changed"], false);
    let before = get(&details).await;
    assert_eq!(before["title"], "Draft Title");
    assert_eq!(before["runtime"], 1);
    assert_eq!(get(&search("draft%20title")).await["total_results"], 1);
    assert_eq!(get(&search("final%20title")).await["total_results"], 0);

    let client = reqwest::Client::new();
    let put = client
        .put(format!("{control}/change"))
        .send()
        .await
        .expect("put");
    assert_eq!(put.status(), 204);
    assert_eq!(get(&control).await["changed"], true);
    let after = get(&details).await;
    assert_eq!(after["title"], "Final Title");
    assert_eq!(after["runtime"], 2);
    assert_eq!(
        after["genres"],
        json!([{"id": 1, "name": "Drama"}, {"id": 2, "name": "Mystery"}])
    );
    assert_eq!(get(&search("draft%20title")).await["total_results"], 0);
    assert_eq!(get(&search("final%20title")).await["total_results"], 1);
    // The new poster has a new path, and both are served.
    let old = before["images"]["posters"][0]["file_path"]
        .as_str()
        .expect("old");
    let new = after["images"]["posters"][0]["file_path"]
        .as_str()
        .expect("new");
    assert_ne!(old, new);
    let (_, _, bytes) = fetch(&image_url(&server, new).await).await;
    let file =
        std::fs::read(seed_dir().join("images/draft-title-poster-changed.webp")).expect("file");
    assert_eq!(bytes, file);
    assert_eq!(fetch(&image_url(&server, old).await).await.0, 200);

    // Back to the first version.
    let delete = client
        .delete(format!("{control}/change"))
        .send()
        .await
        .expect("delete");
    assert_eq!(delete.status(), 204);
    assert_eq!(get(&details).await["title"], "Draft Title");

    // A title with no changes_to, and one that does not exist.
    let refused = client
        .put(format!("{}/__stub/titles/movie/45745/change", server.url()))
        .send()
        .await
        .expect("put");
    assert_eq!(refused.status(), 400);
    let missing = client
        .put(format!("{}/__stub/titles/movie/1/change", server.url()))
        .send()
        .await
        .expect("put");
    assert_eq!(missing.status(), 404);
    // The library call does the same.
    server.change("movie", draft.id).expect("change");
    assert_eq!(
        server.title("movie", draft.id).expect("title").title,
        "Final Title"
    );
    server.close();
}

#[test]
fn a_layer_replaces_a_known_id() {
    let first = tempfile::tempdir().expect("dir");
    write_layer(
        first.path(),
        r#"{"titles": [{"id": 194, "kind": "movie", "title": "Amélie (seed)", "date": "2001-04-25"},
            {"id": 990500001, "kind": "movie", "title": "First Layer"}]}"#,
    );
    let second = tempfile::tempdir().expect("dir");
    write_layer(
        second.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie", "title": "Second Layer"}]}"#,
    );
    let catalogue = Catalogue::with_layers(&[first.path(), second.path()]).expect("layers");
    let builtin = super::default_catalogue().len();
    assert_eq!(catalogue.titles().len(), builtin + 1);
    let amelie = catalogue.find("movie", 194).expect("194");
    assert_eq!(amelie.title, "Amélie (seed)");
    assert!(
        amelie.aliases.is_empty(),
        "the record replaces the whole title"
    );
    assert_eq!(
        catalogue.find("movie", 990500001).expect("made up").title,
        "Second Layer"
    );
    // Only the same kind: a series with a film's id is another title.
    let third = tempfile::tempdir().expect("dir");
    write_layer(
        third.path(),
        r#"{"titles": [{"id": 194, "kind": "tv", "title": "A Show", "tvdb_id": 990500002}]}"#,
    );
    let mut more = catalogue.clone();
    more.load(third.path()).expect("load");
    assert_eq!(more.titles().len(), builtin + 2);
}

#[test]
fn a_bad_layer_names_the_file_and_the_place() {
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("titles.json");

    write_layer(dir.path(), "{\"titles\": [\n  {\"id\": 990500001,\n   \"kind\": \"movie\",\n   \"runtime\": \"long\"}\n]}");
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("bad type");
    assert_eq!(error.path, file);
    assert!(error.message.contains("line 4 column"), "{error}");
    assert!(
        error.to_string().starts_with(&file.display().to_string()),
        "{error}"
    );

    write_layer(
        dir.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie", "poster": {}}]}"#,
    );
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("unknown field");
    assert!(error.message.contains("unknown field `poster`"), "{error}");

    write_layer(
        dir.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie", "images": {"poster": {"file": "gone.webp"}}}]}"#,
    );
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("missing image");
    assert_eq!(error.path, dir.path().join("images/gone.webp"));
    assert!(error.message.contains("movie 990500001: poster"), "{error}");

    write_layer(
        dir.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie", "images": {"poster": {"file": "../titles.json"}}}]}"#,
    );
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("path");
    assert!(error.message.contains("not a file name"), "{error}");

    write_layer(
        dir.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie", "images": {"poster": {"generate": "fancy", "width": 1, "height": 1}}}]}"#,
    );
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("slot");
    assert!(error.message.contains("line 1 column"), "{error}");

    write_layer(
        dir.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie", "changes_to": {"runtime": "long"}}]}"#,
    );
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("changes_to");
    assert!(
        error.message.contains("movie 990500001: changes_to"),
        "{error}"
    );

    write_layer(
        dir.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie"}, {"id": 990500002, "kind": "movie", "tvdb_id": 990500001}]}"#,
    );
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("tvdb twice");
    assert!(error.message.contains("same TVDB id 990500001"), "{error}");

    write_layer(
        dir.path(),
        r#"{"titles": [{"id": 990500001, "kind": "movie"}, {"id": 990500001, "kind": "movie"}]}"#,
    );
    let error = Catalogue::with_layers(&[dir.path()]).expect_err("twice");
    assert!(error.message.contains("listed twice"), "{error}");

    let error = Catalogue::with_layers(&[dir.path().join("nowhere")]).expect_err("no dir");
    assert_eq!(error.path, dir.path().join("nowhere/titles.json"));
}
