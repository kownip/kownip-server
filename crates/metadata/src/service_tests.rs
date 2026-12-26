//! The movie and series service tests: ports of `match_test.go`,
//! `service_test.go` and `series_test.go`. They drive the real `Service` over
//! the in-memory [`FakeStore`] and the scripted provider, as the Go tests did.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::store::Store as MetadataStore;
use super::*;
use crate::testing::{FakeStore, ScriptedProvider};
use moss_catalog::{CollectionRef, Movie, Series};

/// Go's `fixedNow`: 2026-01-02T03:04:05Z.
fn fixed_now() -> Timestamp {
    Timestamp(1_767_323_045_000)
}

fn token() -> CancellationToken {
    CancellationToken::new()
}

fn new_svc(store: Arc<FakeStore>, providers: Vec<Arc<dyn Provider>>) -> Service {
    let data_dir = tempfile::tempdir().expect("data dir").keep();
    Service::new(
        store as Arc<dyn MetadataStore>,
        providers,
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service")
}

fn provider(provider: ScriptedProvider) -> Arc<dyn Provider> {
    Arc::new(provider)
}

fn tmdb_provider(infos: Vec<MovieInfo>) -> ScriptedProvider {
    let mut p = ScriptedProvider::new("tmdb");
    for info in infos {
        p.search.push(Candidate {
            external_id: info.external_id.clone(),
            title: info.title.clone(),
            year: info.year,
            popularity: 1.0,
            ..Candidate::default()
        });
        p.infos.insert(info.external_id.clone(), info);
    }
    p
}

/// Runs a movie refresh and folds Go's pair into a `Result`, for tests whose
/// setup matches a single movie.
async fn refresh(service: &Service, id: &str) -> Result<Outcome> {
    let (outcome, error) = service.refresh_movie(id, &token()).await;
    match error {
        Some(error) => Err(error),
        None => outcome.ok_or_else(|| Error::message("metadata: no outcome")),
    }
}

// --- movies ---------------------------------------------------------------

#[tokio::test]
async fn refresh_library() {
    let mk = |id: &str, title: &str, status: &str| Movie {
        id: id.to_string(),
        library_id: "lib".to_string(),
        title: title.to_string(),
        year: 2000,
        match_status: status.to_string(),
        ..Movie::default()
    };
    let store = Arc::new(FakeStore::new(vec![
        mk("a", "Alpha", moss_catalog::MATCH_UNMATCHED),
        mk("b", "Beta", moss_catalog::MATCH_UNMATCHED),
        mk("c", "Gamma", moss_catalog::MATCH_MANUAL),
        mk("d", "Delta", moss_catalog::MATCH_UNMATCHED),
        mk("e", "Epsilon", moss_catalog::MATCH_UNMATCHED),
    ]));
    store.with(|state| {
        state
            .fail_get
            .insert("d".to_string(), "db down".to_string());
        state.movies.insert(
            "other".to_string(),
            Movie {
                id: "other".to_string(),
                library_id: "elsewhere".to_string(),
                title: "Alpha".to_string(),
                ..Movie::default()
            },
        );
    });
    let mut p = ScriptedProvider::new("tmdb");
    p.search = vec![Candidate {
        external_id: "1".into(),
        title: "Alpha".into(),
        year: 2000,
        popularity: 1.0,
        ..Candidate::default()
    }];
    p.infos.insert(
        "1".to_string(),
        MovieInfo {
            external_id: "1".into(),
            title: "Alpha".into(),
            year: 2000,
            ..MovieInfo::default()
        },
    );
    let svc = new_svc(Arc::clone(&store), vec![provider(p)]);

    let progress = std::sync::Mutex::new(Vec::new());
    let (result, error) = svc
        .refresh_library("lib", &token(), &|p| {
            progress.lock().expect("progress").push(p)
        })
        .await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(result.matched, 1);
    assert_eq!(result.unmatched, 2);
    assert_eq!(result.skipped, 1);
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors.len(), 1);
    assert!(result.errors[0].contains("db down"), "{:?}", result.errors);
    let progress = progress.lock().expect("progress").clone();
    let want: Vec<Progress> = (0..=5).map(|done| Progress { done, total: 5 }).collect();
    assert_eq!(progress, want);
    // Every lookup that ended without a match is recorded, so Home lists the
    // title: none found, the manual one (skipped), and the failed read.
    let tried: Vec<String> =
        store.with(|state| state.tried.iter().map(|(_, id)| id.clone()).collect());
    assert_eq!(tried, ["b", "c", "d", "e"]);

    // A nil report is fine.
    let (_, error) = svc.refresh_library("lib", &token(), &|_| {}).await;
    assert!(error.is_none(), "{error:?}");
}

/// A provider outage and a cancelled lookup are not a finished lookup: the
/// title stays off Home until a lookup ends. Another failure counts.
#[tokio::test]
async fn an_outage_or_a_cancel_is_not_a_finished_lookup() {
    let movie = Movie {
        id: "a".to_string(),
        library_id: "lib".to_string(),
        title: "Alpha".to_string(),
        year: 2000,
        ..Movie::default()
    };
    let tried = |store: &FakeStore| store.with(|state| state.tried.len());

    let store = Arc::new(FakeStore::new(vec![movie.clone()]));
    let mut p = ScriptedProvider::new("tmdb");
    p.search_fail = Some(crate::testing::Failure::Unavailable);
    let svc = new_svc(Arc::clone(&store), vec![provider(p)]);
    assert!(refresh(&svc, "a").await.is_err());
    assert_eq!(tried(&store), 0, "an outage");

    let store = Arc::new(FakeStore::new(vec![movie.clone()]));
    let svc = new_svc(
        Arc::clone(&store),
        vec![provider(ScriptedProvider::new("tmdb"))],
    );
    let cancel = token();
    cancel.cancel();
    let _ = svc.refresh_movie("a", &cancel).await;
    assert_eq!(tried(&store), 0, "a cancelled lookup");

    let store = Arc::new(FakeStore::new(vec![movie]));
    let mut p = ScriptedProvider::new("tmdb");
    p.search_fail = Some(crate::testing::Failure::Other);
    let svc = new_svc(Arc::clone(&store), vec![provider(p)]);
    assert!(refresh(&svc, "a").await.is_err());
    assert_eq!(tried(&store), 1, "a failed lookup");
}

// --- series ---------------------------------------------------------------

fn tmdb_series_provider(info: SeriesInfo, seasons: Vec<(i64, SeasonInfo)>) -> ScriptedProvider {
    let mut p = ScriptedProvider::new("tmdb");
    p.series_search = vec![Candidate {
        external_id: info.external_id.clone(),
        title: info.title.clone(),
        year: info.year,
        popularity: 1.0,
        ..Candidate::default()
    }];
    p.series.insert(info.external_id.clone(), info.clone());
    for (number, season) in seasons {
        p.seasons.insert((info.external_id.clone(), number), season);
    }
    p
}

async fn refresh_series(service: &Service, id: &str) -> Result<Outcome> {
    let (outcome, error) = service.refresh_series(id, &token()).await;
    match error {
        Some(error) => Err(error),
        None => outcome.ok_or_else(|| Error::message("metadata: no outcome")),
    }
}

#[tokio::test]
async fn refresh_series_library() {
    let store = Arc::new(FakeStore::default());
    store.with(|state| {
        for id in ["s1", "s2", "s3", "s4"] {
            let status = if id == "s3" {
                moss_catalog::MATCH_MANUAL
            } else {
                moss_catalog::MATCH_UNMATCHED
            };
            state.series.insert(
                id.to_string(),
                Series {
                    id: id.to_string(),
                    library_id: "lib".to_string(),
                    title: format!("Show {id}"),
                    year: 2000,
                    match_status: status.to_string(),
                    ..Series::default()
                },
            );
            state.series_order.push(id.to_string());
        }
        state
            .fail_get
            .insert("s4".to_string(), "db down".to_string());
    });
    let p = tmdb_series_provider(
        SeriesInfo {
            external_id: "1".into(),
            title: "Show s1".into(),
            year: 2000,
            ..SeriesInfo::default()
        },
        vec![],
    );
    let svc = new_svc(Arc::clone(&store), vec![provider(p)]);
    let progress = std::sync::Mutex::new(Vec::new());
    let (result, error) = svc
        .refresh_series_library("lib", &token(), &|p: Progress| {
            progress.lock().expect("progress").push(p)
        })
        .await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(result.matched, 1);
    assert_eq!(result.unmatched, 1);
    assert_eq!(result.skipped, 1);
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors.len(), 1);
    assert!(result.errors[0].contains("db down"));
    let want: Vec<Progress> = (0..=4).map(|done| Progress { done, total: 4 }).collect();
    assert_eq!(progress.lock().expect("progress").clone(), want);
}

// ---------------------------------------------------------------------------
// Routing: which provider answers for movies and for series.

#[allow(dead_code)]
fn unused(_: CollectionRef) {}

/// Every file under `dir`, recursively.
fn files_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files_under(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[tokio::test]
async fn guide_still_files_go_with_their_rows() {
    use moss_platform::db::dbtest;
    let server = crate::testing::MediaServer::start().await;
    let db = dbtest::open_test_db().await;
    let cat = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let still = |number: i64| EpisodeInfo {
        season_number: 1,
        number,
        title: format!("E{number}"),
        stills: vec![ImageRef {
            url: format!("{}/poster", server.url),
            ..ImageRef::default()
        }],
        ..EpisodeInfo::default()
    };
    let info = SeriesInfo {
        provider: "tmdb".into(),
        external_id: "43".into(),
        title: "Stills".into(),
        seasons: vec![SeasonInfo {
            number: 1,
            ..SeasonInfo::default()
        }],
        ..SeriesInfo::default()
    };
    let season = |episodes: Vec<EpisodeInfo>| SeasonInfo {
        number: 1,
        episodes,
        ..SeasonInfo::default()
    };
    let p = tmdb_series_provider(info.clone(), vec![(1, season(vec![still(1), still(2)]))]);
    let data_dir = tempfile::tempdir().expect("data dir").keep();
    let service = Service::new(
        Arc::clone(&cat) as Arc<dyn MetadataStore>,
        vec![provider(p)],
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service");

    let mut title = moss_catalog::TitleMetadata {
        kind: moss_catalog::TITLE_SERIES.to_string(),
        provider: "tmdb".to_string(),
        provider_id: "43".to_string(),
        title: "Stills".to_string(),
        ..moss_catalog::TitleMetadata::default()
    };
    cat.upsert_title_metadata(&mut title).await.expect("title");
    service.want_title(&title.id, &token()).await.expect("want");
    let images = data_dir.join("images");
    assert_eq!(files_under(&images).len(), 2, "one still per episode");

    // A new guide without episode 2 drops its row and its file.
    let p = tmdb_series_provider(info, vec![(1, season(vec![still(1)]))]);
    let service = Service::new(
        Arc::clone(&cat) as Arc<dyn MetadataStore>,
        vec![provider(p)],
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service");
    service.want_title(&title.id, &token()).await.expect("want");
    assert_eq!(
        files_under(&images).len(),
        1,
        "the dropped row's file is gone"
    );

    // The sweep deletes an unwanted title and the file of its last still.
    cat.set_title_wanted(&title.id, false)
        .await
        .expect("unwant");
    let later = Service::new(
        Arc::clone(&cat) as Arc<dyn MetadataStore>,
        vec![provider(ScriptedProvider::new("tmdb"))],
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            // The catalog dates the title by the wall clock.
            now: Some(Arc::new(|| {
                Timestamp::now().add(181 * moss_platform::timestamp::DAY)
            })),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service");
    let swept = later
        .sweep_titles(
            moss_platform::timestamp::Duration(180 * moss_platform::timestamp::DAY.0),
            &token(),
        )
        .await
        .expect("sweep");
    assert_eq!(swept.deleted, 1);
    assert!(
        files_under(&images).is_empty(),
        "the sweep left a still file"
    );
}

// --- which provider the guide comes from ---------------------------------

fn guide_season(number: i64, title: &str, episodes: i64) -> moss_catalog::GuideSeason {
    moss_catalog::GuideSeason {
        number,
        episode_count: episodes,
        episodes: (1..=episodes)
            .map(|n| moss_catalog::GuideEpisode {
                number: n,
                title: format!("{title} S{number}E{n}"),
                ..moss_catalog::GuideEpisode::default()
            })
            .collect(),
        ..moss_catalog::GuideSeason::default()
    }
}

#[tokio::test]
async fn guide_provider_titles_reach_owned_episodes_tmdb_cannot_match() {
    use moss_platform::db::dbtest;
    let db = dbtest::open_test_db().await;
    let cat = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let library = moss_catalog::testing::show_library(&cat).await;
    let series = moss_catalog::testing::series(&cat, &library, "Guide", 2020).await;
    let s1 = moss_catalog::testing::season(&cat, &series, 1).await;
    let s2 = moss_catalog::testing::season(&cat, &series, 2).await;
    moss_catalog::testing::episode(&cat, &s1, 1, "file one").await;
    moss_catalog::testing::episode(&cat, &s2, 1, "file two").await;
    let mut other_ids = std::collections::BTreeMap::new();
    other_ids.insert("tvdb".to_string(), "99".to_string());
    let info = SeriesInfo {
        provider: "tmdb".into(),
        external_id: "5".into(),
        title: "Guide".into(),
        year: 2020,
        other_ids,
        seasons: vec![SeasonInfo {
            number: 1,
            ..SeasonInfo::default()
        }],
        ..SeriesInfo::default()
    };
    let seasons = vec![(
        1,
        SeasonInfo {
            number: 1,
            episodes: vec![EpisodeInfo {
                season_number: 1,
                number: 1,
                title: "tmdb S1E1".into(),
                ..EpisodeInfo::default()
            }],
            ..SeasonInfo::default()
        },
    )]
    .into_iter()
    .collect();
    let p = Arc::new(tmdb_series_provider(info, seasons));
    let guide = Arc::new(crate::testing::ScriptedGuide::new(
        "tvdb",
        vec![guide_season(1, "tvdb", 1), guide_season(2, "tvdb", 1)],
    ));
    let data_dir = tempfile::tempdir().expect("data dir").keep();
    let service = Service::new(
        Arc::clone(&cat) as Arc<dyn MetadataStore>,
        vec![p as Arc<dyn Provider>],
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service")
    .with_guide_provider(Arc::clone(&guide) as Arc<dyn super::GuideProvider>);
    refresh_series(&service, &series.id).await.expect("refresh");
    let title = |season: &moss_catalog::Season| {
        let cat = Arc::clone(&cat);
        let id = season.id.clone();
        async move {
            cat.list_episodes(&id).await.expect("episodes")[0]
                .title
                .clone()
        }
    };
    assert_eq!(title(&s1).await, "tmdb S1E1", "TMDB's own match stays");
    assert_eq!(
        title(&s2).await,
        "tvdb S2E1",
        "the guide title replaces the bare one"
    );
}

#[tokio::test]
async fn still_downloads_coalesce_and_preserve_last_view() {
    use moss_catalog::StillFetcher;
    let server = crate::testing::MediaServer::start().await;
    let store = Arc::new(FakeStore::default());
    let viewed = Timestamp(12345);
    store.with(|state| {
        state.images.insert(
            "episode1".into(),
            vec![moss_catalog::Image {
                owner_kind: moss_catalog::OWNER_EPISODE.into(),
                owner_id: "episode1".into(),
                kind: moss_catalog::IMAGE_STILL.into(),
                source_url: format!("{}/backdrop", server.url),
                last_viewed_at: Some(viewed),
                ..Default::default()
            }],
        );
    });
    let service = Arc::new(new_svc(Arc::clone(&store), vec![]));
    let fetcher = StillDownloads::new(
        Arc::clone(&service),
        moss_platform::background::Background::new(),
    );
    for _ in 0..5 {
        fetcher.fetch(moss_catalog::OWNER_EPISODE, "episode1");
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let row = store
                .list_images(moss_catalog::OWNER_EPISODE, "episode1")
                .await
                .unwrap()
                .remove(0);
            if !row.file_path.is_empty()
                && std::path::Path::new(&service.data_dir)
                    .join(&row.file_path)
                    .is_file()
            {
                assert!(row.size_bytes.is_some_and(|size| size > 0));
                assert_eq!(row.last_viewed_at, Some(viewed));
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("still downloaded");
    assert_eq!(server.hits(), 1);
}

#[tokio::test]
async fn still_cleanup_enforces_size_age_and_off() {
    let store = Arc::new(FakeStore::default());
    let live = Arc::new(moss_platform::live::Live::new(StillPolicy {
        max_bytes: 20,
        ..Default::default()
    }));
    let service = new_svc(Arc::clone(&store), vec![]).with_still_policy(Arc::clone(&live));
    for (id, viewed, created) in [
        ("a", None, 1),
        ("b", Some(Timestamp(2)), 2),
        ("c", Some(Timestamp(3)), 3),
        ("d", Some(Timestamp(4)), 4),
    ] {
        let path = format!("{id}.jpg");
        std::fs::write(
            std::path::Path::new(&service.data_dir).join(&path),
            b"1234567890",
        )
        .unwrap();
        store.with(|s| {
            s.images.insert(
                id.into(),
                vec![moss_catalog::Image {
                    id: id.into(),
                    owner_id: id.into(),
                    kind: moss_catalog::IMAGE_STILL.into(),
                    file_path: path,
                    size_bytes: Some(10),
                    created_at: Timestamp(created),
                    last_viewed_at: viewed,
                    ..Default::default()
                }],
            );
        });
    }
    assert_eq!(
        service.clean_stills().await.unwrap(),
        CleanStats {
            evicted: 2,
            freed_bytes: 20
        }
    );
    for id in ["a", "b"] {
        assert!(!std::path::Path::new(&service.data_dir)
            .join(format!("{id}.jpg"))
            .exists());
        assert!(store
            .list_images(moss_catalog::OWNER_EPISODE, id)
            .await
            .unwrap()[0]
            .file_path
            .is_empty());
    }
    for id in ["c", "d"] {
        assert!(std::path::Path::new(&service.data_dir)
            .join(format!("{id}.jpg"))
            .exists());
    }
    live.store(StillPolicy {
        max_age: moss_platform::timestamp::Duration((fixed_now().0 - 4) * 1_000_000),
        ..Default::default()
    });
    assert_eq!(service.clean_stills().await.unwrap().evicted, 1);
    assert!(!std::path::Path::new(&service.data_dir)
        .join("c.jpg")
        .exists());
    assert!(std::path::Path::new(&service.data_dir)
        .join("d.jpg")
        .exists());
    live.store(StillPolicy {
        off: true,
        ..Default::default()
    });
    assert_eq!(service.clean_stills().await.unwrap().evicted, 1);
    assert!(!std::path::Path::new(&service.data_dir)
        .join("d.jpg")
        .exists());
    for id in ["a", "b", "c", "d"] {
        assert!(store
            .list_images(moss_catalog::OWNER_EPISODE, id)
            .await
            .unwrap()
            .is_empty());
    }
}

// --- episode rows for every listed episode --------------------------------

/// A scripted series with the listed episodes per season; every episode has a
/// small and a large still on `url`.
fn rows_provider(url: &str, listed: &[(i64, &[i64])]) -> ScriptedProvider {
    let still = |n: i64| {
        vec![ImageRef {
            url: format!("{url}/poster?{n}"),
            ..ImageRef::default()
        }]
    };
    let info = SeriesInfo {
        provider: "tmdb".into(),
        external_id: "88".into(),
        title: "Rows".into(),
        year: 2020,
        seasons: listed
            .iter()
            .map(|(number, _)| SeasonInfo {
                number: *number,
                ..SeasonInfo::default()
            })
            .collect(),
        ..SeriesInfo::default()
    };
    let seasons = listed
        .iter()
        .map(|(number, episodes)| {
            (
                *number,
                SeasonInfo {
                    number: *number,
                    episodes: episodes
                        .iter()
                        .map(|n| EpisodeInfo {
                            season_number: *number,
                            number: *n,
                            title: format!("S{number}E{n}"),
                            stills: still(*n),
                            large_stills: still(*n + 100),
                            ..EpisodeInfo::default()
                        })
                        .collect(),
                    ..SeasonInfo::default()
                },
            )
        })
        .collect();
    tmdb_series_provider(info, seasons)
}

fn rows_service(
    cat: &Arc<moss_catalog::Store>,
    p: ScriptedProvider,
    keep: bool,
) -> (Service, Arc<moss_platform::live::Live<bool>>) {
    let data_dir = tempfile::tempdir().expect("data dir").keep();
    let live = Arc::new(moss_platform::live::Live::new(keep));
    let service = Service::new(
        Arc::clone(cat) as Arc<dyn MetadataStore>,
        vec![provider(p)],
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service")
    .with_keep_missing(Arc::clone(&live));
    (service, live)
}

/// The (season, episode, has_file, match_status) of every episode row.
async fn episode_rows(cat: &moss_catalog::Store, series_id: &str) -> Vec<(i64, i64, bool, String)> {
    let mut out = Vec::new();
    for season in cat.list_seasons(series_id).await.expect("seasons") {
        for e in cat.list_episodes(&season.id).await.expect("episodes") {
            out.push((season.number, e.number, e.has_file, e.match_status));
        }
    }
    out
}

#[tokio::test]
async fn a_dropped_episode_goes_without_a_file_and_unmatches_with_one() {
    use moss_platform::db::dbtest;
    let server = crate::testing::MediaServer::start().await;
    let db = dbtest::open_test_db().await;
    let cat = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let library = moss_catalog::testing::show_library(&cat).await;
    let series = moss_catalog::testing::series(&cat, &library, "Rows", 2020).await;
    moss_catalog::testing::season(&cat, &series, 1).await;
    let (service, _) = rows_service(
        &cat,
        rows_provider(&server.url, &[(1, &[1, 2, 3]), (2, &[1])]),
        true,
    );
    refresh_series(&service, &series.id).await.expect("refresh");
    let s1 = cat.find_season(&series.id, 1).await.expect("season");
    let with_file = cat.find_episode(&s1.id, 3).await.expect("e3");
    moss_catalog::testing::episode_file(&cat, &library, &with_file, "three.mkv").await;
    let gone = cat.find_episode(&s1.id, 2).await.expect("e2");
    let gone_stills = cat
        .list_art(moss_catalog::OWNER_EPISODE, &gone.id)
        .await
        .expect("images");
    assert!(!gone_stills.is_empty());
    assert!(gone_stills
        .iter()
        .all(|i| i.owner_kind == moss_catalog::OWNER_METADATA));

    // The provider now lists only episode 1; season 2 is gone too.
    let (service, _) = rows_service(&cat, rows_provider(&server.url, &[(1, &[1])]), true);
    refresh_series(&service, &series.id).await.expect("refresh");

    assert_eq!(
        episode_rows(&cat, &series.id).await,
        vec![
            (1, 1, false, "matched".to_string()),
            (1, 3, true, "unmatched".to_string()),
        ]
    );
    // The guide no longer lists it, so its guide row and stills went too.
    for image in &gone_stills {
        assert!(cat
            .list_images(moss_catalog::OWNER_METADATA, &image.owner_id)
            .await
            .expect("images")
            .is_empty());
    }
    assert!(
        cat.find_season(&series.id, 2).await.is_err(),
        "the emptied season is deleted"
    );
}

#[tokio::test]
async fn off_creates_no_rows_and_switching_to_off_deletes_them() {
    use moss_platform::db::dbtest;
    let server = crate::testing::MediaServer::start().await;
    let db = dbtest::open_test_db().await;
    let cat = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let library = moss_catalog::testing::show_library(&cat).await;

    // Off from the start: only the episode with a file has a row.
    let series = moss_catalog::testing::series(&cat, &library, "Rows", 2020).await;
    let s1 = moss_catalog::testing::season(&cat, &series, 1).await;
    let owned = moss_catalog::testing::episode(&cat, &s1, 1, "file one").await;
    moss_catalog::testing::episode_file(&cat, &library, &owned, "one.mkv").await;
    let (service, live) = rows_service(
        &cat,
        rows_provider(&server.url, &[(1, &[1, 2]), (2, &[1])]),
        false,
    );
    refresh_series(&service, &series.id).await.expect("refresh");
    assert_eq!(
        episode_rows(&cat, &series.id).await,
        vec![(1, 1, true, "matched".to_string())]
    );

    // Keep: rows appear. Then off: the rows without a file go, with their images.
    live.store(true);
    refresh_series(&service, &series.id).await.expect("keep");
    assert_eq!(episode_rows(&cat, &series.id).await.len(), 3);
    let s1_rows = cat.list_episodes(&s1.id).await.expect("episodes");
    let missing = s1_rows
        .iter()
        .find(|e| e.number == 2)
        .expect("e2")
        .id
        .clone();
    live.store(false);
    service.clean_episodes_without_files().await.expect("clean");
    assert_eq!(
        episode_rows(&cat, &series.id).await,
        vec![(1, 1, true, "matched".to_string())]
    );
    assert!(cat
        .list_images(moss_catalog::OWNER_EPISODE, &missing)
        .await
        .expect("images")
        .is_empty());
    assert!(cat.find_season(&series.id, 2).await.is_err());
}

// --- the cache size cap ---------------------------------------------------

#[tokio::test]
async fn cache_size_cap_deletes_the_least_recently_used_titles() {
    use moss_platform::db::dbtest;
    let db = dbtest::open_test_db().await;
    let cat = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let data_dir = tempfile::tempdir().expect("data dir").keep();
    let service = Service::new(
        Arc::clone(&cat) as Arc<dyn MetadataStore>,
        vec![provider(ScriptedProvider::new("tmdb"))],
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service");
    std::fs::create_dir_all(data_dir.join("images")).expect("images dir");

    // A cached title with one guide row and one 100 byte still. `viewed` is
    // the still's last view; `size` is what the row records.
    let add = |name: &'static str, viewed: i64, size: i64| {
        let cat = Arc::clone(&cat);
        let data_dir = data_dir.clone();
        let db = db.db().clone();
        async move {
            let mut title = moss_catalog::TitleMetadata {
                kind: moss_catalog::TITLE_SERIES.to_string(),
                provider: "tmdb".to_string(),
                provider_id: name.to_string(),
                title: name.to_string(),
                detailed: true,
                fetched_at: Timestamp(1),
                ..moss_catalog::TitleMetadata::default()
            };
            cat.upsert_title_metadata(&mut title).await.expect("title");
            let mut guide = moss_catalog::TitleMetadata {
                kind: moss_catalog::TITLE_EPISODE.to_string(),
                provider: "tmdb:guide".to_string(),
                provider_id: format!("{name}-g"),
                parent_id: title.id.clone(),
                title: name.to_string(),
                fetched_at: Timestamp(1),
                ..moss_catalog::TitleMetadata::default()
            };
            cat.upsert_title_metadata(&mut guide).await.expect("guide");
            let rel = format!("images/{name}.jpg");
            std::fs::write(data_dir.join(&rel), [0u8; 100]).expect("still file");
            db.query(
                "INSERT INTO images (id, owner_kind, owner_id, kind, file_path, created_at, \
                 last_viewed_at, size_bytes) VALUES (?, 'metadata', ?, 'thumb', ?, 1, ?, ?)",
            )
            .bind(format!("img-{name}"))
            .bind(guide.id.clone())
            .bind(rel)
            .bind(viewed)
            .bind(size)
            .execute(&db)
            .await
            .expect("image");
            title
        }
    };
    let old = add("old", 10, 100).await;
    let recent = add("recent", 30, 100).await;
    let middle = add("middle", 20, 100).await;
    // A title a library holds is never deleted, whatever it costs.
    let held = add("held", 1, 100).await;
    let mut library = moss_catalog::Library {
        name: "Shows".into(),
        kind: moss_catalog::KIND_SHOWS.into(),
        root_path: "/media/shows".into(),
        ..moss_catalog::Library::default()
    };
    cat.create_library(&mut library).await.expect("library");
    let mut ser = moss_catalog::Series {
        library_id: library.id.clone(),
        title: "Held".into(),
        sort_title: "held".into(),
        ..moss_catalog::Series::default()
    };
    cat.create_series(&mut ser).await.expect("series");
    cat.link_metadata(moss_catalog::OWNER_SERIES, &ser.id, &held.id, &[])
        .await
        .expect("link");

    // 300 bytes of cache (the held title does not count); no cap does nothing.
    assert_eq!(service.sweep_cache_size(0).await.expect("sweep"), 0);
    // A cap of 200 drops only the least recently used one.
    assert_eq!(service.sweep_cache_size(200).await.expect("sweep"), 1);
    assert!(cat.get_title_metadata(&old.id).await.is_err());
    cat.get_title_metadata(&middle.id).await.expect("middle");
    cat.get_title_metadata(&recent.id).await.expect("recent");
    cat.get_title_metadata(&held.id).await.expect("held");
    assert!(!data_dir.join("images/old.jpg").exists());
    assert!(data_dir.join("images/recent.jpg").exists());
    // The size the row did not record is read from the file now.
    let size: i64 = db
        .db()
        .query("SELECT size_bytes AS n FROM images WHERE id = 'img-recent'")
        .fetch_one(db.db())
        .await
        .expect("row")
        .get("n")
        .expect("size");
    assert_eq!(size, 100);
    // A cap of 1 byte drops the rest of the cache, not the held title.
    assert_eq!(service.sweep_cache_size(1).await.expect("sweep"), 2);
    cat.get_title_metadata(&held.id).await.expect("held");
    assert!(data_dir.join("images/held.jpg").exists());
}

fn photo_service(cat: &Arc<moss_catalog::Store>, data_dir: &std::path::Path) -> Service {
    Service::new(
        Arc::clone(cat) as Arc<dyn MetadataStore>,
        Vec::new(),
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service")
}

fn person_credit(id: &str, url: &str, character: &str) -> moss_catalog::Credit {
    moss_catalog::Credit {
        provider: "tmdb".into(),
        provider_id: id.into(),
        credit_id: format!("{id}-{character}"),
        name: format!("Person {id}"),
        profile_url: url.into(),
        kind: "cast".into(),
        character: character.into(),
        ..moss_catalog::Credit::default()
    }
}

async fn profile_of(cat: &moss_catalog::Store, person_id: &str) -> Option<moss_catalog::Image> {
    cat.list_images(moss_catalog::OWNER_PERSON, person_id)
        .await
        .expect("images")
        .into_iter()
        .find(|i| i.kind == moss_catalog::IMAGE_PROFILE)
}

/// Home shows a title's poster, so it must not wait for the cast photos or
/// the seasons of the title.
#[tokio::test]
async fn a_title_gets_its_art_before_its_cast_and_seasons() {
    use moss_platform::db::dbtest;
    let server = crate::testing::MediaServer::start().await;
    let db = dbtest::open_test_db().await;
    let cat = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let shows = moss_catalog::testing::show_library(&cat).await;
    let series = moss_catalog::testing::series(&cat, &shows, "Lacking", 2020).await;
    moss_catalog::testing::season(&cat, &series, 1).await;
    let films = moss_catalog::testing::library(&cat).await;
    let movie = moss_catalog::testing::movie(&cat, &films, "Dune", 2021).await;

    let image = |path: &str| {
        vec![ImageRef {
            url: format!("{}/{path}", server.url),
            ..ImageRef::default()
        }]
    };
    let cast = |id: &str| {
        Some(vec![person_credit(
            id,
            &format!("{}/png?cast{id}", server.url),
            "Lead",
        )])
    };
    let mut p = tmdb_series_provider(
        SeriesInfo {
            provider: "tmdb".into(),
            external_id: "77".into(),
            title: "Lacking".into(),
            year: 2020,
            posters: image("poster?show"),
            credits: cast("1"),
            seasons: vec![SeasonInfo {
                number: 1,
                ..SeasonInfo::default()
            }],
            ..SeriesInfo::default()
        },
        vec![(
            1,
            SeasonInfo {
                number: 1,
                posters: image("poster?season"),
                ..SeasonInfo::default()
            },
        )],
    );
    let dune = tmdb_provider(vec![MovieInfo {
        external_id: "1".into(),
        title: "Dune".into(),
        year: 2021,
        posters: image("poster?film"),
        credits: cast("2"),
        ..MovieInfo::default()
    }]);
    (p.search, p.infos) = (dune.search, dune.infos);
    let data_dir = tempfile::tempdir().expect("data dir").keep();
    let service = Service::new(
        Arc::clone(&cat) as Arc<dyn MetadataStore>,
        vec![provider(p)],
        super::ServiceConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            now: Some(Arc::new(fixed_now)),
            ..super::ServiceConfig::default()
        },
    )
    .expect("service");

    refresh_series(&service, &series.id).await.expect("series");
    refresh(&service, &movie.id).await.expect("film");
    assert_eq!(
        server.asked(),
        [
            "/poster?show",
            "/png?cast1",
            "/poster?season",
            "/poster?film",
            "/png?cast2"
        ]
    );
}

#[tokio::test]
async fn credits_store_each_photo_once_and_drop_a_cleared_one() {
    use moss_platform::db::dbtest;
    let server = crate::testing::MediaServer::start().await;
    let db = dbtest::open_test_db().await;
    let cat = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let dir = tempfile::tempdir().expect("data dir");
    let service = photo_service(&cat, dir.path());
    let photo = format!("{}/png?a", server.url);
    // One person credited twice, one without a photo.
    let credits = vec![
        person_credit("1", &photo, "First"),
        person_credit("1", &photo, "Second"),
        person_credit("2", "", "Other"),
    ];
    service
        .store_credits(moss_catalog::OWNER_MOVIE, "m1", "tmdb", &credits, &token())
        .await
        .expect("store");
    assert_eq!(server.hits(), 1, "a person credited twice is fetched once");
    let stored = cat
        .list_credits(moss_catalog::OWNER_MOVIE, "m1", "cast", 10)
        .await
        .expect("credits");
    let first = stored
        .iter()
        .find(|c| c.credit.provider_id == "1")
        .expect("person 1");
    let second = stored
        .iter()
        .find(|c| c.credit.provider_id == "2")
        .expect("person 2");
    assert!(first.has_photo);
    assert!(!second.has_photo);
    assert_eq!(first.credit.profile_url, photo);
    let image = profile_of(&cat, &first.person_id).await.expect("photo row");
    assert_eq!(image.source_url, photo);
    assert_eq!(
        image.file_path,
        format!("images/{}/profile.png", first.person_id)
    );
    let file = dir.path().join(&image.file_path);
    assert_eq!(std::fs::read(&file).expect("photo file"), b"PNG");
    assert_eq!(image.size_bytes, Some(3));

    // The same source on another title is not fetched again.
    service
        .store_credits(moss_catalog::OWNER_MOVIE, "m2", "tmdb", &credits, &token())
        .await
        .expect("again");
    assert_eq!(server.hits(), 1, "an unchanged photo is not fetched again");

    // A changed source is fetched; a cleared one loses row and file.
    let changed = format!("{}/poster", server.url);
    service
        .store_credits(
            moss_catalog::OWNER_MOVIE,
            "m1",
            "tmdb",
            &[person_credit("1", &changed, "First")],
            &token(),
        )
        .await
        .expect("changed");
    assert_eq!(server.hits(), 2);
    let image = profile_of(&cat, &first.person_id).await.expect("photo row");
    assert_eq!(
        image.file_path,
        format!("images/{}/profile.jpg", first.person_id)
    );
    assert!(
        !file.exists(),
        "the old file with another extension is gone"
    );
    let file = dir.path().join(&image.file_path);
    service
        .store_credits(
            moss_catalog::OWNER_MOVIE,
            "m1",
            "tmdb",
            &[person_credit("1", "", "First")],
            &token(),
        )
        .await
        .expect("cleared");
    assert!(profile_of(&cat, &first.person_id).await.is_none());
    assert!(!file.exists(), "the cleared photo's file is gone");
    let stored = cat
        .list_credits(moss_catalog::OWNER_MOVIE, "m1", "cast", 10)
        .await
        .expect("credits");
    assert!(!stored[0].has_photo);
}
