//! Contract tests of browsing, over a fixed catalog: two libraries Alice
//! may see (films and shows) and one she may not.

use axum::body::Body;
use http::{header, Method, StatusCode};
use moss_catalog::testing::{
    episode, file_of, insert_external_id, insert_image, library_named, movie, season, series,
};
use moss_catalog::{
    Library, Movie, Series, VideoFile, IMAGE_BACKDROP, IMAGE_POSTER, IMAGE_STILL, KIND_MOVIES,
    KIND_SHOWS, OWNER_EPISODE, OWNER_MOVIE, OWNER_SERIES,
};
use moss_platform::timestamp::Timestamp;
use moss_playback::progress::Entry;
use serde_json::{json, Value};

use crate::tests::{request, Answer, Harness};

/// The probe of Dune's file: HEVC HDR10, two audio tracks, a text and an
/// image subtitle.
pub(crate) const DUNE_PROBE: &str = r#"{
  "container": "matroska", "size_bytes": 100, "duration_ms": 7200000, "bitrate_bps": 20000000,
  "tracks": [
    {"index": 0, "number": 1, "type": "video", "codec": "hvc1.2.4.L150.B0", "codec_name": "hevc",
     "default": true, "video": {"width": 3840, "height": 2160, "frame_rate": 23.976, "hdr": "hdr10"}},
    {"index": 1, "number": 1, "type": "audio", "codec": "ec-3", "codec_name": "eac3",
     "language": "eng", "default": false, "audio": {"channels": 6, "sample_rate": 48000, "layout": "5.1"}},
    {"index": 2, "number": 2, "type": "audio", "codec": "mp4a.40.2", "codec_name": "aac",
     "language": "eng", "default": true, "audio": {"channels": 2, "sample_rate": 48000, "layout": "stereo"}},
    {"index": 3, "number": 1, "type": "subtitle", "codec": "", "codec_name": "subrip",
     "language": "eng", "default": false, "forced": true},
    {"index": 4, "number": 2, "type": "subtitle", "codec": "", "codec_name": "hdmv_pgs_subtitle",
     "language": "ger", "default": false}
  ]
}"#;

const POSTER_BYTES: &[u8] = b"\xff\xd8\xff\xe0 a poster";

struct Fixture {
    h: Harness,
    token: String,
    alice: String,
    films: Library,
    shows: Library,
    secret: Library,
    dune: Movie,
    alien: Movie,
    hidden: Movie,
    dark: Series,
    season_one: String,
    episodes: Vec<String>,
    dune_file: VideoFile,
    poster: String,
    backdrop: String,
    hidden_poster: String,
}

async fn probed(h: &Harness, kind: &str, owner: &str, library: &Library, rel: &str) -> VideoFile {
    let file = file_of(&h.store, kind, owner, library, rel, true).await;
    h.db.query("UPDATE video_files SET duration_ms = ?, container = ? WHERE id = ?")
        .bind(2_700_000_i64)
        .bind("matroska")
        .bind(file.id.clone())
        .execute(h.db.db())
        .await
        .expect("probe");
    file
}

async fn fixture() -> Fixture {
    let h = Harness::new(None).await;
    let alice = h.user("alice", false).await;
    h.user("root", true).await;
    let films = library_named(&h.store, "Films", KIND_MOVIES).await;
    let shows = library_named(&h.store, "Shows", KIND_SHOWS).await;
    let secret = library_named(&h.store, "Secret", KIND_MOVIES).await;
    h.grants.set(&alice.id, &[&films.id, &shows.id]);

    let dune = movie(&h.store, &films, "Dune", 2021).await;
    let alien = movie(&h.store, &films, "Alien", 1979).await;
    let hidden = movie(&h.store, &secret, "Hidden", 2000).await;
    insert_external_id(&h.db, OWNER_MOVIE, &dune.id, "tmdb", "438631").await;
    insert_external_id(&h.db, OWNER_MOVIE, &dune.id, "imdb", "tt1160419").await;

    let dune_file = file_of(
        &h.store,
        OWNER_MOVIE,
        &dune.id,
        &films,
        "Dune (2021).mkv",
        true,
    )
    .await;
    h.db.query("UPDATE video_files SET duration_ms = ?, container = ? WHERE id = ?")
        .bind(7_200_000_i64)
        .bind("matroska")
        .bind(dune_file.id.clone())
        .execute(h.db.db())
        .await
        .expect("probe");
    h.db.query("INSERT INTO video_file_media (file_id, media_info) VALUES (?, ?)")
        .bind(dune_file.id.clone())
        .bind(DUNE_PROBE)
        .execute(h.db.db())
        .await
        .expect("media info");
    probed(&h, OWNER_MOVIE, &alien.id, &films, "Alien.mkv").await;
    probed(&h, OWNER_MOVIE, &hidden.id, &secret, "Hidden.mkv").await;

    std::fs::create_dir_all(h.data_dir.path().join("art")).expect("art dir");
    std::fs::write(h.data_dir.path().join("art/dune.jpg"), POSTER_BYTES).expect("poster");
    std::fs::write(h.data_dir.path().join("art/dune-b.jpg"), b"backdrop").expect("backdrop");
    std::fs::write(h.data_dir.path().join("art/hidden.jpg"), b"hidden").expect("hidden");
    let poster = insert_image(&h.db, OWNER_MOVIE, &dune.id, IMAGE_POSTER, "art/dune.jpg").await;
    let backdrop = insert_image(
        &h.db,
        OWNER_MOVIE,
        &dune.id,
        IMAGE_BACKDROP,
        "art/dune-b.jpg",
    )
    .await;
    let hidden_poster = insert_image(
        &h.db,
        OWNER_MOVIE,
        &hidden.id,
        IMAGE_POSTER,
        "art/hidden.jpg",
    )
    .await;

    let dark = series(&h.store, &shows, "Dark", 2017).await;
    let one = season(&h.store, &dark, 1).await;
    let two = season(&h.store, &dark, 2).await;
    let mut episodes = Vec::new();
    for (season, number) in [(&one, 1), (&one, 2), (&one, 3), (&two, 1)] {
        let e = episode(&h.store, season, number, &format!("Episode {number}")).await;
        probed(&h, OWNER_EPISODE, &e.id, &shows, &format!("{}.mkv", e.id)).await;
        episodes.push(e.id);
    }
    std::fs::write(h.data_dir.path().join("art/still.jpg"), b"still").expect("still");
    insert_image(
        &h.db,
        OWNER_EPISODE,
        &episodes[0],
        IMAGE_STILL,
        "art/still.jpg",
    )
    .await;
    insert_image(&h.db, OWNER_SERIES, &dark.id, IMAGE_POSTER, "art/dune.jpg").await;

    let token = h.token("alice").await;
    Fixture {
        h,
        token,
        alice: alice.id,
        films,
        shows,
        secret,
        dune,
        alien,
        hidden,
        dark,
        season_one: one.id,
        episodes,
        dune_file,
        poster,
        backdrop,
        hidden_poster,
    }
}

impl Fixture {
    async fn get(&self, path: &str) -> Answer {
        self.h
            .send(
                request(Method::GET, path)
                    .header("X-Emby-Token", &self.token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
    }

    async fn ok(&self, path: &str) -> Value {
        let answer = self.get(path).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.body);
        answer.json()
    }

    async fn save(&self, kind: &str, id: &str, position_ms: i64, watched: bool) {
        self.h
            .context
            .media
            .progress
            .store()
            .upsert(Entry {
                user_id: self.alice.clone(),
                owner_kind: kind.to_string(),
                owner_id: id.to_string(),
                video_file_id: String::new(),
                position_ms,
                duration_ms: 7_200_000,
                watched,
                replay: false,
                updated_at: Timestamp::ZERO,
            })
            .await
            .expect("progress");
    }
}

fn dashless(id: &str) -> String {
    id.replace('-', "")
}

fn names(list: &Value) -> Vec<String> {
    list["Items"]
        .as_array()
        .unwrap_or_else(|| panic!("no Items: {list}"))
        .iter()
        .map(|i| i["Name"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test]
async fn ids_come_in_both_forms_and_go_out_in_theirs() {
    let f = fixture().await;
    for id in [
        f.dune.id.clone(),
        dashless(&f.dune.id),
        f.dune.id.to_uppercase(),
    ] {
        let item = f.ok(&format!("/Items/{id}")).await;
        assert_eq!(item["Id"], json!(f.dune.id), "{id}");
        assert_eq!(item["Type"], json!("Movie"));
        let source = &item["MediaSources"][0];
        assert_eq!(source["Id"], json!(dashless(&f.dune_file.id)));
        assert!(!source["Id"].as_str().unwrap().contains('-'));
    }
    // A media source id names the movie of the file.
    for id in [dashless(&f.dune_file.id), f.dune_file.id.clone()] {
        let item = f.ok(&format!("/Items/{id}")).await;
        assert_eq!(item["Id"], json!(f.dune.id));
    }
    // A season, by either form, with its series.
    let season = f.ok(&format!("/Items/{}", dashless(&f.season_one))).await;
    assert_eq!(season["Id"], json!(f.season_one));
    assert_eq!(season["Type"], json!("Season"));
    assert_eq!(season["SeriesId"], json!(f.dark.id));
    assert_eq!(season["IndexNumber"], json!(1));
    assert_eq!(season["ChildCount"], json!(3));
    // The user path takes the user id with or without dashes.
    let path = format!("/Users/{}/Items/{}", f.alice, dashless(&f.dune.id));
    assert_eq!(f.ok(&path).await["Id"], json!(f.dune.id));
    let other = f
        .get(&format!("/Users/{}/Items/{}", "0".repeat(32), f.dune.id))
        .await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn list_rows_carry_tags_and_empty_lists() {
    let f = fixture().await;
    let list = f
        .ok(&format!("/Items?ParentId={}&SortBy=SortName", f.films.id))
        .await;
    assert_eq!(names(&list), ["Alien", "Dune"]);
    assert_eq!(list["TotalRecordCount"], json!(2));
    let alien = &list["Items"][0];
    assert_eq!(alien["ImageTags"], json!({}));
    assert_eq!(alien["BackdropImageTags"], json!([]));
    assert_eq!(alien["Genres"], json!([]));
    assert_eq!(alien["IsFolder"], json!(false));
    assert_eq!(alien["MediaType"], json!("Video"));
    assert_eq!(alien["PlayAccess"], json!("Full"));
    assert_eq!(alien["ParentId"], json!(f.films.id));
    assert_eq!(alien["UserData"]["Played"], json!(false));
    assert_eq!(alien["UserData"]["IsFavorite"], json!(false));
    assert!(alien["UserData"].get("PlayedPercentage").is_none());
    let dune = &list["Items"][1];
    assert_eq!(dune["ImageTags"]["Primary"], json!(f.poster));
    assert_eq!(dune["BackdropImageTags"], json!([f.backdrop]));
    // Detail fields only when asked.
    assert!(dune.get("ProviderIds").is_none());
    assert!(dune.get("MediaSources").is_none());
    let asked = f
        .ok(&format!(
            "/Items?ParentId={}&Fields=ProviderIds,MediaSources,Overview",
            f.films.id
        ))
        .await;
    let dune = asked["Items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["Name"] == json!("Dune"))
        .expect("dune");
    assert_eq!(
        dune["ProviderIds"],
        json!({"Tmdb": "438631", "Imdb": "tt1160419"})
    );
    assert_eq!(dune["MediaSources"][0]["Protocol"], json!("File"));
    assert!(dune["Overview"].is_string());
}

#[tokio::test]
async fn library_grants_apply_to_lists_details_and_images() {
    let f = fixture().await;
    let views = f.ok("/UserViews").await;
    assert_eq!(names(&views), ["Films", "Shows"]);
    let all = f
        .ok("/Items?Recursive=true&IncludeItemTypes=Movie&SortBy=SortName")
        .await;
    assert_eq!(names(&all), ["Alien", "Dune"]);
    for path in [
        format!("/Items/{}", f.hidden.id),
        format!("/Items/{}", f.secret.id),
        format!("/Items?ParentId={}", f.secret.id),
        format!("/Items/{}/Images/Primary", f.hidden.id),
        format!("/Items/{}/Images", f.hidden.id),
        format!("/UserItems/{}/UserData", f.hidden.id),
    ] {
        assert_eq!(f.get(&path).await.status, StatusCode::NOT_FOUND, "{path}");
    }
    let search = f.ok("/Items?Recursive=true&SearchTerm=hidden").await;
    assert_eq!(search["TotalRecordCount"], json!(0));
    // An administrator sees every library.
    let root = f.h.token("root").await;
    let answer =
        f.h.send(
            request(Method::GET, &format!("/Items/{}", f.hidden.id))
                .header("X-Emby-Token", root)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(answer.status, StatusCode::OK);
    // No session sees nothing.
    assert_eq!(
        f.h.get(&format!("/Items/{}", f.dune.id)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn episodes_without_a_limit_are_the_whole_series() {
    let f = fixture().await;
    let all = f.ok(&format!("/Shows/{}/Episodes", f.dark.id)).await;
    assert_eq!(all["TotalRecordCount"], json!(4));
    assert_eq!(all["Items"].as_array().unwrap().len(), 4);
    let first = &all["Items"][0];
    assert_eq!(first["Type"], json!("Episode"));
    assert_eq!(first["SeriesId"], json!(f.dark.id));
    assert_eq!(first["SeriesName"], json!("Dark"));
    assert_eq!(first["SeasonId"], json!(f.season_one));
    assert_eq!(first["ParentIndexNumber"], json!(1));
    assert_eq!(first["IndexNumber"], json!(1));
    assert!(first["SeriesPrimaryImageTag"].is_string());
    assert!(first["ImageTags"]["Primary"].is_string());
    assert_eq!(all["Items"][3]["ParentIndexNumber"], json!(2));

    let count = f
        .ok(&format!("/Shows/{}/Episodes?Limit=0", f.dark.id))
        .await;
    assert_eq!(count["Items"], json!([]));
    assert_eq!(count["TotalRecordCount"], json!(4));

    let window = f
        .ok(&format!(
            "/Shows/{}/Episodes?StartIndex=1&Limit=2",
            f.dark.id
        ))
        .await;
    assert_eq!(window["StartIndex"], json!(1));
    assert_eq!(window["TotalRecordCount"], json!(4));
    assert_eq!(window["Items"][0]["Id"], json!(f.episodes[1]));
    assert_eq!(window["Items"].as_array().unwrap().len(), 2);

    let season = f
        .ok(&format!(
            "/Shows/{}/Episodes?SeasonId={}",
            dashless(&f.dark.id),
            dashless(&f.season_one)
        ))
        .await;
    assert_eq!(season["TotalRecordCount"], json!(3));
    let by_number = f
        .ok(&format!("/Shows/{}/Episodes?Season=2", f.dark.id))
        .await;
    assert_eq!(by_number["TotalRecordCount"], json!(1));

    let seasons = f.ok(&format!("/Shows/{}/Seasons", f.dark.id)).await;
    assert_eq!(names(&seasons), ["Season 1", "Season 2"]);
    assert_eq!(seasons["Items"][0]["ChildCount"], json!(3));
    // The same through /Items.
    let children = f.ok(&format!("/Items?ParentId={}", f.dark.id)).await;
    assert_eq!(children["TotalRecordCount"], json!(2));
    let in_season = f.ok(&format!("/Items?ParentId={}", f.season_one)).await;
    assert_eq!(in_season["TotalRecordCount"], json!(3));
}

#[tokio::test]
async fn titles_page_by_start_index_and_count_with_limit_zero() {
    let f = fixture().await;
    let base = format!("/Items?ParentId={}&SortBy=SortName", f.films.id);
    let count = f.ok(&format!("{base}&Limit=0")).await;
    assert_eq!(count["Items"], json!([]));
    assert_eq!(count["TotalRecordCount"], json!(2));
    let second = f.ok(&format!("{base}&StartIndex=1&Limit=1")).await;
    assert_eq!(names(&second), ["Dune"]);
    assert_eq!(second["StartIndex"], json!(1));
    assert_eq!(second["TotalRecordCount"], json!(2));
    let reversed = f.ok(&format!("{base}&SortOrder=Descending")).await;
    assert_eq!(names(&reversed), ["Dune", "Alien"]);
    // Unknown filters are ignored; favorites are none.
    let odd = f
        .ok(&format!("{base}&Filters=IsNotFolder&HasTmdbId=true"))
        .await;
    assert_eq!(odd["TotalRecordCount"], json!(2));
    let favorites = f.ok(&format!("{base}&Filters=IsFavorite")).await;
    assert_eq!(favorites["TotalRecordCount"], json!(0));
    // A played filter.
    f.save(OWNER_MOVIE, &f.alien.id, 7_200_000, true).await;
    let unplayed = f.ok(&format!("{base}&IsPlayed=false")).await;
    assert_eq!(names(&unplayed), ["Dune"]);
}

/// Each episode with a file, of every show the caller may see.
#[tokio::test]
async fn episodes_are_listed_across_all_shows() {
    let f = fixture().await;
    let more = library_named(&f.h.store, "More", KIND_SHOWS).await;
    f.h.grants
        .set(&f.alice, &[&f.films.id, &f.shows.id, &more.id]);
    let arcane = series(&f.h.store, &more, "Arcane", 2021).await;
    let one = season(&f.h.store, &arcane, 1).await;
    let welcome = episode(&f.h.store, &one, 1, "Welcome").await;
    probed(&f.h, OWNER_EPISODE, &welcome.id, &more, "welcome.mkv").await;
    episode(&f.h.store, &one, 2, "No File").await;
    // A show in a library that Alice may not see.
    let closed = library_named(&f.h.store, "Closed", KIND_SHOWS).await;
    let unseen = series(&f.h.store, &closed, "Unseen", 2000).await;
    let first = season(&f.h.store, &unseen, 1).await;
    let unseen = episode(&f.h.store, &first, 1, "Unseen").await;
    probed(&f.h, OWNER_EPISODE, &unseen.id, &closed, "unseen.mkv").await;

    let base = "/Items?Recursive=true&IncludeItemTypes=Episode";
    let all = f.ok(base).await;
    assert_eq!(
        names(&all),
        [
            "Welcome",
            "Episode 1",
            "Episode 2",
            "Episode 3",
            "Episode 1"
        ]
    );
    assert_eq!(all["TotalRecordCount"], json!(5));
    assert_eq!(all["Items"][0]["SeriesName"], json!("Arcane"));
    let page = f.ok(&format!("{base}&StartIndex=1&Limit=2")).await;
    assert_eq!(names(&page), ["Episode 1", "Episode 2"]);
    assert_eq!(page["TotalRecordCount"], json!(5));
    assert_eq!(page["StartIndex"], json!(1));
    let count = f.ok(&format!("{base}&Limit=0")).await;
    assert_eq!(
        (&count["Items"], &count["TotalRecordCount"]),
        (&json!([]), &json!(5))
    );
    let down = f
        .ok(&format!("{base}&SortBy=SortName&SortOrder=Descending"))
        .await;
    assert_eq!(names(&down)[4], "Welcome");
    let found = f.ok(&format!("{base}&SearchTerm=welc")).await;
    assert_eq!(names(&found), ["Welcome"]);
    let in_library = f.ok(&format!("{base}&ParentId={}", f.shows.id)).await;
    assert_eq!(in_library["TotalRecordCount"], json!(4));
    let in_films = f.ok(&format!("{base}&ParentId={}", f.films.id)).await;
    assert_eq!(in_films["TotalRecordCount"], json!(0));
    let closed = f.get(&format!("{base}&ParentId={}", closed.id)).await;
    assert_eq!(closed.status, StatusCode::NOT_FOUND);
    f.save(OWNER_EPISODE, &welcome.id, 7_200_000, true).await;
    let played = f.ok(&format!("{base}&IsPlayed=true")).await;
    assert_eq!(names(&played), ["Welcome"]);
}

/// As Jellyfin: one new episode stands there itself, several are their show.
#[tokio::test]
async fn latest_of_a_shows_library_has_the_episodes() {
    let f = fixture().await;
    let arcane = series(&f.h.store, &f.shows, "Arcane", 2021).await;
    let one = season(&f.h.store, &arcane, 1).await;
    let welcome = episode(&f.h.store, &one, 1, "Welcome").await;
    let file = probed(&f.h, OWNER_EPISODE, &welcome.id, &f.shows, "welcome.mkv").await;
    f.h.db
        .query("UPDATE video_files SET added_at = added_at + 1000 WHERE id = ?")
        .bind(file.id)
        .execute(f.h.db.db())
        .await
        .expect("added later");
    let kinds = |list: Value| -> Vec<String> {
        let items = list.as_array().expect("a bare list");
        let text = |item: &Value, key: &str| item[key].as_str().unwrap_or_default().to_string();
        items
            .iter()
            .map(|item| format!("{} {}", text(item, "Type"), text(item, "Name")))
            .collect()
    };
    let base = format!("/Items/Latest?ParentId={}", f.shows.id);
    assert_eq!(kinds(f.ok(&base).await), ["Episode Welcome", "Series Dark"]);
    let each = format!("{base}&IncludeItemTypes=Episode&GroupItems=false");
    let all = kinds(f.ok(&each).await);
    assert_eq!((all.len(), all[0].as_str()), (5, "Episode Welcome"));
    assert_eq!(kinds(f.ok(&format!("{each}&Limit=2")).await).len(), 2);
    let titles = f.ok(&format!("{base}&IncludeItemTypes=Series")).await;
    assert_eq!(kinds(titles), ["Series Arcane", "Series Dark"]);
    // Only what is not watched yet.
    f.save(OWNER_EPISODE, &welcome.id, 7_200_000, true).await;
    for id in &f.episodes[1..] {
        f.save(OWNER_EPISODE, id, 7_200_000, true).await;
    }
    assert_eq!(
        kinds(f.ok(&format!("{base}&IsPlayed=false")).await),
        ["Episode Episode 1"]
    );
}

#[tokio::test]
async fn a_library_is_a_collection_folder() {
    let f = fixture().await;
    for id in [f.shows.id.clone(), dashless(&f.shows.id)] {
        let item = f.ok(&format!("/Items/{id}")).await;
        assert_eq!(item["Id"], json!(f.shows.id));
        assert_eq!(item["Type"], json!("CollectionFolder"));
        assert_eq!(item["CollectionType"], json!("tvshows"));
        assert_eq!(item["IsFolder"], json!(true));
        assert!(item["DisplayPreferencesId"].is_string());
        assert_eq!(item["ImageTags"], json!({}));
        assert!(item["UserData"].is_object());
    }
    let folders = f.ok("/Library/VirtualFolders").await;
    let types: Vec<&Value> = folders
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["CollectionType"])
        .collect();
    assert_eq!(types, [&json!("movies"), &json!("tvshows")]);
    assert_eq!(folders[0]["ItemId"], json!(f.films.id));
    assert_eq!(folders[0]["Locations"], json!([]));
}

#[tokio::test]
async fn latest_infers_the_type_from_the_library() {
    let f = fixture().await;
    let shows = f
        .ok(&format!("/Items/Latest?ParentId={}", f.shows.id))
        .await;
    let shows = shows.as_array().expect("a bare list");
    assert_eq!(shows.len(), 1);
    assert_eq!(shows[0]["Type"], json!("Series"));
    assert_eq!(shows[0]["RecursiveItemCount"], json!(4));
    assert_eq!(shows[0]["ChildCount"], json!(2));
    assert_eq!(shows[0]["UserData"]["UnplayedItemCount"], json!(4));
    let films = f
        .ok(&format!(
            "/Users/{}/Items/Latest?ParentId={}&Limit=1",
            f.alice, f.films.id
        ))
        .await;
    let films = films.as_array().expect("a bare list");
    assert_eq!(films.len(), 1);
    assert_eq!(films[0]["Type"], json!("Movie"));
    let none = f
        .ok(&format!(
            "/Items/Latest?ParentId={}&IncludeItemTypes=Movie",
            f.shows.id
        ))
        .await;
    assert_eq!(none, json!([]));
}

#[tokio::test]
async fn extras_are_bare_empty_lists() {
    let f = fixture().await;
    for path in [
        format!("/Items/{}/LocalTrailers", f.dune.id),
        format!("/Items/{}/SpecialFeatures", f.dune.id),
        format!("/Users/{}/Items/{}/LocalTrailers", f.alice, f.dune.id),
        format!("/Users/{}/Items/{}/SpecialFeatures", f.alice, f.dune.id),
        format!("/Users/{}/GroupingOptions", f.alice),
        "/UserViews/GroupingOptions".to_string(),
        "/SyncPlay/List".to_string(),
    ] {
        assert_eq!(f.ok(&path).await, json!([]), "{path}");
    }
    for path in [
        format!("/Items/{}/Similar", f.dune.id),
        format!("/Movies/{}/Similar", f.dune.id),
        format!("/Shows/{}/Similar", f.dark.id),
    ] {
        assert_eq!(
            f.ok(&path).await,
            json!({"Items": [], "TotalRecordCount": 0, "StartIndex": 0}),
            "{path}"
        );
    }
    let prefs = f.ok("/DisplayPreferences/usersettings?client=emby").await;
    assert_eq!(prefs["Id"], json!("usersettings"));
    assert_eq!(prefs["CustomPrefs"], json!({}));
    assert_eq!(
        f.get(&format!("/Users/{}/Images/Primary", f.alice))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn media_streams_share_one_numbering() {
    let f = fixture().await;
    let item = f.ok(&format!("/Items/{}", f.dune.id)).await;
    assert_eq!(item["CanDownload"], json!(true));
    assert_eq!(item["Container"], json!("mkv"));
    assert_eq!(item["LocationType"], json!("FileSystem"));
    assert_eq!(item["VideoType"], json!("VideoFile"));
    assert_eq!(item["RunTimeTicks"], json!(7_200_000_i64 * 10_000));
    let source = &item["MediaSources"][0];
    assert_eq!(source["Container"], json!("mkv"));
    assert_eq!(source["SupportsDirectPlay"], json!(true));
    assert_eq!(source["SupportsTranscoding"], json!(false));
    assert_eq!(source["RequiredHttpHeaders"], json!({}));
    assert_eq!(source["MediaAttachments"], json!([]));
    assert_eq!(source["Bitrate"], json!(20_000_000));
    assert!(!source["Path"].as_str().unwrap().contains("Dune"));
    let streams = source["MediaStreams"].as_array().expect("streams");
    let kinds: Vec<(i64, &str)> = streams
        .iter()
        .map(|s| (s["Index"].as_i64().unwrap(), s["Type"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            (0, "Video"),
            (1, "Audio"),
            (2, "Audio"),
            (3, "Subtitle"),
            (4, "Subtitle")
        ]
    );
    assert_eq!(source["DefaultAudioStreamIndex"], json!(2));
    assert_eq!(source["DefaultSubtitleStreamIndex"], json!(3));
    let video = &streams[0];
    assert_eq!(video["Codec"], json!("hevc"));
    assert_eq!(video["Profile"], json!("Main 10"));
    assert_eq!(video["Level"], json!(150));
    assert_eq!(video["BitDepth"], json!(10));
    assert_eq!(video["Width"], json!(3840));
    assert_eq!(video["VideoRange"], json!("HDR"));
    assert_eq!(video["VideoRangeType"], json!("HDR10"));
    assert_eq!(streams[1]["Channels"], json!(6));
    assert_eq!(streams[1]["Language"], json!("eng"));
    assert_eq!(streams[3]["Codec"], json!("subrip"));
    assert_eq!(streams[3]["IsTextSubtitleStream"], json!(true));
    // A text subtitle is offered as a file of its own, as PlaybackInfo
    // offers it; it stays in the file.
    assert_eq!(streams[3]["DeliveryMethod"], json!("External"));
    assert_eq!(
        streams[3]["DeliveryUrl"],
        json!(format!(
            "/Videos/{}/{}/Subtitles/3/0/Stream.srt?ApiKey={}",
            f.dune.id,
            crate::ids::media_source(&f.dune_file.id),
            f.token
        ))
    );
    assert_eq!(streams[3]["IsExternal"], json!(false));
    assert_eq!(streams[4]["DeliveryMethod"], json!("Embed"));
    assert!(streams[4].get("DeliveryUrl").is_none());
    assert_eq!(streams[4]["Codec"], json!("PGSSUB"));
    assert_eq!(streams[4]["IsTextSubtitleStream"], json!(false));
    assert_eq!(streams[4]["SupportsExternalStream"], json!(false));

    // The index reads back as the track it names.
    let detail =
        f.h.context
            .media
            .reads
            .movie(
                Some(&moss_platform::identity::User {
                    is_admin: true,
                    ..Default::default()
                }),
                &f.dune.id,
            )
            .await
            .expect("detail");
    let file = &detail.files[0];
    let track = crate::media::stream_track(file, 4).expect("track");
    assert_eq!(track.kind, crate::media::TrackKind::Subtitle);
    assert_eq!(track.number, 2);
    assert!(!track.text);
    let track = crate::media::stream_track(file, 2).expect("track");
    assert_eq!(
        (track.kind, track.number),
        (crate::media::TrackKind::Audio, 2)
    );
    assert!(crate::media::stream_track(file, 5).is_none());
}

#[tokio::test]
async fn images_stream_with_an_etag() {
    let f = fixture().await;
    let path = format!("/Items/{}/Images/Primary", dashless(&f.dune.id));
    let answer = f.get(&path).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.bytes, POSTER_BYTES);
    assert_eq!(answer.headers[header::CONTENT_TYPE], "image/jpeg");
    let etag = format!("\"{}\"", f.poster);
    assert_eq!(answer.headers[header::ETAG], etag.as_str());
    assert!(!answer.headers.contains_key(header::LOCATION));

    // Revalidation, HEAD, the size parameters and an index.
    let again =
        f.h.send(
            request(Method::GET, &path)
                .header("X-Emby-Token", &f.token)
                .header(header::IF_NONE_MATCH, &etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(again.status, StatusCode::NOT_MODIFIED);
    let head =
        f.h.send(
            request(Method::HEAD, &path)
                .header("X-Emby-Token", &f.token)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.bytes.is_empty());
    let sized = f
        .get(&format!("{path}?tag={}&maxWidth=400&quality=90", f.poster))
        .await;
    assert_eq!(sized.status, StatusCode::OK);
    let backdrop = f
        .get(&format!("/Items/{}/Images/Backdrop/0", f.dune.id))
        .await;
    assert_eq!(backdrop.bytes, b"backdrop");
    let missing = f
        .get(&format!("/Items/{}/Images/Backdrop/1", f.dune.id))
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let episode = f
        .get(&format!("/Items/{}/Images/Primary", f.episodes[0]))
        .await;
    assert_eq!(episode.bytes, b"still");

    // Without a session, the tag a list gave is the key.
    let anonymous = f.h.get(&format!("{path}?tag={}", f.poster)).await;
    assert_eq!(anonymous.status, StatusCode::OK);
    assert_eq!(anonymous.bytes, POSTER_BYTES);
    assert_eq!(f.h.get(&path).await.status, StatusCode::UNAUTHORIZED);
    let wrong = f.h.get(&format!("{path}?tag=nope")).await;
    assert_eq!(wrong.status, StatusCode::NOT_FOUND);
    // A signed-in caller who may not see the library gets nothing, tag or
    // not.
    let hidden = f
        .get(&format!(
            "/Items/{}/Images/Primary?tag={}",
            f.hidden.id, f.hidden_poster
        ))
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);

    let infos = f.ok(&format!("/Items/{}/Images", f.dune.id)).await;
    let types: Vec<&Value> = infos
        .as_array()
        .unwrap()
        .iter()
        .map(|i| &i["ImageType"])
        .collect();
    assert_eq!(types, [&json!("Backdrop"), &json!("Primary")]);
    assert_eq!(
        f.ok(&format!("/Items/{}/Images", f.alien.id)).await,
        json!([])
    );
}

#[tokio::test]
async fn resume_next_up_and_user_data_follow_progress() {
    let f = fixture().await;
    f.save(OWNER_MOVIE, &f.dune.id, 3_600_000, false).await;
    f.save(OWNER_EPISODE, &f.episodes[0], 7_200_000, true).await;

    let resume = f.ok("/UserItems/Resume?Fields=MediaSources").await;
    assert_eq!(names(&resume), ["Dune"]);
    let dune = &resume["Items"][0];
    assert_eq!(
        dune["UserData"]["PlaybackPositionTicks"],
        json!(3_600_000_i64 * 10_000)
    );
    assert_eq!(dune["UserData"]["PlayedPercentage"], json!(50.0));
    assert_eq!(
        dune["MediaSources"][0]["Id"],
        json!(dashless(&f.dune_file.id))
    );
    let shows_only = f
        .ok(&format!(
            "/Users/{}/Items/Resume?ParentId={}",
            f.alice, f.shows.id
        ))
        .await;
    assert_eq!(shows_only["TotalRecordCount"], json!(0));

    let next = f.ok("/Shows/NextUp").await;
    assert_eq!(next["TotalRecordCount"], json!(1));
    assert_eq!(next["Items"][0]["Id"], json!(f.episodes[1]));
    let next = f
        .ok(&format!("/Shows/NextUp?SeriesId={}", dashless(&f.dark.id)))
        .await;
    assert_eq!(next["Items"][0]["Id"], json!(f.episodes[1]));

    let data = f
        .ok(&format!("/UserItems/{}/UserData", f.episodes[0]))
        .await;
    assert_eq!(data["Played"], json!(true));
    assert_eq!(data["PlayCount"], json!(1));
    assert_eq!(data["ItemId"], json!(f.episodes[0]));
    assert!(data["LastPlayedDate"].is_string());
    let series = f
        .ok(&format!("/Users/{}/Items/{}/UserData", f.alice, f.dark.id))
        .await;
    assert_eq!(series["UnplayedItemCount"], json!(3));
    assert_eq!(series["Played"], json!(false));

    // A title taken off Continue watching is in neither list; the show itself
    // still says what is next.
    let user = moss_platform::identity::User {
        id: f.alice.clone(),
        ..Default::default()
    };
    for item in [&f.dune.id, &f.episodes[0]] {
        let removed =
            f.h.context
                .media
                .progress
                .remove_from_shelf(&user, item)
                .await;
        removed.expect("remove");
    }
    assert_eq!(
        f.ok("/UserItems/Resume").await["TotalRecordCount"],
        json!(0)
    );
    assert_eq!(f.ok("/Shows/NextUp").await["TotalRecordCount"], json!(0));
    let next = f
        .ok(&format!("/Shows/NextUp?SeriesId={}", dashless(&f.dark.id)))
        .await;
    assert_eq!(next["Items"][0]["Id"], json!(f.episodes[1]));
    for item in [&f.dune.id, &f.episodes[0]] {
        let back =
            f.h.context
                .media
                .progress
                .put_back_on_shelf(&user, item)
                .await;
        back.expect("put back");
    }
    assert_eq!(f.ok("/Shows/NextUp").await["TotalRecordCount"], json!(1));

    // Every episode watched: nothing next.
    for id in &f.episodes[1..] {
        f.save(OWNER_EPISODE, id, 7_200_000, true).await;
    }
    assert_eq!(f.ok("/Shows/NextUp").await["TotalRecordCount"], json!(0));
    let played = f
        .ok(&format!("/Items?ParentId={}&IsPlayed=true", f.shows.id))
        .await;
    assert_eq!(names(&played), ["Dark"]);
}

#[tokio::test]
async fn ancestors_and_segments() {
    let f = fixture().await;
    let up = f.ok(&format!("/Items/{}/Ancestors", f.episodes[0])).await;
    let kinds: Vec<&Value> = up.as_array().unwrap().iter().map(|i| &i["Type"]).collect();
    assert_eq!(
        kinds,
        [
            &json!("Season"),
            &json!("Series"),
            &json!("CollectionFolder")
        ]
    );

    let key = format!("{}:{}", 100, 7_200_000);
    for (id, kind, start, end) in [
        ("s1", "intro", 60_000_i64, Some(90_000_i64)),
        ("s2", "credits", 7_000_000, None),
        ("s3", "post_credits", 7_100_000, Some(7_150_000)),
    ] {
        f.h.db
            .query(
                "INSERT INTO media_segments (id, file_id, content_key, kind, start_ms, end_ms, \
                 source, confidence, updated_at) VALUES (?, ?, ?, ?, ?, ?, 'chapters', 1.0, 1)",
            )
            .bind(id)
            .bind(f.dune_file.id.clone())
            .bind(key.clone())
            .bind(kind)
            .bind(start)
            .bind(end)
            .execute(f.h.db.db())
            .await
            .expect("segment");
    }
    let segments = f.ok(&format!("/MediaSegments/{}", f.dune.id)).await;
    let items = segments["Items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["Type"], json!("Intro"));
    assert_eq!(items[0]["StartTicks"], json!(600_000_000_i64));
    assert_eq!(items[0]["EndTicks"], json!(900_000_000_i64));
    assert_eq!(items[0]["ItemId"], json!(f.dune.id));
    assert_eq!(items[1]["Type"], json!("Outro"));
    assert_eq!(items[1]["EndTicks"], json!(7_200_000_i64 * 10_000));
    assert_ne!(items[0]["Id"], items[1]["Id"]);
    let intros = f
        .ok(&format!(
            "/MediaSegments/{}?includeSegmentTypes=Intro",
            f.dune.id
        ))
        .await;
    assert_eq!(intros["TotalRecordCount"], json!(1));
    let hidden = f.get(&format!("/MediaSegments/{}", f.hidden.id)).await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
}
