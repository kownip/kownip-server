//! `internal/catalog/browse` tests, ported one for one. The Go tests drove the
//! handlers through `httptest`; these drive the same routes in process.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use http::Method;

use super::*;
use moss_platform::identity;
use moss_platform::timestamp::Timestamp;

/// Lists the libraries each user may see, as Go's `fixedAccess`.
#[derive(Clone, Default)]
struct FixedAccess(Arc<Mutex<HashMap<String, Vec<String>>>>);

#[async_trait::async_trait]
impl identity::Access for FixedAccess {
    async fn libraries(&self, user_id: &str) -> std::result::Result<Vec<String>, identity::Error> {
        Ok(self
            .0
            .lock()
            .expect("access lock")
            .get(user_id)
            .cloned()
            .unwrap_or_default())
    }
}

/// A movies library named "Films" with a root no response may leak.
async fn films(store: &Store) -> Library {
    let mut library = Library {
        name: "Films".to_string(),
        kind: KIND_MOVIES.to_string(),
        root_path: "/secret/library/root".to_string(),
        ..Library::default()
    };
    store.create_library(&mut library).await.expect("library");
    library
}

async fn shows(store: &Store) -> Library {
    let mut library = Library {
        name: "Shows".to_string(),
        kind: KIND_SHOWS.to_string(),
        root_path: "/secret/shows/root".to_string(),
        ..Library::default()
    };
    store.create_library(&mut library).await.expect("library");
    library
}

/// Adds the users the tests sign in as; shortcuts belong to a user row.
async fn insert_user(db: &moss_platform::db::dbtest::TestDb, id: &str) {
    let now = Timestamp::now().0;
    db.query(
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(id)
    .bind(id)
    .bind(now)
    .bind(now)
    .execute(db.db())
    .await
    .expect("user");
}

// --- titles ------------------------------------------------------------

/// Alpha, Bravo and Charlie (movies) and Delta (a series), added in that order:
/// Alpha and Bravo to films A, Charlie to films B, Delta to shows.
async fn seed_titles(env: &Env) -> (Library, Library, Library) {
    let films = films(&env.store).await;
    let films_b = library_named(&env.store, "Films B", KIND_MOVIES).await;
    let shows = shows(&env.store).await;
    let add_movie = |store: Arc<Store>, library: Library, title: &'static str| async move {
        let movie = super::movie(&store, &library, title, 0).await;
        super::file(&store, &library, &movie, &format!("{title}.mkv")).await;
    };
    add_movie(Arc::clone(&env.store), films.clone(), "Alpha").await;
    add_movie(Arc::clone(&env.store), films.clone(), "Bravo").await;
    add_movie(Arc::clone(&env.store), films_b.clone(), "Charlie").await;
    playable_series(&env.store, &shows, "Delta").await;
    (films, films_b, shows)
}

#[tokio::test]
async fn titles_sort_and_filter_errors() {
    let env = env().await;
    let (films, _, _) = seed_titles(&env).await;

    let cases = [
        ("/api/v1/titles?sort=popularity", "invalid_sort"),
        ("/api/v1/titles?kind=album", "invalid_kind"),
        ("/api/v1/titles?year=20x5", "invalid_year"),
        ("/api/v1/titles?library_id=", "invalid_library_id"),
        ("/api/v1/titles?limit=0", "invalid_limit"),
        ("/api/v1/titles?cursor=%%%", "invalid_query_string"),
        ("/api/v1/titles?cursor=bogus", "invalid_cursor"),
        ("/api/v1/titles?requested=bogus", "invalid_query"),
    ];
    for (target, code) in cases {
        let reply = env.get(target).await;
        assert_eq!(
            (reply.status, reply.error_code().as_str()),
            (400, code),
            "{target}: {}",
            reply.text()
        );
    }
    let reply = env
        .get(&format!(
            "/api/v1/libraries/{}/titles?sort=popularity",
            films.id
        ))
        .await;
    assert_eq!(
        (reply.status, reply.error_code().as_str()),
        (400, "invalid_sort")
    );

    // A cursor made for one sort does not page another.
    let first = env.get("/api/v1/titles?limit=1&sort=title").await;
    let cursor = first.next_cursor().expect("cursor");
    let reply = env
        .get(&format!("/api/v1/titles?sort=added_desc&cursor={cursor}"))
        .await;
    assert_eq!(
        (reply.status, reply.error_code().as_str()),
        (400, "invalid_cursor"),
        "{}",
        reply.text()
    );
}

// --- movies list -------------------------------------------------------

// --- movie detail ------------------------------------------------------

#[tokio::test]
async fn titles_page_by_offset_with_a_total() {
    let env = env().await;
    seed_titles(&env).await;

    let reply = env
        .get("/api/v1/titles?sort=title&offset=1&limit=2&total=true")
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.titles(), ["Bravo", "Charlie"]);
    assert_eq!(reply.json()["total"], 4);
    assert_eq!(reply.json()["has_more"], true);
    let cursor = reply.next_cursor().expect("a cursor after the page");
    let rest = env
        .get(&format!("/api/v1/titles?sort=title&cursor={cursor}"))
        .await;
    assert_eq!(rest.titles(), ["Delta"]);

    let past = env.get("/api/v1/titles?sort=title&offset=10").await;
    assert_eq!(past.status, 200, "{}", past.text());
    assert_eq!(past.item_count(), 0);
    assert_eq!(past.json()["has_more"], false);

    // The total is sent only when asked for, and follows the filters.
    let plain = env.get("/api/v1/titles?sort=title").await;
    assert!(plain.json().get("total").is_none(), "{}", plain.text());
    let movies = env
        .get("/api/v1/titles?kind=movie&total=true&limit=1")
        .await;
    assert_eq!(movies.json()["total"], 3);

    let first = env.get("/api/v1/titles?sort=title&limit=1").await;
    let cursor = first.next_cursor().expect("cursor");
    for (target, code) in [
        (
            format!("/api/v1/titles?sort=title&cursor={cursor}&offset=1"),
            "invalid_offset",
        ),
        (
            format!("/api/v1/titles?sort=title&cursor={cursor}&offset=0"),
            "invalid_offset",
        ),
        ("/api/v1/titles?offset=-1".to_string(), "invalid_offset"),
        ("/api/v1/titles?offset=two".to_string(), "invalid_offset"),
        ("/api/v1/titles?total=maybe".to_string(), "invalid_query"),
    ] {
        let reply = env.get(&target).await;
        assert_eq!(
            (reply.status, reply.error_code().as_str()),
            (400, code),
            "{target}: {}",
            reply.text()
        );
    }
}

/// A search reads one library's index, so the title list refuses `q` without
/// exactly one library. A row and a shortcut take no `q` at all.
#[tokio::test]
async fn a_search_needs_exactly_one_library() {
    let env = env().await;
    let (films, films_b, _) = seed_titles(&env).await;
    let long = "a".repeat(201);

    for target in [
        "/api/v1/titles?q=alp".to_string(),
        format!(
            "/api/v1/titles?q=alp&library_id={}&library_id={}",
            films.id, films_b.id
        ),
        format!("/api/v1/titles?q={long}&library_id={}", films.id),
        format!("/api/v1/rows/just_added?q=alp&library_id={}", films.id),
    ] {
        let reply = env.get(&target).await;
        assert_eq!(
            (reply.status, reply.error_code().as_str()),
            (400, "invalid_query"),
            "{target}: {}",
            reply.text()
        );
        assert_eq!(reply.json()["error"]["details"]["field"], "q", "{target}");
    }

    let hit = env
        .get(&format!("/api/v1/titles?library_id={}&q=alp", films.id))
        .await;
    assert_eq!(hit.status, 200, "{}", hit.text());
    assert_eq!(hit.titles(), ["Alpha"]);
    // An empty search is no search, as on a library's own list.
    let all = env.get("/api/v1/titles?sort=title&q=").await;
    assert_eq!(all.titles(), ["Alpha", "Bravo", "Charlie", "Delta"]);
}

#[tokio::test]
async fn movie_detail() {
    let env = env().await;
    let library = films(&env.store).await;
    let mut movie = Movie {
        library_id: library.id.clone(),
        title: "Dune".to_string(),
        sort_title: "dune".to_string(),
        year: 2021,
        original_title: "Dune: Part One".to_string(),
        original_language: "en".to_string(),
        release_date: "2021-10-22".to_string(),
        runtime_s: 9300,
        status: "Released".to_string(),
        overview: "Spice.".to_string(),
        tagline: "Long live the fighters.".to_string(),
        homepage: "https://example.com/dune".to_string(),
        content_rating: "PG-13".to_string(),
        adult: true,
        ratings: r#"[{"source":"tmdb","value":8.1,"votes":1234}]"#.to_string(),
        genres: vec!["Science Fiction".to_string()],
        keywords: vec!["spice".to_string()],
        production_companies: vec!["Legendary".to_string()],
        production_countries: vec!["US".to_string()],
        spoken_languages: vec!["en".to_string()],
        collection_name: "Dune Collection".to_string(),
        metadata_updated_at: Timestamp(1_700_000_000_000),
        ..Movie::default()
    };
    env.store.create_movie(&mut movie).await.expect("movie");
    set_match_status(&env.db, &movie.id, MATCH_MANUAL).await;
    insert_external_id(&env.db, OWNER_MOVIE, &movie.id, "tmdb", "438631").await;
    insert_external_id(&env.db, OWNER_MOVIE, &movie.id, "imdb", "tt1160419").await;

    env.write_file(&format!("images/{}/poster.jpg", movie.id), b"poster");
    env.write_file(&format!("images/{}/backdrop.png", movie.id), b"backdrop");
    insert_image(
        &env.db,
        OWNER_MOVIE,
        &movie.id,
        IMAGE_POSTER,
        &format!("images/{}/poster.jpg", movie.id),
    )
    .await;
    insert_image(
        &env.db,
        OWNER_MOVIE,
        &movie.id,
        IMAGE_BACKDROP,
        &format!("images/{}/backdrop.png", movie.id),
    )
    .await;
    env.write_file(&format!("images/{}/logo.png", movie.id), b"logo");
    insert_image(
        &env.db,
        OWNER_MOVIE,
        &movie.id,
        IMAGE_LOGO,
        &format!("images/{}/logo.png", movie.id),
    )
    .await;

    let mut live = VideoFile {
        owner_kind: OWNER_MOVIE.to_string(),
        owner_id: movie.id.clone(),
        library_id: library.id.clone(),
        rel_path: "secret/dune-4k.mkv".to_string(),
        size: 12345,
        mtime: Timestamp(1_000),
        version: "v1".to_string(),
        edition: "4K".to_string(),
        container: "matroska".to_string(),
        duration_ms: 9_000_000,
        probed_at: Timestamp(2_000),
        ..VideoFile::default()
    };
    let mut tracks = vec![
        Track {
            r#type: "video".to_string(),
            number: 1,
            codec: "hevc".to_string(),
            default: true,
            width: 3840,
            height: 2160,
            ..Track::default()
        },
        Track {
            r#type: "audio".to_string(),
            number: 2,
            codec: "eac3".to_string(),
            language: "eng".to_string(),
            title: "Surround".to_string(),
            channels: 6,
            ..Track::default()
        },
    ];
    env.store
        .save_video_file(&mut live, &mut tracks)
        .await
        .expect("file");
    let mut old = VideoFile {
        owner_kind: OWNER_MOVIE.to_string(),
        owner_id: movie.id.clone(),
        library_id: library.id.clone(),
        rel_path: "secret/dune-1080p.mkv".to_string(),
        size: 999,
        mtime: Timestamp(1_000),
        version: "v1".to_string(),
        ..VideoFile::default()
    };
    env.store
        .save_video_file(&mut old, &mut [])
        .await
        .expect("old file");
    env.store
        .mark_file_removed(&old.id, Timestamp(3_000))
        .await
        .expect("remove");

    let reply = env.get(&format!("/api/v1/movies/{}", movie.id)).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let got = reply.json();
    assert_eq!(got["id"], movie.id);
    assert_eq!(got["library_id"], library.id);
    assert_eq!(got["title"], "Dune");
    assert_eq!(got["original_title"], "Dune: Part One");
    assert_eq!(got["original_language"], "en");
    assert_eq!(got["year"], 2021);
    assert_eq!(got["release_date"], "2021-10-22");
    assert_eq!(got["runtime_s"], 9300);
    assert_eq!(got["status"], "Released");
    assert_eq!(got["overview"], "Spice.");
    assert_eq!(got["tagline"], "Long live the fighters.");
    assert_eq!(got["homepage"], "https://example.com/dune");
    assert_eq!(got["content_rating"], "PG-13");
    assert_eq!(got["adult"], true);
    assert_eq!(got["collection_name"], "Dune Collection");
    assert_eq!(got["match_status"], MATCH_MANUAL);
    assert_eq!(
        got["ratings"],
        serde_json::json!([{"source":"tmdb","value":8.1,"votes":1234}])
    );
    for list in [
        "genres",
        "keywords",
        "production_companies",
        "production_countries",
        "spoken_languages",
    ] {
        assert_eq!(got[list].as_array().expect(list).len(), 1, "{list}");
    }
    assert_eq!(got["external_ids"]["tmdb"], "438631");
    assert_eq!(got["external_ids"]["imdb"], "tt1160419");
    assert_eq!(got["external_ids"].as_object().expect("ids").len(), 2);
    assert_eq!(
        got["poster_url"],
        format!("/images/movies/{}/poster", movie.id)
    );
    assert_eq!(
        got["backdrop_url"],
        format!("/images/movies/{}/backdrop", movie.id)
    );
    assert_eq!(got["logo_url"], format!("/images/movies/{}/logo", movie.id));
    let logo = env.get(&format!("/images/movies/{}/logo", movie.id)).await;
    assert_eq!((logo.status, logo.text().as_str()), (200, "logo"));
    assert_eq!(got["metadata_updated_at"], "2023-11-14T22:13:20Z");
    assert!(got["added_at"].as_str().is_some_and(|s| !s.is_empty()));

    let files = got["files"].as_array().expect("files");
    assert_eq!(files.len(), 1, "want the live file only");
    let file = &files[0];
    assert_eq!(file["id"], live.id);
    assert_eq!(file["edition"], "4K");
    assert_eq!(file["container"], "matroska");
    assert_eq!(file["duration_ms"], 9_000_000);
    assert_eq!(file["size"], 12345);
    assert_eq!(file["playable"], true);
    let tracks = file["tracks"].as_array().expect("tracks");
    assert_eq!(tracks.len(), 2);
    let by_type: HashMap<&str, &serde_json::Value> = tracks
        .iter()
        .map(|track| (track["type"].as_str().unwrap_or_default(), track))
        .collect();
    let video = by_type["video"];
    assert_eq!(video["number"], 1);
    assert_eq!(video["codec"], "hevc");
    assert_eq!(video["default"], true);
    assert_eq!(video["width"], 3840);
    assert_eq!(video["height"], 2160);
    let audio = by_type["audio"];
    assert_eq!(audio["number"], 2);
    assert_eq!(audio["codec"], "eac3");
    assert_eq!(audio["language"], "eng");
    assert_eq!(audio["title"], "Surround");
    assert_eq!(audio["channels"], 6);
    assert_eq!(audio["default"], false);
    assert_eq!(audio["forced"], false);

    // Every documented field is present; lists are [] and no path leaks.
    for key in [
        "id",
        "library_id",
        "title",
        "original_title",
        "original_language",
        "year",
        "release_date",
        "runtime_s",
        "status",
        "overview",
        "tagline",
        "homepage",
        "content_rating",
        "adult",
        "ratings",
        "genres",
        "keywords",
        "production_companies",
        "production_countries",
        "spoken_languages",
        "collection_name",
        "match_status",
        "external_ids",
        "poster_url",
        "backdrop_url",
        "added_at",
        "metadata_updated_at",
        "files",
    ] {
        assert!(got.get(key).is_some(), "detail is missing {key:?}");
    }
    for key in [
        "ratings",
        "genres",
        "keywords",
        "production_companies",
        "production_countries",
        "spoken_languages",
        "files",
    ] {
        assert!(!got[key].is_null(), "{key} is null");
    }
    let text = reply.text();
    for leak in [
        "rel_path",
        "secret/dune",
        library.root_path.as_str(),
        r#""version""#,
        r#""media_info""#,
        r#""mtime"#,
    ] {
        assert!(!text.contains(leak), "detail leaks {leak:?}: {text}");
    }
    // Boolean track flags are always present, even when false.
    for track in tracks {
        for key in ["type", "number", "default", "forced"] {
            assert!(track.get(key).is_some(), "track is missing {key:?}");
        }
    }
}

// --- images ------------------------------------------------------------

// --- image sizes -------------------------------------------------------

use crate::image_sizes::testing::jpeg;

fn size_of(reply: &Reply) -> (u32, u32) {
    let image = image::load_from_memory(&reply.body).expect("decode");
    (image.width(), image.height())
}

// --- rows --------------------------------------------------------------

async fn seed_rows(env: &Env) -> (Library, Library) {
    let films = films(&env.store).await;
    let shows = shows(&env.store).await;
    let alpha = super::movie(&env.store, &films, "Alpha", 0).await;
    super::file(&env.store, &films, &alpha, "Alpha.mkv").await;
    set_movie_fields(&env.db, &alpha.id, "", Some(6.0), &["Anime"], true).await;
    let bravo = super::movie(&env.store, &films, "Bravo", 0).await;
    super::file(&env.store, &films, &bravo, "Bravo.mkv").await;
    set_movie_fields(&env.db, &bravo.id, "", Some(9.0), &["Drama"], true).await;
    let charlie = super::movie(&env.store, &films, "Charlie", 0).await;
    super::file(&env.store, &films, &charlie, "Charlie.mkv").await;
    set_movie_fields(&env.db, &charlie.id, "", None, &["Anime"], true).await;
    let delta = playable_series(&env.store, &shows, "Delta").await;
    set_series_fields(&env.db, &delta.id, "", Some(3.0), &[], true).await;
    (films, shows)
}

// --- shortcuts ---------------------------------------------------------

#[tokio::test]
async fn shortcuts_create_list_patch_delete() {
    let env = env().await;
    insert_user(&env.db, "u1").await;
    insert_user(&env.db, "u2").await;

    let reply = env
        .request(
            Method::POST,
            "/api/v1/me/shortcuts",
            Some("u1"),
            Some(serde_json::json!({
                "name": "  Anime  ",
                "filter": {"genre": "Anime"},
                "pinned": true,
                "position": 1,
            })),
        )
        .await;
    assert_eq!(reply.status, 201, "{}", reply.text());
    let created = reply.json();
    let id = created["id"].as_str().expect("id").to_string();
    assert_eq!(created["name"], "Anime", "the name is trimmed");
    assert_eq!(created["pinned"], true);
    assert_eq!(created["position"], 1);
    assert_eq!(
        created["filter"],
        serde_json::json!({
            "kind": "",
            "library_id": [],
            "tag": "",
            "genre": "Anime",
            "year": 0,
            "collection_id": "",
        })
    );

    let reply = env.get_as("u1", "/api/v1/me/shortcuts").await;
    let items = reply.json()["items"].clone();
    let items = items.as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], id);
    let reply = env.get_as("u2", "/api/v1/me/shortcuts").await;
    assert_eq!(reply.item_count(), 0, "u2 sees u1's shortcuts");

    let reply = env
        .request(
            Method::PATCH,
            &format!("/api/v1/me/shortcuts/{id}"),
            Some("u1"),
            Some(serde_json::json!({
                "id": id,
                "name": "Anime shows",
                "filter": {"kind": "series", "library_id": []},
                "pinned": false,
            })),
        )
        .await;
    let patched = reply.json();
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(patched["name"], "Anime shows");
    assert_eq!(patched["pinned"], false);
    assert_eq!(patched["filter"]["kind"], "series");
    assert_eq!(patched["position"], 1);

    let reply = env
        .call(
            Method::DELETE,
            &format!("/api/v1/me/shortcuts/{id}"),
            Some("u1"),
            false,
            None,
        )
        .await;
    assert_eq!(reply.status, 204, "{}", reply.text());
    let reply = env.get_as("u1", "/api/v1/me/shortcuts").await;
    assert_eq!(reply.item_count(), 0, "list after delete");
}

#[tokio::test]
async fn shortcut_validation() {
    let env = env().await;
    insert_user(&env.db, "u1").await;
    let long = "a".repeat(101);
    let cases: Vec<(&str, serde_json::Value, &str)> = vec![
        (
            "blank name",
            serde_json::json!({"name": "   "}),
            "invalid_name",
        ),
        (
            "long name",
            serde_json::json!({"name": long}),
            "invalid_name",
        ),
        (
            "bad kind",
            serde_json::json!({"name": "x", "filter": {"kind": "album"}}),
            "invalid_kind",
        ),
        (
            "free text",
            serde_json::json!({"name": "x", "filter": {"q": "alpha"}}),
            "invalid_json",
        ),
        (
            "unknown filter field",
            serde_json::json!({"name": "x", "filter": {"rating": 9}}),
            "invalid_json",
        ),
        (
            "bad year",
            serde_json::json!({"name": "x", "filter": {"year": 99999}}),
            "invalid_year",
        ),
        (
            "negative position",
            serde_json::json!({"name": "x", "position": -1}),
            "invalid_position",
        ),
    ];
    for (name, body, code) in cases {
        let reply = env
            .request(Method::POST, "/api/v1/me/shortcuts", Some("u1"), Some(body))
            .await;
        assert_eq!(
            (reply.status, reply.error_code().as_str()),
            (400, code),
            "{name}: {}",
            reply.text()
        );
    }

    let reply = env
        .request(
            Method::POST,
            "/api/v1/me/shortcuts",
            Some("u1"),
            Some(serde_json::json!({"name": "Keep"})),
        )
        .await;
    assert_eq!(reply.status, 201);
    let target = format!(
        "/api/v1/me/shortcuts/{}",
        reply.json()["id"].as_str().expect("id")
    );
    let reply = env
        .request(
            Method::PATCH,
            &target,
            Some("u1"),
            Some(serde_json::json!({"id": "other", "name": "x"})),
        )
        .await;
    assert_eq!(
        (reply.status, reply.error_code().as_str()),
        (400, "invalid_id"),
        "{}",
        reply.text()
    );
    let reply = env
        .request(
            Method::PATCH,
            &target,
            Some("u1"),
            Some(serde_json::json!({"name": ""})),
        )
        .await;
    assert_eq!(
        (reply.status, reply.error_code().as_str()),
        (400, "invalid_name"),
        "{}",
        reply.text()
    );
}

// --- series ------------------------------------------------------------

// --- one season --------------------------------------------------------

/// `cast` cast and `crew` crew credits from TMDB for `owner`.
async fn seed_credits(env: &Env, owner: &str, owner_id: &str, cast: usize, crew: usize) {
    let credit = |i: usize, kind: &str| Credit {
        provider: "tmdb".to_string(),
        provider_id: format!("{kind}{i}"),
        credit_id: format!("{owner_id}-{kind}{i}"),
        name: format!("Person {kind} {i}"),
        original_name: format!("Person {kind} {i}"),
        known_for_department: "Acting".to_string(),
        popularity: 4.2,
        profile_url: format!("https://img.example/w185/{kind}{i}.jpg"),
        kind: kind.to_string(),
        character: if kind == "cast" {
            format!("Character {i}")
        } else {
            String::new()
        },
        department: if kind == "crew" {
            "Writing".to_string()
        } else {
            String::new()
        },
        job: if kind == "crew" {
            "Writer".to_string()
        } else {
            String::new()
        },
        order: Some(i as i64),
        ..Credit::default()
    };
    let credits: Vec<Credit> = (0..cast)
        .map(|i| credit(i, "cast"))
        .chain((0..crew).map(|i| credit(i, "crew")))
        .collect();
    env.store
        .replace_credits(owner, owner_id, "tmdb", &credits)
        .await
        .expect("credits");
}

#[tokio::test]
async fn season_detail() {
    let env = env().await;
    let library = shows(&env.store).await;
    let series = super::series(&env.store, &library, "Dark", 2017).await;
    let mut season1 = Season {
        series_id: series.id.clone(),
        number: 1,
        title: "Season 1".to_string(),
        overview: "A child goes missing.".to_string(),
        air_date: "2017-12-01".to_string(),
        ..Season::default()
    };
    env.store
        .create_season(&mut season1)
        .await
        .expect("season 1");
    let season2 = super::season(&env.store, &series, 2).await;
    let with_file = super::episode(&env.store, &season1, 1, "Secrets").await;
    super::episode(&env.store, &season1, 2, "Lies").await;
    file_of(
        &env.store,
        OWNER_EPISODE,
        &with_file.id,
        &library,
        "dark-s01e01.mkv",
        true,
    )
    .await;
    insert_image(
        &env.db,
        OWNER_SEASON,
        &season1.id,
        IMAGE_POSTER,
        &format!("images/{}/poster.jpg", season1.id),
    )
    .await;
    seed_credits(&env, OWNER_SEASON, &season1.id, 2, 1).await;
    // The series' own credits stay out of a season's answer.
    seed_credits(&env, OWNER_SERIES, &series.id, 5, 5).await;

    let reply = env
        .get(&format!("/api/v1/series/{}/seasons/1", series.id))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let got = reply.json();
    assert_eq!(got["id"], season1.id);
    assert_eq!(got["series_id"], series.id);
    assert_eq!(got["number"], 1);
    assert_eq!(got["title"], "Season 1");
    assert_eq!(got["overview"], "A child goes missing.");
    assert_eq!(got["air_date"], "2017-12-01");
    assert_eq!(
        got["poster_url"],
        format!("/images/seasons/{}/poster", season1.id)
    );
    assert_eq!(
        (
            got["episode_count"].as_i64(),
            got["available_count"].as_i64()
        ),
        (Some(2), Some(1))
    );
    let cast = got["cast"].as_array().expect("cast");
    let crew = got["crew"].as_array().expect("crew");
    assert_eq!((cast.len(), crew.len()), (2, 1));
    assert_eq!(cast[0]["name"], "Person cast 0");
    assert_eq!(cast[0]["character"], "Character 0");
    assert_eq!(crew[0]["job"], "Writer");
    for key in ["added_at", "updated_at"] {
        assert!(got[key].as_str().is_some_and(|s| !s.is_empty()), "{key}");
    }

    // A season with no credits, episodes or poster: empty lists, zero counts.
    let reply = env
        .get(&format!("/api/v1/series/{}/seasons/2", series.id))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let text = reply.text();
    assert!(text.contains(r#""cast":[]"#), "cast: {text}");
    assert!(text.contains(r#""crew":[]"#), "crew: {text}");
    let got = reply.json();
    assert_eq!(got["id"], season2.id);
    assert_eq!(
        (
            got["episode_count"].as_i64(),
            got["available_count"].as_i64()
        ),
        (Some(0), Some(0))
    );
    assert!(got.get("poster_url").is_none(), "poster: {text}");
}

// --- episodes ----------------------------------------------------------

#[tokio::test]
async fn series_episodes_merge_the_guide() {
    let env = env().await;
    let library = shows(&env.store).await;
    let series = super::series(&env.store, &library, "Dark", 0).await;
    let season = super::season(&env.store, &series, 1).await;
    let episode1 = super::episode(&env.store, &season, 1, "Secrets").await;
    file_of(
        &env.store,
        OWNER_EPISODE,
        &episode1.id,
        &library,
        "dark-s01e01.mkv",
        true,
    )
    .await;
    let guide_episode = |number: i64, title: &str, air_date: &str| GuideEpisode {
        number,
        title: title.to_string(),
        air_date: air_date.to_string(),
        ..GuideEpisode::default()
    };
    let mut title = TitleMetadata {
        kind: TITLE_SERIES.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "70523".to_string(),
        title: "Dark".to_string(),
        detailed: true,
        ..TitleMetadata::default()
    };
    env.store
        .upsert_title_metadata(&mut title)
        .await
        .expect("title");
    env.store
        .link_metadata(OWNER_SERIES, &series.id, &title.id, &[])
        .await
        .expect("link");
    env.store
        .replace_series_guide(
            &series.id,
            "tmdb",
            "70523",
            &[
                GuideSeason {
                    number: 0,
                    title: "Specials".to_string(),
                    episode_count: 1,
                    episodes: vec![guide_episode(1, "Recap", "2017-01-01")],
                    ..GuideSeason::default()
                },
                GuideSeason {
                    number: 1,
                    episode_count: 3,
                    episodes: vec![
                        guide_episode(1, "Secrets", "2017-12-01"),
                        guide_episode(2, "Lies", "2017-12-08"),
                        guide_episode(3, "Future", "2999-01-01"),
                    ],
                    ..GuideSeason::default()
                },
                GuideSeason {
                    number: 2,
                    episode_count: 1,
                    episodes: vec![guide_episode(1, "Only in the guide", "")],
                    ..GuideSeason::default()
                },
            ],
        )
        .await
        .expect("guide");

    let reply = env
        .get(&format!("/api/v1/series/{}/episodes", series.id))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let body = reply.json();
    let seasons = body["seasons"].as_array().expect("seasons");
    let numbers: Vec<i64> = seasons
        .iter()
        .map(|s| s["number"].as_i64().unwrap())
        .collect();
    assert_eq!(numbers, [1, 2, 0], "specials last");
    assert_eq!(seasons[0]["episode_count"], 3);
    assert_eq!(seasons[0]["available_count"], 1);
    assert_eq!(seasons[0]["id"], season.id);
    assert!(
        seasons[1].get("id").is_none(),
        "guide-only season has no id"
    );
    let items = body["items"].as_array().expect("items");
    let view: Vec<(i64, i64, &str)> = items
        .iter()
        .map(|i| {
            (
                i["season_number"].as_i64().unwrap(),
                i["number"].as_i64().unwrap(),
                i["availability"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        view,
        [
            (1, 1, "available"),
            (1, 2, "missing"),
            (1, 3, "unaired"),
            (2, 1, "unaired"),
            (0, 1, "missing"),
        ]
    );
    assert_eq!(items[0]["id"], episode1.id);
    assert!(items[1].get("id").is_none());
    assert_eq!(items[1]["title"], "Lies");
    assert_eq!(items[1]["playable"], false);

    // A downloaded still gives the guide-only episode a thumbnail.
    assert!(items[1]["thumb_url"].is_null());
    let row = env
        .store
        .guide_episode_id(&series.id, 1, 2)
        .await
        .expect("lookup")
        .expect("guide episode row");
    env.write_file(&format!("images/{row}/thumb.jpg"), b"still");
    insert_image(
        &env.db,
        OWNER_METADATA,
        &row,
        IMAGE_THUMB,
        &format!("images/{row}/thumb.jpg"),
    )
    .await;
    let again = env
        .get(&format!("/api/v1/series/{}/episodes", series.id))
        .await;
    let thumb = format!("/images/series/{}/episodes/1/2/thumb", series.id);
    assert_eq!(again.json()["items"][1]["thumb_url"], thumb);
    assert_eq!(
        again.json()["items"][1]["still_url"],
        thumb,
        "the thumb stands in"
    );
    let still = env.get(&thumb).await;
    assert_eq!(still.status, 200);
    assert_eq!(still.body, b"still");

    // A deferred still has a URL and serves the thumb while it is missing.
    env.store
        .replace_images(
            OWNER_METADATA,
            &row,
            IMAGE_STILL,
            &[Image {
                source_url: "https://example.test/still.jpg".into(),
                ..Image::default()
            }],
        )
        .await
        .unwrap();
    let large = format!("/images/series/{}/episodes/1/2/still", series.id);
    let deferred = env
        .get(&format!("/api/v1/series/{}/episodes", series.id))
        .await;
    assert_eq!(deferred.json()["items"][1]["still_url"], large);
    let stand_in = env.get(&large).await;
    assert_eq!(stand_in.body, b"still");
    assert_eq!(
        stand_in.headers["cache-control"], "no-store",
        "a client must not keep the small one"
    );
    env.store
        .replace_images(OWNER_METADATA, &row, IMAGE_STILL, &[])
        .await
        .unwrap();

    // A downloaded full-size still gets its own URL.
    env.write_file(&format!("images/{row}/still.jpg"), b"large");
    insert_image(
        &env.db,
        OWNER_METADATA,
        &row,
        IMAGE_STILL,
        &format!("images/{row}/still.jpg"),
    )
    .await;
    let large = format!("/images/series/{}/episodes/1/2/still", series.id);
    let again = env
        .get(&format!("/api/v1/series/{}/episodes", series.id))
        .await;
    assert_eq!(again.json()["items"][1]["thumb_url"], thumb);
    assert_eq!(again.json()["items"][1]["still_url"], large);
    let got = env.get(&large).await;
    assert_eq!(got.status, 200);
    assert_eq!(got.body, b"large");
    let missing = env
        .get(&format!("/images/series/{}/episodes/1/3/still", series.id))
        .await;
    assert_eq!(missing.status, 404);
    let missing = env
        .get(&format!("/images/series/{}/episodes/1/3/thumb", series.id))
        .await;
    assert_eq!(missing.status, 404);

    let only = env
        .get(&format!("/api/v1/series/{}/episodes?season=2", series.id))
        .await;
    assert_eq!(only.item_count(), 1);
    assert_eq!(only.json()["seasons"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn episode_rows_without_a_file_are_listed_but_not_counted() {
    let env = env().await;
    let library = shows(&env.store).await;
    let series = super::series(&env.store, &library, "Dark", 0).await;
    let season = super::season(&env.store, &series, 1).await;
    let owned = super::episode(&env.store, &season, 1, "Owned").await;
    file_of(
        &env.store,
        OWNER_EPISODE,
        &owned.id,
        &library,
        "dark-s01e01.mkv",
        true,
    )
    .await;
    let mut aired = super::episode(&env.store, &season, 2, "Aired").await;
    aired.air_date = "2017-12-08".to_string();
    aired.match_status = "matched".to_string();
    env.store.save_episode(&mut aired).await.expect("aired");
    let mut future = super::episode(&env.store, &season, 3, "Future").await;
    future.air_date = "2999-01-01".to_string();
    future.match_status = "matched".to_string();
    env.store.save_episode(&mut future).await.expect("future");
    // A season that holds only rows without a file.
    let empty_season = super::season(&env.store, &series, 2).await;
    let mut lone = super::episode(&env.store, &empty_season, 1, "Lone").await;
    lone.air_date = "2018-01-01".to_string();
    env.store.save_episode(&mut lone).await.expect("lone");

    let reply = env
        .get(&format!("/api/v1/series/{}/episodes", series.id))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    let body = reply.json();
    let items = body["items"].as_array().expect("items");
    let view: Vec<(&str, &str)> = items
        .iter()
        .map(|i| {
            (
                i["title"].as_str().unwrap(),
                i["availability"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        view,
        [
            ("Owned", "available"),
            ("Aired", "missing"),
            ("Future", "unaired"),
            ("Lone", "missing"),
        ]
    );
    assert_eq!(items[1]["id"], aired.id, "a row without a file has an id");
    assert_eq!(items[1]["season_id"], season.id);
    assert_eq!(items[1]["playable"], false);
    assert!(items[0]["added_at"].is_string());
    assert!(items[1].get("added_at").is_none(), "no file, no added_at");
    let seasons = body["seasons"].as_array().expect("seasons");
    assert_eq!(
        (
            seasons[0]["episode_count"].as_i64(),
            seasons[0]["available_count"].as_i64()
        ),
        (Some(3), Some(1))
    );
    assert_eq!(
        (
            seasons[1]["episode_count"].as_i64(),
            seasons[1]["available_count"].as_i64()
        ),
        (Some(1), Some(0))
    );

    // The series detail carries the same counts per season.
    let detail = env.get(&format!("/api/v1/series/{}", series.id)).await;
    let detail = detail.json();
    let counts: Vec<(i64, i64)> = detail["seasons"]
        .as_array()
        .expect("seasons")
        .iter()
        .map(|s| {
            (
                s["episode_count"].as_i64().unwrap(),
                s["available_count"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(counts, [(3, 1), (1, 0)]);

    // The episode detail has a null added_at until a file arrives.
    let reply = env.get(&format!("/api/v1/episodes/{}", aired.id)).await;
    assert_eq!(reply.status, 200);
    assert!(reply.json()["added_at"].is_null());
    let reply = env.get(&format!("/api/v1/episodes/{}", owned.id)).await;
    assert!(reply.json()["added_at"].is_string());

    // Library counts: only episodes (and seasons, series) with a file.
    let counts = env
        .store
        .library_counts_for(&library.id)
        .await
        .expect("counts");
    assert_eq!((counts.series, counts.seasons, counts.episodes), (1, 1, 1));

    // The specials are not a season; their episodes count.
    let specials = super::season(&env.store, &series, 0).await;
    let special = super::episode(&env.store, &specials, 1, "Extra").await;
    episode_file(&env.store, &library, &special, "s/S00E01.mkv").await;
    let counts = env
        .store
        .library_counts_for(&library.id)
        .await
        .expect("counts");
    assert_eq!((counts.series, counts.seasons, counts.episodes), (1, 1, 2));

    // The guide-url image route serves the episode row's own still first.
    env.write_file(&format!("images/{}/thumb.jpg", aired.id), b"own");
    insert_image(
        &env.db,
        OWNER_EPISODE,
        &aired.id,
        IMAGE_THUMB,
        &format!("images/{}/thumb.jpg", aired.id),
    )
    .await;
    let got = env
        .get(&format!("/images/series/{}/episodes/1/2/thumb", series.id))
        .await;
    assert_eq!((got.status, got.body.as_slice()), (200, b"own".as_slice()));
}

#[tokio::test]
async fn series_languages() {
    let env = env().await;
    let library = shows(&env.store).await;
    let series = super::series(&env.store, &library, "Test", 0).await;
    let add = |number: i64, language: &'static str, removed: bool, probed: bool| {
        let store = Arc::clone(&env.store);
        let library = library.clone();
        let series = series.clone();
        async move {
            let season = super::season(&store, &series, number).await;
            let episode = super::episode(&store, &season, 1, "Episode").await;
            let mut file = file_of(
                &store,
                OWNER_EPISODE,
                &episode.id,
                &library,
                &format!("{number}.mkv"),
                probed,
            )
            .await;
            store
                .save_video_file(
                    &mut file,
                    &mut [
                        Track {
                            r#type: "audio".to_string(),
                            number: 1,
                            language: language.to_string(),
                            ..Track::default()
                        },
                        Track {
                            r#type: "subtitle".to_string(),
                            number: 1,
                            language: "eng".to_string(),
                            ..Track::default()
                        },
                        Track {
                            r#type: "subtitle".to_string(),
                            number: 2,
                            language: "und".to_string(),
                            ..Track::default()
                        },
                    ],
                )
                .await
                .expect("tracks");
            if removed {
                store
                    .mark_file_removed(&file.id, Timestamp(3_000))
                    .await
                    .expect("remove");
            }
        }
    };
    add(1, "eng", false, true).await;
    add(2, "en", false, true).await;
    add(3, "jpn", false, true).await;
    add(4, "fra", true, true).await;
    add(5, "deu", false, false).await;

    let reply = env
        .get(&format!("/api/v1/series/{}/languages", series.id))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        reply.json()["audio"],
        serde_json::json!(["en", "ja"]),
        "{}",
        reply.text()
    );
    assert_eq!(reply.json()["subtitle"], serde_json::json!(["en"]));

    let reply = env.get("/api/v1/series/missing/languages").await;
    assert_eq!(reply.status, 404);
}

// --- cache tests -------------------------------------------------------

#[tokio::test]
async fn titles_answer_304_while_unchanged() {
    let env = env().await;
    seed_titles(&env).await;

    let etag = etag_of(&env, "", "/api/v1/titles").await;
    let reply = conditional(&env, "", "/api/v1/titles", &etag).await;
    assert_eq!(reply.status, 304, "want an empty 304");
    assert!(reply.body.is_empty());
    assert_eq!(reply.header(http::header::ETAG), etag);
    assert_eq!(
        reply.header(http::header::CACHE_CONTROL),
        "private, no-cache"
    );
    let reply = conditional(&env, "", "/api/v1/titles", "\"other\"").await;
    assert_eq!(reply.status, 200, "a different ETag");
}

/// Go's metadata write moved the library stamp as well; that assertion is
/// step 5 (the metadata step is not ported).
#[tokio::test]
async fn title_etag_changes_when_a_library_changes() {
    let env = env().await;
    let (films, _, _) = seed_titles(&env).await;

    let target = format!("/api/v1/libraries/{}/titles?sort=added_desc", films.id);
    let before = etag_of(&env, "", &target).await;

    // A new title in the library: a scan writes it.
    let mut movie = Movie {
        library_id: films.id.clone(),
        title: "Echo".to_string(),
        sort_title: "Echo".to_string(),
        ..Movie::default()
    };
    env.store.create_movie(&mut movie).await.expect("movie");
    let reply = conditional(&env, "", &target, &before).await;
    assert_eq!(reply.status, 200, "after a new title: {}", reply.text());
    let after = etag_of(&env, "", &target).await;
    assert_ne!(after, before, "the ETag did not change after a new title");

    // A metadata write moves the stamp too, even though no title is added.
    let update = crate::MovieUpdate {
        title: "Echo".to_string(),
        sort_title: "Echo".to_string(),
        ratings: r#"[{"source":"tmdb","value":8,"votes":1}]"#.to_string(),
        match_status: crate::MATCH_MATCHED.to_string(),
        ..crate::MovieUpdate::default()
    };
    env.store
        .apply_movie_metadata(&movie.id, &update)
        .await
        .expect("metadata");
    assert_ne!(
        etag_of(&env, "", &target).await,
        after,
        "the ETag did not change after a metadata write"
    );

    // A library edit and a scan finishing move the stamp as well.
    let edited = etag_of(&env, "", &target).await;
    env.store
        .update_library(
            &films.id,
            &LibraryPatch {
                name: Some("Films renamed".to_string()),
                ..LibraryPatch::default()
            },
        )
        .await
        .expect("rename");
    assert_ne!(
        etag_of(&env, "", &target).await,
        edited,
        "the ETag did not change after a library edit"
    );
    let edited = etag_of(&env, "", &target).await;
    env.store
        .touch_scan(&films.id, Timestamp::now())
        .await
        .expect("scan");
    assert_ne!(
        etag_of(&env, "", &target).await,
        edited,
        "the ETag did not change after a scan"
    );
}

fn poster(path: &str) -> Image {
    Image {
        file_path: path.to_string(),
        ..Image::default()
    }
}

/// The libraries the changes since the last call name, each once.
fn announced(
    rx: &mut tokio::sync::broadcast::Receiver<moss_platform::changes::Batch>,
) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    while let Ok(batch) = rx.try_recv() {
        for change in batch.iter() {
            if change.kind == moss_platform::changes::Kind::Library {
                out.insert(change.id.clone());
            }
        }
    }
    out
}

/// A list fetched between a title's metadata and its poster must not
/// validate any more once the poster is stored, in every library that holds
/// the title.
#[tokio::test]
async fn a_stored_poster_reaches_the_lists_of_every_library_that_shows_it() {
    let env = env().await;
    let films = films(&env.store).await;
    let films_b = library_named(&env.store, "Films B", KIND_MOVIES).await;
    let other = library_named(&env.store, "Films C", KIND_MOVIES).await;
    let shows = shows(&env.store).await;
    let mut title = crate::TitleMetadata {
        kind: TITLE_MOVIE.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "1".to_string(),
        title: "Alpha".to_string(),
        ..crate::TitleMetadata::default()
    };
    env.store.upsert_title_metadata(&mut title).await.unwrap();
    for library in [&films, &films_b] {
        let movie = super::movie(&env.store, library, "Alpha", 0).await;
        super::file(&env.store, library, &movie, "Alpha.mkv").await;
        env.store
            .link_metadata(OWNER_MOVIE, &movie.id, &title.id, &[])
            .await
            .expect("link");
    }
    let targets = [
        "/api/v1/rows/just_added".to_string(),
        format!("/api/v1/libraries/{}/titles", films.id),
        format!("/api/v1/libraries/{}/titles", films_b.id),
    ];
    let mut etags = Vec::new();
    for target in &targets {
        etags.push(etag_of(&env, "", target).await);
    }
    let unrelated = format!("/api/v1/libraries/{}/titles", other.id);
    let unrelated_etag = etag_of(&env, "", &unrelated).await;

    let mut rx = env.db.db().changes().subscribe();
    env.store
        .replace_images(OWNER_METADATA, &title.id, IMAGE_POSTER, &[poster("a.jpg")])
        .await
        .expect("poster");
    assert_eq!(
        announced(&mut rx),
        [films.id.clone(), films_b.id.clone()].into()
    );
    for (target, etag) in targets.iter().zip(&etags) {
        let reply = conditional(&env, "", target, etag).await;
        assert_eq!(reply.status, 200, "{target}");
        let url = reply.json()["items"][0]["poster_url"].clone();
        assert!(
            url.as_str().is_some_and(|url| url.ends_with("/poster")),
            "{target}: {url}"
        );
    }
    let reply = conditional(&env, "", &unrelated, &unrelated_etag).await;
    assert_eq!(reply.status, 304, "a library without the title");

    // A season's and an episode's art count for the library of the show; its
    // metadata row stands under the show's.
    let series = playable_series(&env.store, &shows, "Delta").await;
    let mut show = crate::TitleMetadata {
        kind: TITLE_SERIES.to_string(),
        provider_id: "2".to_string(),
        id: String::new(),
        ..title.clone()
    };
    env.store.upsert_title_metadata(&mut show).await.unwrap();
    let mut season = crate::TitleMetadata {
        kind: crate::TITLE_SEASON.to_string(),
        provider_id: "2/s1".to_string(),
        parent_id: show.id.clone(),
        id: String::new(),
        ..title.clone()
    };
    env.store.upsert_title_metadata(&mut season).await.unwrap();
    announced(&mut rx);
    let linked = env
        .store
        .link_metadata(OWNER_SERIES, &series.id, &show.id, &[])
        .await
        .expect("link");
    assert_eq!(announced(&mut rx), [shows.id.clone()].into(), "a link");
    let stored = env.store.list_seasons(&linked).await.unwrap();
    for (kind, id) in [
        (OWNER_METADATA, &show.id),
        (OWNER_METADATA, &season.id),
        (OWNER_SEASON, &stored[0].id),
        (OWNER_SERIES, &linked),
    ] {
        env.store
            .replace_images(kind, id, IMAGE_POSTER, &[poster("b.jpg")])
            .await
            .expect("image");
        assert_eq!(announced(&mut rx), [shows.id.clone()].into(), "{kind}");
    }
    env.store
        .replace_images(OWNER_PERSON, "p1", crate::IMAGE_PROFILE, &[poster("p.jpg")])
        .await
        .expect("photo");
    assert!(announced(&mut rx).is_empty(), "a person is in no library");
}

/// A link changes what a list shows: the title's id and shared artwork.
#[tokio::test]
async fn a_link_to_stored_artwork_changes_the_etag() {
    let env = env().await;
    let (films, _, _) = seed_titles(&env).await;
    let mut title = crate::TitleMetadata {
        kind: TITLE_MOVIE.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "1".to_string(),
        title: "Alpha".to_string(),
        ..crate::TitleMetadata::default()
    };
    env.store.upsert_title_metadata(&mut title).await.unwrap();
    env.store
        .replace_images(OWNER_METADATA, &title.id, IMAGE_POSTER, &[poster("a.jpg")])
        .await
        .expect("poster");
    let target = format!("/api/v1/libraries/{}/titles", films.id);
    let before = etag_of(&env, "", &target).await;
    let alpha = env.store.find_movie(&films.id, "Alpha", 0).await.unwrap();
    env.store
        .link_metadata(OWNER_MOVIE, &alpha.id, &title.id, &[])
        .await
        .expect("link");
    let reply = conditional(&env, "", &target, &before).await;
    assert_eq!(reply.status, 200);
    let items = reply.json()["items"].clone();
    assert_eq!(items[0]["metadata_id"], title.id);
    assert!(items[0]["poster_url"]
        .as_str()
        .is_some_and(|u| !u.is_empty()));
}

/// Every committed write to a library's titles names the library.
#[tokio::test]
async fn a_write_to_a_title_announces_its_library() {
    let env = env().await;
    let films = films(&env.store).await;
    library_named(&env.store, "Films B", KIND_MOVIES).await;
    let want = std::collections::BTreeSet::from([films.id.clone()]);
    let mut rx = env.db.db().changes().subscribe();

    let movie = super::movie(&env.store, &films, "Alpha", 0).await;
    assert_eq!(announced(&mut rx), want, "a new title");
    let file = super::file(&env.store, &films, &movie, "Alpha.mkv").await;
    assert_eq!(announced(&mut rx), want, "a new file");
    env.store
        .apply_movie_metadata(&movie.id, &crate::MovieUpdate::default())
        .await
        .expect("metadata");
    assert_eq!(announced(&mut rx), want, "its metadata");
    env.store
        .replace_credits(OWNER_MOVIE, &movie.id, "tmdb", &[])
        .await
        .expect("credits");
    assert_eq!(announced(&mut rx), want, "its credits");
    env.store
        .mark_file_removed(&file.id, Timestamp::now())
        .await
        .expect("remove");
    assert_eq!(announced(&mut rx), want, "a removed file");
    env.store
        .delete_movie(&movie.id, &[], "admin")
        .await
        .expect("delete");
    assert_eq!(announced(&mut rx), want, "a deleted title");
}

/// A page that opens a series just requested reads its flags before the guide
/// has made its rows: it hears of the library once more, after the last row.
#[tokio::test]
async fn new_guide_rows_announce_their_library_once_after_the_last_row() {
    let env = env().await;
    let shows = shows(&env.store).await;
    let mut series = crate::Series {
        library_id: shows.id.clone(),
        title: "Delta".to_string(),
        sort_title: "Delta".to_string(),
        ..crate::Series::default()
    };
    env.store.create_series(&mut series).await.expect("series");
    let guide: Vec<crate::GuideSeason> = [1, 2]
        .map(|number| crate::GuideSeason {
            number,
            episodes: [1, 2]
                .map(|number| crate::GuideEpisode {
                    number,
                    ..crate::GuideEpisode::default()
                })
                .to_vec(),
            ..crate::GuideSeason::default()
        })
        .to_vec();
    let mut rx = env.db.db().changes().subscribe();
    let rows = env
        .store
        .ensure_guide_episodes(&series.id, &guide, true)
        .await
        .expect("rows");
    assert_eq!(rows.len(), 4);
    let heard = rx.try_recv().expect("a change");
    assert_eq!(
        *heard,
        [moss_platform::changes::Change::library(&shows.id)],
        "the library"
    );
    assert!(rx.try_recv().is_err(), "one change for every row");
    env.store
        .ensure_guide_episodes(&series.id, &guide, true)
        .await
        .expect("rows");
    assert!(rx.try_recv().is_err(), "no new row, no change");
}

/// Fetches `target` and returns its ETag, checking the caching headers.
async fn etag_of(env: &Env, user: &str, target: &str) -> String {
    let reply = if user.is_empty() {
        env.get(target).await
    } else {
        env.get_as(user, target).await
    };
    assert_eq!(reply.status, 200, "{target} = {}", reply.status);
    assert_eq!(
        reply.header(http::header::CACHE_CONTROL),
        "private, no-cache",
        "{target}"
    );
    let etag = reply.header(http::header::ETAG);
    assert!(!etag.is_empty(), "{target} has no ETag");
    etag
}

/// Fetches `target` as `user` with `If-None-Match: etag`.
async fn conditional(env: &Env, user: &str, target: &str, etag: &str) -> Reply {
    let mut builder = http::Request::builder()
        .method(Method::GET)
        .uri(target)
        .header(http::header::IF_NONE_MATCH, etag);
    // The Go tests sent no header for the anonymous case; the harness needs a
    // signed-in user for the route gate, and `""` means the shared one.
    builder = builder.header("X-User", if user.is_empty() { "harness" } else { user });
    let request = builder.body(axum::body::Body::empty()).expect("request");
    let response = env.router.clone().oneshot(request).await.expect("response");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    Reply {
        status,
        headers,
        body,
    }
}

// --- one connection per request (handoff O34) ---------------------------

/// The three titles routes: the stamps their ETag needs and the page itself are
/// one connection and three statements (P2, P3).
#[tokio::test]
async fn a_titles_page_holds_one_connection() {
    let env = env().await;
    let (films, _, _) = seed_titles(&env).await;

    let before = env.db.db().acquires();
    let reply = env.get("/api/v1/titles?limit=50").await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        env.db.db().acquires() - before,
        1,
        "the all-titles page: one connection"
    );

    let before = env.db.db().acquires();
    let reply = env
        .get(&format!("/api/v1/libraries/{}/titles?limit=50", films.id))
        .await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(
        env.db.db().acquires() - before,
        1,
        "a library's titles page: one connection"
    );

    let before = env.db.db().acquires();
    let reply = env.get("/api/v1/rows/just_added?limit=50").await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(env.db.db().acquires() - before, 1, "a row: one connection");
}

#[tokio::test]
async fn deleting_a_title_changes_the_row_etag() {
    let env = env().await;
    let (_, shows) = seed_rows(&env).await;
    let extra = playable_series(&env.store, &shows, "Echo").await;

    let target = "/api/v1/rows/just_added";
    let before = env.get(target).await;
    assert_eq!(before.status, 200, "{}", before.text());
    assert!(before.titles().contains(&"Echo".to_string()));
    let old = before.header(http::header::ETAG);

    env.store
        .delete_series(&extra.id, &[], "admin")
        .await
        .expect("delete series");

    let after = conditional(&env, "", target, &old).await;
    assert_eq!(after.status, 200, "a stale ETag must not answer 304");
    let fresh = after.header(http::header::ETAG);
    assert_ne!(fresh, old, "the ETag did not change after a delete");
    assert!(!after.titles().contains(&"Echo".to_string()));

    let same = conditional(&env, "", target, &fresh).await;
    assert_eq!(same.status, 304, "an unchanged list answers 304");
}

/// Stores two credits on `movie_id`: "Has Photo" (with a stored photo file)
/// and "No Photo". Returns the first person's id.
async fn credits_with_photo(env: &Env, movie_id: &str, photo: &[u8]) -> String {
    let credit = |id: &str, name: &str, order: i64| Credit {
        provider: "tmdb".to_string(),
        provider_id: id.to_string(),
        credit_id: format!("c{id}"),
        name: name.to_string(),
        profile_url: format!("https://img.example/w185/{id}.jpg"),
        kind: "cast".to_string(),
        order: Some(order),
        ..Credit::default()
    };
    let people = env
        .store
        .replace_credits(
            OWNER_MOVIE,
            movie_id,
            "tmdb",
            &[credit("1", "Has Photo", 0), credit("2", "No Photo", 1)],
        )
        .await
        .expect("credits");
    let person = people[0].person_id.clone();
    let rel = format!("images/{person}/profile.jpg");
    env.write_file(&rel, photo);
    insert_image(&env.db, OWNER_PERSON, &person, IMAGE_PROFILE, &rel).await;
    person
}

#[tokio::test]
async fn person_photo_route() {
    let env = env_with(Some(Arc::new(FixedAccess::default()))).await;
    let library = films(&env.store).await;
    let movie = super::movie(&env.store, &library, "Cast", 0).await;
    let original = jpeg(400, 600);
    let person = credits_with_photo(&env, &movie.id, &original).await;
    let route = format!("/images/people/{person}/profile");

    let reply = env.call(Method::GET, &route, None, false, None).await;
    assert_eq!(
        (reply.status, reply.error_code().as_str()),
        (401, "unauthenticated")
    );
    // A user who sees no library still sees the photo: it is provider data.
    let reply = env.get_as("stranger", &route).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.body, original);
    assert_eq!(reply.header(http::header::CONTENT_TYPE), "image/jpeg");
    assert_eq!(
        reply.header(http::header::CACHE_CONTROL),
        "private, max-age=3600"
    );
    let reply = env.get_as("stranger", &format!("{route}?w=320")).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(size_of(&reply), (320, 480));
    let reply = env.get_as("stranger", &format!("{route}?w=x")).await;
    assert_eq!(reply.status, 400, "{}", reply.text());

    let stored = env
        .store
        .list_credits(OWNER_MOVIE, &movie.id, "cast", 10)
        .await
        .expect("credits");
    let without = &stored[1].person_id;
    let reply = env
        .get_as("stranger", &format!("/images/people/{without}/profile"))
        .await;
    assert_eq!(reply.status, 404, "{}", reply.text());
    let reply = env
        .get_as("stranger", "/images/people/nobody/profile")
        .await;
    assert_eq!(reply.status, 404, "{}", reply.text());
}

/// `looked_up` (Home) leaves out an unmatched title until its first lookup has
/// ended; a library with automatic lookup off never waits. A recorded lookup
/// moves the library's stamp, so Home's copy is refetched.
#[tokio::test]
async fn looked_up_waits_for_the_first_lookup() {
    let env = env().await;
    let films = films(&env.store).await;
    let shows = shows(&env.store).await;
    let manual = library_named(&env.store, "Home videos", KIND_MOVIES).await;
    env.store
        .update_library(
            &manual.id,
            &LibraryPatch {
                auto_metadata: Some(false),
                ..LibraryPatch::default()
            },
        )
        .await
        .expect("auto metadata off");
    let add = |library: Library, title: &'static str| {
        let store = Arc::clone(&env.store);
        async move {
            let movie = super::movie(&store, &library, title, 0).await;
            super::file(&store, &library, &movie, &format!("{title}.mkv")).await;
            movie
        }
    };
    let matched = add(films.clone(), "Matched").await;
    set_movie_fields(&env.db, &matched.id, "", None, &[], true).await;
    add(films.clone(), "Waiting").await;
    let tried = add(films.clone(), "Tried").await;
    env.store
        .mark_match_tried(OWNER_MOVIE, &tried.id)
        .await
        .expect("mark tried");
    playable_series(&env.store, &shows, "Waiting show").await;
    add(manual.clone(), "Never looked up").await;

    let sorted = |mut names: Vec<String>| {
        names.sort();
        names
    };
    let all = env.get("/api/v1/rows/just_added").await;
    assert_eq!(all.status, 200, "{}", all.text());
    assert_eq!(
        all.titles().len(),
        5,
        "without looked_up: {:?}",
        all.titles()
    );

    let row = "/api/v1/rows/just_added?looked_up=true";
    let home = env.get(row).await;
    assert_eq!(home.status, 200, "{}", home.text());
    assert_eq!(
        sorted(home.titles()),
        ["Matched", "Never looked up", "Tried"]
    );
    let library = env
        .get(&format!(
            "/api/v1/libraries/{}/titles?looked_up=true",
            films.id
        ))
        .await;
    assert_eq!(library.status, 200, "{}", library.text());
    assert_eq!(sorted(library.titles()), ["Matched", "Tried"]);

    // The waiting show's lookup ends without a match: Home lists it, and the
    // row's old ETag no longer answers 304.
    let old = home.header(http::header::ETAG);
    let show = env
        .store
        .find_series(&shows.id, "Waiting show", 0)
        .await
        .expect("series");
    env.store
        .mark_match_tried(OWNER_SERIES, &show.id)
        .await
        .expect("mark tried");
    let after = conditional(&env, "", row, &old).await;
    assert_eq!(after.status, 200, "a stale ETag must not answer 304");
    assert!(after.titles().contains(&"Waiting show".to_string()));

    // Only the first lookup counts: a second leaves the stamp alone.
    let fresh = after.header(http::header::ETAG);
    env.store
        .mark_match_tried(OWNER_SERIES, &show.id)
        .await
        .expect("mark again");
    assert_eq!(conditional(&env, "", row, &fresh).await.status, 304);

    let bad = env.get("/api/v1/rows/just_added?looked_up=yes").await;
    assert_eq!(bad.status, 400, "{}", bad.text());
}

#[tokio::test]
async fn an_item_is_found_by_its_id_alone() {
    let access = FixedAccess::default();
    let env = env_with(Some(Arc::new(access.clone()))).await;
    let films = films(&env.store).await;
    let shows = shows(&env.store).await;
    let film = movie(&env.store, &films, "Heat", 1995).await;
    let show = series(&env.store, &shows, "Dark", 2017).await;
    let season = season(&env.store, &show, 1).await;
    let pilot = episode(&env.store, &season, 1, "Secrets").await;
    access
        .0
        .lock()
        .expect("access lock")
        .insert("u1".to_string(), vec![films.id.clone(), shows.id.clone()]);
    let items = [
        ("movie", "movies", &film.id),
        ("series", "series", &show.id),
        ("episode", "episodes", &pilot.id),
    ];
    for (kind, route, id) in items {
        let reply = env.get_as("u1", &format!("/api/v1/items/{id}")).await;
        assert_eq!(reply.status, 200, "{kind}");
        let own = env.get_as("u1", &format!("/api/v1/{route}/{id}")).await;
        assert_eq!(
            reply.json(),
            serde_json::json!({"kind": kind, kind: own.json()})
        );
    }
    // An item the caller may not see answers as one that does not exist.
    for id in [&film.id, &show.id, &pilot.id, &season.id, "nope"] {
        let reply = env.get_as("u2", &format!("/api/v1/items/{id}")).await;
        assert_eq!(reply.status, 404, "{id}");
        let text = reply.json().to_string().replace(id, "ID");
        let nope = env.get_as("u2", "/api/v1/items/nope").await;
        assert_eq!(text, nope.json().to_string().replace("nope", "ID"));
    }
}

/// Each count is the total of the list that the genre filters, with and
/// without requested titles, and a library the user may not see is not found.
#[tokio::test]
async fn library_genres_count_what_the_genre_filter_lists() {
    let access = FixedAccess::default();
    let env = env_with(Some(Arc::new(access.clone()))).await;
    let films = films(&env.store).await;
    let other = library_named(&env.store, "Other films", KIND_MOVIES).await;
    let empty = shows(&env.store).await;
    access.0.lock().expect("access lock").insert(
        "harness".to_string(),
        vec![films.id.clone(), other.id.clone(), empty.id.clone()],
    );
    for (library, title, genres, file) in [
        (&films, "One", &["Drama", "Sci-Fi & Fantasy"][..], true),
        (&films, "Two", &["Drama", "Drama"][..], true),
        (&films, "None", &[][..], true),
        (&films, "Gone", &["Horror"][..], false),
        (&films, "Coming", &["Drama", "Comedy"][..], false),
        (&other, "Elsewhere", &["Western"][..], true),
    ] {
        let movie = super::movie(&env.store, library, title, 0).await;
        set_movie_fields(&env.db, &movie.id, "", None, genres, true).await;
        if file {
            super::file(&env.store, library, &movie, &format!("{title}.mkv")).await;
        }
        if title == "Coming" {
            env.db
                .query("UPDATE movies SET monitored = TRUE WHERE id = ?")
                .bind(movie.id)
                .execute(env.db.db())
                .await
                .expect("monitored");
        }
    }

    let path = format!("/api/v1/libraries/{}/genres", films.id);
    for (query, want) in [
        ("", vec![("Drama", 2), ("Sci-Fi & Fantasy", 1)]),
        (
            "requested=true",
            vec![("Comedy", 1), ("Drama", 3), ("Sci-Fi & Fantasy", 1)],
        ),
    ] {
        let reply = env.get(&format!("{path}?{query}")).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        let items: Vec<_> = want
            .iter()
            .map(|(name, count)| serde_json::json!({"name": name, "count": count}))
            .collect();
        assert_eq!(reply.json(), serde_json::json!({"items": items}), "{query}");
        for (name, count) in want {
            let genre =
                percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC);
            let list = format!(
                "/api/v1/titles?library_id={}&genre={genre}&{query}",
                films.id
            );
            let listed = env.get(&list).await;
            assert_eq!(listed.titles().len(), count, "{name} {query}");
        }
    }

    let reply = env
        .get(&format!("/api/v1/libraries/{}/genres", empty.id))
        .await;
    assert_eq!(reply.json(), serde_json::json!({"items": []}));
    assert_eq!(env.get_as("stranger", &path).await.status, 404);
    let unknown = env.get("/api/v1/libraries/nope/genres").await;
    assert_eq!(unknown.status, 404);
}

/// The number a library shows is how many titles its own page lists: those with
/// a live file and the monitored ones, of films and of series.
#[tokio::test]
async fn a_library_counts_the_titles_that_its_page_lists() {
    let env = env().await;
    let films = films(&env.store).await;
    let shows = shows(&env.store).await;
    // (title, has a file, the file was removed, monitored)
    let titles = [
        ("Owned", true, false, false),
        ("Owned and monitored", true, false, true),
        ("Coming", false, false, true),
        ("Neither", false, false, false),
        ("File gone", true, true, false),
        ("File gone, monitored", true, true, true),
    ];
    for (title, file, removed, monitored) in titles {
        let path = format!("{title}/{title}.mkv");
        let movie = super::movie(&env.store, &films, title, 2000).await;
        let series = super::series(&env.store, &shows, title, 2000).await;
        let season = super::season(&env.store, &series, 1).await;
        let episode = super::episode(&env.store, &season, 1, "One").await;
        if file {
            let film = super::file(&env.store, &films, &movie, &path).await;
            let part = episode_file(&env.store, &shows, &episode, &path).await;
            for id in [&film.id, &part.id].into_iter().filter(|_| removed) {
                let gone = env.store.mark_file_removed(id, Timestamp(1)).await;
                gone.expect("removed");
            }
        }
        if monitored {
            for (table, id) in [("movies", &movie.id), ("series", &series.id)] {
                env.db
                    .query(&format!("UPDATE {table} SET monitored = TRUE WHERE id = ?"))
                    .bind(id.clone())
                    .execute(env.db.db())
                    .await
                    .expect("monitored");
            }
        }
    }

    for library in [&films, &shows] {
        let path = format!("/api/v1/libraries/{}/titles?limit=50", library.id);
        let mut listed = env.get(&path).await.titles();
        listed.sort();
        assert_eq!(
            listed,
            [
                "Coming",
                "File gone, monitored",
                "Owned",
                "Owned and monitored"
            ],
            "{}",
            library.kind
        );
        let counts = env.store.library_counts_for(&library.id).await;
        let counts = counts.expect("counts");
        let count = counts.movies + counts.series;
        assert_eq!(count, listed.len() as i64, "{}", library.kind);
    }
}

/// Each count is the total of the list that the year filters, the newest year
/// comes first, and a title without a year is not counted.
#[tokio::test]
async fn library_years_count_what_the_year_filter_lists() {
    let access = FixedAccess::default();
    let env = env_with(Some(Arc::new(access.clone()))).await;
    let films = films(&env.store).await;
    let other = library_named(&env.store, "Other films", KIND_MOVIES).await;
    let empty = shows(&env.store).await;
    access.0.lock().expect("access lock").insert(
        "harness".to_string(),
        vec![films.id.clone(), other.id.clone(), empty.id.clone()],
    );
    for (library, title, year, file) in [
        (&films, "One", 1999, true),
        (&films, "Two", 1999, true),
        (&films, "New", 2024, true),
        (&films, "No year", 0, true),
        (&films, "Gone", 1950, false),
        (&films, "Coming", 2027, false),
        (&other, "Elsewhere", 1931, true),
    ] {
        let movie = super::movie(&env.store, library, title, year).await;
        if file {
            super::file(&env.store, library, &movie, &format!("{title}.mkv")).await;
        }
        if title == "Coming" {
            env.db
                .query("UPDATE movies SET monitored = TRUE WHERE id = ?")
                .bind(movie.id)
                .execute(env.db.db())
                .await
                .expect("monitored");
        }
    }

    let path = format!("/api/v1/libraries/{}/years", films.id);
    for (query, want) in [
        ("", vec![(2024, 1), (1999, 2)]),
        ("requested=true", vec![(2027, 1), (2024, 1), (1999, 2)]),
    ] {
        let reply = env.get(&format!("{path}?{query}")).await;
        assert_eq!(reply.status, 200, "{}", reply.text());
        let items: Vec<_> = want
            .iter()
            .map(|(year, count)| serde_json::json!({"year": year, "count": count}))
            .collect();
        assert_eq!(reply.json(), serde_json::json!({"items": items}), "{query}");
        for (year, count) in want {
            let list = format!("/api/v1/titles?library_id={}&year={year}&{query}", films.id);
            assert_eq!(env.get(&list).await.titles().len(), count, "{year} {query}");
        }
    }

    let reply = env
        .get(&format!("/api/v1/libraries/{}/years", empty.id))
        .await;
    assert_eq!(reply.json(), serde_json::json!({"items": []}));
    assert_eq!(env.get_as("stranger", &path).await.status, 404);
}
