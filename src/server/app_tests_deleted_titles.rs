//! The admin delete routes cancel the `available` requests for what they
//! delete (backlog U19), through the app's wiring: the catalog tells the
//! request store, and the reason names the administrator.

use http::Method;
use serde_json::json;

use super::app_tests::{film_title, new_env, str_at, Env};
use moss_acquisition::requests::{state, RequestRecord, RequestStore};
use moss_catalog::testing as fixtures;
use moss_platform::timestamp::Timestamp;

impl Env {
    /// A library of `kind` over a fresh folder.
    async fn deletable_library(&self, kind: &str) -> moss_catalog::Library {
        let id = self.create_library("Media", kind).await;
        self.app.store.get_library(&id).await.expect("library")
    }

    /// A guide row `id` of `kind`, marked wanted as a request marks it.
    async fn guide_row(&self, id: &str, kind: &str) {
        self.app
            .store
            .db()
            .query(
                "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at, \
                 wanted) VALUES (?, ?, 'tmdb', '603', 'The Title', 0, TRUE)",
            )
            .bind(id)
            .bind(kind)
            .execute(self.app.store.db())
            .await
            .expect("guide row");
    }

    /// A file of `owner` at `rel`, written to disk and stored.
    async fn file_on_disk(
        &self,
        library: &moss_catalog::Library,
        owner_kind: &str,
        owner_id: &str,
        rel: &str,
    ) -> moss_catalog::VideoFile {
        let path = std::path::Path::new(&library.root_path).join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, b"video").expect("write");
        fixtures::file_of(&self.app.store, owner_kind, owner_id, library, rel, false).await
    }

    /// An `available` request of the admin.
    async fn available_request(
        &self,
        metadata_id: &str,
        kind: &str,
        library: &moss_catalog::Library,
        season: Option<u32>,
    ) -> RequestRecord {
        let r = RequestRecord {
            id: moss_catalog::new_id(),
            user_id: self.user_id("admin").await,
            metadata_id: metadata_id.into(),
            kind: kind.into(),
            library_id: library.id.clone(),
            profile_id: "p".into(),
            season,
            episodes: Vec::new(),
            state: state::AVAILABLE.into(),
            reason: None,
            grab_id: None,
            approved_by: None,
            searched_at: None,
            created_at: Timestamp(1),
            updated_at: Timestamp(1),
            options: Default::default(),
            job_id: None,
            retry_at: None,
            retry_count: 0,
        };
        RequestStore::new(self.app.store.db().clone())
            .insert(&r)
            .await
            .expect("request");
        r
    }

    /// The state and reason of request `id`, as the API answers.
    async fn request_state(&self, id: &str) -> (String, String) {
        let (status, body, _) = self
            .call(Method::GET, &format!("/api/v1/requests/{id}"), None)
            .await;
        assert_eq!(status, 200, "{body}");
        (
            body["state"].as_str().unwrap_or_default().to_string(),
            body["reason"].as_str().unwrap_or_default().to_string(),
        )
    }
}

/// `what` deleted by the signed-in admin today.
fn by_admin(what: &str) -> String {
    let today = Timestamp::now().rfc3339();
    format!("{what} by admin on {}", &today[..10])
}

#[tokio::test]
async fn the_film_delete_route_cancels_the_films_available_request() {
    let env = new_env().await;
    let films = env.deletable_library("movies").await;
    env.guide_row("tm-film", "movie").await;
    let movie = fixtures::movie(&env.app.store, &films, "The Title", 2021).await;
    env.app
        .store
        .db()
        .query("UPDATE movies SET metadata_id = 'tm-film' WHERE id = ?")
        .bind(movie.id.as_str())
        .execute(env.app.store.db())
        .await
        .expect("link");
    env.file_on_disk(&films, "movie", &movie.id, "The Title (2021)/The Title.mkv")
        .await;
    let request = env
        .available_request("tm-film", "movie", &films, None)
        .await;

    let (status, body, _) = env
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/movies/{}?delete_files=true", movie.id),
            None,
        )
        .await;
    assert_eq!(status, 204, "{body}");

    assert_eq!(
        env.request_state(&request.id).await,
        (
            state::CANCELLED.to_string(),
            by_admin("the film was deleted from the library")
        )
    );
}

/// What search and the film's details say of the guide row `metadata_id`:
/// whether the search hit is held by no library, and the library items.
async fn found(env: &Env, metadata_id: &str) -> (bool, Vec<String>) {
    let (status, body, _) = env
        .call(
            Method::GET,
            "/api/v1/search?q=Asked%20Film&kind=movie",
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let hits = body["items"].as_array().expect("items");
    assert_eq!(hits.len(), 1, "{body}");
    let discovery = hits[0]["discovery"].as_bool().unwrap_or(false);
    let (status, body, _) = env
        .call(
            Method::GET,
            &format!("/api/v1/metadata/{metadata_id}"),
            None,
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let held = body["library_items"]
        .as_array()
        .expect("library_items")
        .iter()
        .map(|item| str_at(item, &["id"]).to_string())
        .collect();
    (discovery, held)
}

/// A film that was requested, came, and was deleted with its files is like
/// one never asked for: search and its details say no library holds it, no
/// scan exclusion is left to keep a new download out, and a new request is
/// taken.
#[tokio::test]
async fn a_film_deleted_with_its_files_can_be_found_and_requested_again() {
    let env = new_env().await;
    let films = env.deletable_library("movies").await;
    let meta = film_title(&env, "603").await;
    let ask = || async {
        let (status, body, _) = env
            .call(
                Method::POST,
                "/api/v1/requests",
                Some(json!({ "metadata_id": meta, "library_id": films.id, "search": false })),
            )
            .await;
        assert_eq!(status, 201, "{body}");
        assert_eq!(body["state"], state::WANTED, "{body}");
        (
            str_at(&body, &["id"]).to_string(),
            str_at(&body, &["title_id"]).to_string(),
        )
    };
    let (first, movie) = ask().await;
    let rel = "Asked Film/Asked Film.mkv";
    env.file_on_disk(&films, "movie", &movie, rel).await;
    env.app
        .store
        .db()
        .query("UPDATE requests SET state = 'available' WHERE id = ?")
        .bind(first.as_str())
        .execute(env.app.store.db())
        .await
        .expect("available");
    assert_eq!(found(&env, &meta).await, (false, vec![movie.clone()]));

    let (status, body, _) = env
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/movies/{movie}?delete_files=true&exclude=false"),
            None,
        )
        .await;
    assert_eq!(status, 204, "{body}");
    assert!(!std::path::Path::new(&films.root_path).join(rel).exists());
    assert_eq!(found(&env, &meta).await, (true, Vec::new()));
    assert_eq!(env.request_state(&first).await.0, state::CANCELLED);
    let excluded = env.app.store.scan_exclusions(&films.id).await;
    assert_eq!(excluded.expect("exclusions"), Vec::<String>::new());

    let (second, again) = ask().await;
    assert_ne!(second, first);
    assert_ne!(again, movie);
}

/// A film that came from a scan and was never requested loses its guide row
/// when it is deleted. The search that found it online before finds it again,
/// with one more question to the provider, and a request for it is taken.
#[tokio::test]
async fn a_scanned_film_deleted_from_the_library_is_found_online_again() {
    let (base, searches) = super::app_tests_online::tmdb_stub().await;
    let env = super::app_tests::new_env_with(|cfg| {
        cfg.tmdb_api_key = moss_platform::secrets::Secret::new("stub-key");
        cfg.tmdb_base_url = base;
    })
    .await;
    let films = env.deletable_library("movies").await;
    film_title(&env, "603").await; // for the quality profile
    let film = || async {
        let (status, body, _) = env
            .call(Method::GET, "/api/v1/search/online?q=film", None)
            .await;
        assert_eq!(status, 200, "{body}");
        let hit = body["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|hit| hit["title"] == "A Film")
            .unwrap_or_else(|| panic!("A Film is missing: {body}"))
            .clone();
        (hit, searches.load(std::sync::atomic::Ordering::Relaxed))
    };
    let (hit, asked) = film().await;
    assert_eq!(asked, 1);
    let movie = fixtures::movie(&env.app.store, &films, "A Film", 2020).await;
    env.app
        .store
        .link_metadata("movie", &movie.id, str_at(&hit, &["id"]), &[])
        .await
        .expect("link");
    env.app
        .store
        .set_match_status(&movie.id, moss_catalog::MATCH_MANUAL)
        .await
        .expect("match status");
    env.file_on_disk(&films, "movie", &movie.id, "A Film (2020)/A Film.mkv")
        .await;
    let (hit, asked) = film().await;
    assert_eq!((str_at(&hit, &["id"]), asked), (movie.id.as_str(), 1));

    let (status, body, _) = env
        .call(
            Method::DELETE,
            &format!("/api/v1/admin/movies/{}?delete_files=true", movie.id),
            None,
        )
        .await;
    assert_eq!(status, 204, "{body}");

    let (hit, asked) = film().await;
    assert_eq!((&hit["discovery"], asked), (&json!(true), 2), "{hit}");
    assert_eq!(film().await, (hit.clone(), 2), "a repeat asks nobody");
    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/requests",
            Some(json!({ "metadata_id": hit["id"], "library_id": films.id, "search": false })),
        )
        .await;
    assert_eq!(status, 201, "{body}");
}

#[tokio::test]
async fn the_file_delete_route_names_the_deleted_episodes() {
    let env = new_env().await;
    let shows = env.deletable_library("shows").await;
    env.guide_row("tm-show", "series").await;
    let series = fixtures::series(&env.app.store, &shows, "The Title", 2020).await;
    env.app
        .store
        .db()
        .query("UPDATE series SET metadata_id = 'tm-show' WHERE id = ?")
        .bind(series.id.as_str())
        .execute(env.app.store.db())
        .await
        .expect("link");
    let season = fixtures::season(&env.app.store, &series, 1).await;
    let mut files = Vec::new();
    for number in 1..=3 {
        let episode = fixtures::episode(&env.app.store, &season, number, "E").await;
        let rel = format!("The Title/Season 01/The Title - S01E0{number}.mkv");
        files.push(env.file_on_disk(&shows, "episode", &episode.id, &rel).await);
    }
    let request = env
        .available_request("tm-show", "episode", &shows, Some(1))
        .await;

    let (status, body, _) = env
        .call(
            Method::POST,
            "/api/v1/admin/files/delete",
            Some(json!({ "ids": [files[1].id, files[2].id] })),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["deleted"].as_array().map(Vec::len), Some(2), "{body}");

    assert_eq!(
        env.request_state(&request.id).await,
        (
            state::CANCELLED.to_string(),
            by_admin("E2\u{2013}E3 were deleted from the library")
        )
    );
}
