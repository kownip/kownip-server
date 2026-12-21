//! The mock indexer read back with moss's own client and parsers
//! (`moss_download::indexer`), so what it sends is what moss reads.

use std::time::Duration;

use moss_download::indexer::{
    fetch_caps, fetch_results, parse_results, Caps, Feed, FetchError, IndexerRelease, Outbound,
    ParseError, Query, Trusted,
};
use moss_platform::secrets::Secret;

use super::*;

const KEY: &str = "mock-key";
/// 2025-12-17: a fixed "now" for the dates.
const ANCHOR: i64 = 1_766_000_000;

fn titles() -> Vec<IndexerTitle> {
    vec![
        IndexerTitle::movie("Batman", 1989, 268)
            .with_imdb("tt0096895")
            .with_runtime(126),
        IndexerTitle::movie("Amélie", 2001, 194).with_imdb("tt0211915"),
        IndexerTitle::movie("Ocean's Eleven", 2001, 161),
        IndexerTitle::show("Breaking Bad", 2008, 81189, &[(1, 3), (2, 2)])
            .with_tmdb(1396)
            .with_imdb("tt0903747"),
    ]
}

fn indexer() -> MockIndexer {
    MockIndexer::new_at(KEY, titles(), 7, ANCHOR)
}

async fn running() -> RunningIndexer {
    indexer().start().await
}

fn feed(base: String, key: &str) -> Feed {
    Feed {
        base_url: base,
        api_path: "/api".into(),
        api_key: Secret::new(key),
        categories: Vec::new(),
        extra_query: None,
        base_local: true,
    }
}

async fn caps_of(feed: &Feed) -> Result<Caps, FetchError> {
    fetch_caps(&Outbound::new(), feed).await
}

/// Up to ten pages of `query`, and the requests it took.
async fn search(feed: &Feed, query: &Query) -> (Result<Vec<IndexerRelease>, FetchError>, u32) {
    let caps = caps_of(feed).await.expect("caps");
    let mut calls = 0;
    let found = fetch_results(&Outbound::new(), feed, &caps, query, 10, &mut calls).await;
    (found, calls)
}

/// A plain GET of `url` (on the mock's local base), with its status, headers
/// and body.
async fn get(url: &str) -> (u16, http::HeaderMap, Vec<u8>) {
    let trusted = Trusted::of_base_url(url, true);
    let response = Outbound::new()
        .get(url, trusted.as_ref(), Duration::from_secs(60), None)
        .await
        .expect("an answer");
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let body = response.bytes().await.expect("a body").to_vec();
    (status, headers, body)
}

fn movie(imdb: Option<&str>, tmdb: Option<u32>) -> Query {
    Query::Movie {
        title: "Batman".into(),
        year: Some(1989),
        imdb_id: imdb.map(str::to_string),
        tmdb_id: tmdb,
    }
}

fn episode(season: Option<u32>, episode: Option<u32>) -> Query {
    Query::Episode {
        title: "Breaking Bad".into(),
        tvdb_id: Some(81189),
        tmdb_id: None,
        imdb_id: None,
        season,
        episode,
        absolute: None,
    }
}

// --- the catalogue -----------------------------------------------------------

#[test]
fn the_same_seed_makes_the_same_releases_and_another_seed_other_ones() {
    let a = indexer();
    let b = indexer();
    assert_eq!(a.releases(), b.releases());
    let c = MockIndexer::new_at(KEY, titles(), 8, ANCHOR);
    assert_ne!(
        a.releases().iter().map(|r| &r.name).collect::<Vec<_>>(),
        c.releases().iter().map(|r| &r.name).collect::<Vec<_>>()
    );
    // The same guids: only the choices differ.
    let mut ga: Vec<_> = a.releases().iter().map(|r| r.guid.clone()).collect();
    let mut gc: Vec<_> = c.releases().iter().map(|r| r.guid.clone()).collect();
    ga.sort();
    gc.sort();
    assert_eq!(ga, gc);
}

#[test]
fn every_title_has_its_releases_and_traps() {
    let ix = indexer();
    let of = |guid_prefix: &str| -> Vec<&MockRelease> {
        ix.releases()
            .iter()
            .filter(|r| r.guid.starts_with(guid_prefix))
            .collect()
    };
    let batman = of("m268-");
    assert_eq!(batman.len(), 13);
    for edge in [
        Edge::Proper,
        Edge::Repack,
        Edge::WrongLanguage,
        Edge::SampleOnly,
        Edge::Fake,
    ] {
        assert_eq!(batman.iter().filter(|r| r.edge == Some(edge)).count(), 1);
    }
    for r in &batman {
        assert!(r.name.starts_with("Batman.1989."), "{}", r.name);
        assert!(r.published < ANCHOR && r.published > ANCHOR - 200 * 86_400);
        match r.edge {
            // 30 to 70 MB: far below any 1080p film.
            Some(Edge::SampleOnly) => {
                assert!(r.size < 80_000_000);
                assert!(r.files[0].0.ends_with("-sample.mkv"));
            }
            Some(Edge::Fake) => assert!(r.files[0].0.ends_with(".mkv.exe")),
            Some(Edge::WrongLanguage) => {
                assert!(r.name.contains(".GERMAN.1080p."));
                assert_eq!(r.category, 2010);
                assert_eq!(r.language(), Some("German"));
            }
            _ => {
                // 80 % to 120 % of 8 to 100 MB a minute for 126 minutes.
                assert!(r.size > 126 * 8 * 800_000, "{}: {}", r.name, r.size);
                assert!(r.size < 126 * 100 * 1_200_000 + 10_000);
            }
        }
    }
    let uhd = batman.iter().find(|r| r.resolution == 2160).unwrap();
    let sd = batman.iter().find(|r| r.resolution == 480).unwrap();
    assert!(uhd.size > 4 * sd.size);
    assert!(batman.iter().any(|r| r.name.contains(".PROPER.")));
    assert!(batman.iter().any(|r| r.name.contains(".REPACK.")));

    // Accents folded, apostrophes dropped.
    assert!(of("m194-")[0].name.starts_with("Amelie.2001."));
    assert!(of("m161-")[0].name.starts_with("Oceans.Eleven.2001."));

    let show = of("s81189-");
    // Per season: 4 per episode, 4 more for E01, 1 for E02, 3 packs.
    assert_eq!(show.len(), (3 * 4 + 4 + 1 + 3) + (2 * 4 + 4 + 1 + 3));
    let packs: Vec<_> = show.iter().filter(|r| r.episode.is_none()).collect();
    assert_eq!(packs.len(), 6);
    assert!(packs.iter().all(|p| p.name.starts_with("Breaking.Bad.S0")));
    assert!(show
        .iter()
        .any(|r| r.name.starts_with("Breaking.Bad.S02E02.") && r.episode == Some(2)));
    // Later episodes are newer.
    let date = |s: u32, e: u32| {
        show.iter()
            .filter(|r| r.season == Some(s) && r.episode == Some(e) && r.edge.is_none())
            .map(|r| r.published)
            .max()
            .unwrap()
    };
    assert!(date(1, 1) < date(1, 3) && date(1, 3) < date(2, 2));
    for r in ix.releases() {
        assert_eq!(ix.release(&r.guid), Some(r));
    }
}

// --- caps and the key --------------------------------------------------------

#[tokio::test]
async fn caps_read_as_moss_reads_them_and_need_no_key() {
    let ix = running().await;
    for (base, title) in [
        (ix.newznab_url(), "kownip mock newznab"),
        (ix.torznab_url(), "kownip mock torznab"),
    ] {
        let caps = caps_of(&feed(base, "")).await.expect("caps without a key");
        assert_eq!(caps.server_title.as_deref(), Some(title));
        assert_eq!(caps.limit_max, Some(100));
        assert_eq!(caps.limit_default, Some(100));
        assert!(caps.search.supports("q"));
        for p in ["q", "imdbid", "tmdbid"] {
            assert!(caps.movie_search.supports(p), "{p}");
        }
        for p in ["q", "tvdbid", "tmdbid", "imdbid", "season", "ep"] {
            assert!(caps.tv_search.supports(p), "{p}");
        }
        let ids: Vec<u32> = caps.categories.iter().map(|c| c.id).collect();
        assert_eq!(ids, [2000, 5000]);
        let movies = &caps.categories[0];
        assert!(movies
            .subcategories
            .iter()
            .any(|c| c.id == 2040 && c.name == "HD"));
    }
    assert_eq!(ix.counters().requests_for("caps"), 2);
}

#[tokio::test]
async fn a_search_with_a_missing_or_wrong_key_gets_the_newznab_errors() {
    let ix = running().await;
    let (_, _, body) = get(&format!("{}/api?t=search", ix.newznab_url())).await;
    let missing = parse_results(&String::from_utf8_lossy(&body)).unwrap_err();
    assert!(
        matches!(&missing, ParseError::Indexer { code: 200, description } if description.contains("apikey")),
        "{missing:?}"
    );
    assert!(!missing.is_auth());

    for base in [ix.newznab_url(), ix.torznab_url()] {
        let (found, _) = search(&feed(base, "wrong"), &Query::Recent).await;
        assert_eq!(found.unwrap_err(), FetchError::Auth);
    }
    // A file link needs the key too.
    let guid = &ix.releases()[0].guid;
    let (_, _, body) = get(&format!(
        "{}/getnzb/{guid}.nzb?apikey=wrong",
        ix.newznab_url()
    ))
    .await;
    assert!(String::from_utf8_lossy(&body).contains("code=\"100\""));
    assert_eq!(ix.counters().auth_errors, 4);
}

#[tokio::test]
async fn bad_functions_and_parameters_get_their_error_codes() {
    let ix = running().await;
    let base = ix.newznab_url();
    for (query, code) in [
        ("", 200),
        ("t=music&apikey=mock-key", 202),
        ("t=search&offset=-1&apikey=mock-key", 201),
        ("t=movie&imdbid=nm12&apikey=mock-key", 201),
        ("t=search&cat=movies&apikey=mock-key", 201),
    ] {
        let (status, _, body) = get(&format!("{base}/api?{query}")).await;
        assert_eq!(status, 200);
        let error = parse_results(&String::from_utf8_lossy(&body)).unwrap_err();
        assert!(
            matches!(error, ParseError::Indexer { code: c, .. } if c == code),
            "{query}: {error:?}"
        );
    }
    let (_, _, body) = get(&format!("{base}/getnzb/nope.nzb?apikey=mock-key")).await;
    assert!(String::from_utf8_lossy(&body).contains("code=\"300\""));
}

// --- searches ----------------------------------------------------------------

#[tokio::test]
async fn a_movie_search_by_id_lists_the_film_with_every_attribute() {
    let ix = running().await;
    let f = feed(ix.newznab_url(), KEY);
    let (found, calls) = search(&f, &movie(Some("tt0096895"), Some(268))).await;
    let found = found.unwrap();
    assert_eq!(calls, 1, "one page holds them all");
    assert_eq!(found.len(), 13);
    for item in &found {
        let release = ix.release(&item.guid).expect("the guid names the release");
        assert_eq!(item.title, release.name);
        assert_eq!(item.size, Some(release.size));
        assert_eq!(item.grabs, Some(release.grabs));
        assert_eq!(item.imdb_id.as_deref(), Some("tt0096895"));
        assert_eq!(item.tmdb_id, Some(268));
        assert_eq!(item.tvdb_id, None);
        assert_eq!(item.categories, [2000, release.category]);
        assert_eq!(item.published.map(|t| t.0 / 1000), Some(release.published));
        let link = item.download_url.as_deref().unwrap();
        assert_eq!(
            link,
            format!("{}/getnzb/{}.nzb?apikey={KEY}", ix.newznab_url(), item.guid)
        );
        assert!(item
            .info_url
            .as_deref()
            .unwrap()
            .starts_with(&format!("{}/details/", ix.newznab_url())));
        assert_eq!(item.seeders, None, "Usenet has no seeders");
        let german = release.edge == Some(Edge::WrongLanguage);
        assert_eq!(item.languages == ["German"], german, "{}", item.title);
    }
    // Newest first.
    assert!(found.windows(2).all(|w| w[0].published >= w[1].published));
    // One id is enough; a wrong one finds nothing.
    let (by_tmdb, _) = search(&f, &movie(None, Some(268))).await;
    assert_eq!(by_tmdb.unwrap().len(), 13);
    let (none, _) = search(&f, &movie(None, Some(1))).await;
    assert!(none.unwrap().is_empty());
}

#[tokio::test]
async fn text_searches_match_every_word_of_the_name() {
    let ix = running().await;
    let f = feed(ix.newznab_url(), KEY);
    let text = |q: &str| Query::Text(q.into());
    let (found, _) = search(&f, &text("ocean's eleven 2001")).await;
    assert_eq!(found.unwrap().len(), 13);
    let (found, _) = search(&f, &text("Amélie")).await;
    assert_eq!(found.unwrap().len(), 13);
    let (found, _) = search(&f, &text("batman 2160p")).await;
    assert_eq!(found.unwrap().len(), 2);
    let (found, _) = search(&f, &text("Breaking Bad S01E02")).await;
    let found = found.unwrap();
    // Four plus the REPACK.
    assert_eq!(found.len(), 5);
    assert!(found.iter().all(|i| i.title.contains(".S01E02.")));
    assert!(found.iter().all(|i| i.tvdb_id == Some(81189)));
    let (found, _) = search(&f, &text("batman 1992")).await;
    assert!(found.unwrap().is_empty());
}

#[tokio::test]
async fn a_tv_search_narrows_by_season_and_episode() {
    let ix = running().await;
    let f = feed(ix.newznab_url(), KEY);
    let (found, _) = search(&f, &episode(Some(1), Some(1))).await;
    let found = found.unwrap();
    // Four plus PROPER, GERMAN, the sample and the fake; no pack.
    assert_eq!(found.len(), 8);
    assert!(found.iter().all(|i| i.title.contains(".S01E01.")));
    let (season, _) = search(&f, &episode(Some(2), None)).await;
    let season = season.unwrap();
    assert_eq!(season.len(), 2 * 4 + 4 + 1 + 3);
    assert_eq!(
        season
            .iter()
            .filter(|i| i.title.starts_with("Breaking.Bad.S02."))
            .count(),
        3
    );
    let (all, _) = search(&f, &episode(None, None)).await;
    assert_eq!(all.unwrap().len(), 36);
    // The movie function never lists a show, nor tvsearch a film.
    let (status, _, body) = get(&format!(
        "{}/api?t=tvsearch&tmdbid=268&apikey={KEY}",
        ix.newznab_url()
    ))
    .await;
    assert_eq!(status, 200);
    assert!(parse_results(&String::from_utf8_lossy(&body))
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn the_rss_list_is_every_release_newest_first_and_categories_narrow_it() {
    let ix = running().await;
    let mut f = feed(ix.newznab_url(), KEY);
    let (found, calls) = search(&f, &Query::Recent).await;
    let found = found.unwrap();
    // 3 × 13 films and 36 of the show, over one page of 100.
    assert_eq!(found.len(), 75);
    assert_eq!(calls, 1);
    let guids: Vec<&str> = found.iter().map(|i| i.guid.as_str()).collect();
    let expected: Vec<&str> = ix.releases().iter().map(|r| r.guid.as_str()).collect();
    assert_eq!(guids, expected);

    f.categories = vec![5000];
    let (tv, _) = search(&f, &Query::Recent).await;
    assert_eq!(tv.unwrap().len(), 36);
    f.categories = vec![2045, 5045];
    let (uhd, _) = search(&f, &Query::Recent).await;
    let uhd = uhd.unwrap();
    assert!(!uhd.is_empty());
    assert!(uhd.iter().all(|i| i.title.contains(".2160p.")));
}

#[tokio::test]
async fn without_extended_only_the_category_and_size_are_sent() {
    let ix = running().await;
    let (_, _, body) = get(&format!(
        "{}/api?t=movie&tmdbid=268&apikey={KEY}",
        ix.newznab_url()
    ))
    .await;
    let items = parse_results(&String::from_utf8_lossy(&body)).unwrap();
    assert_eq!(items.len(), 13);
    assert!(items
        .iter()
        .all(|i| i.size.is_some() && i.grabs.is_none() && i.tmdb_id.is_none()));
}

#[tokio::test]
async fn torznab_lists_seeders_hashes_and_magnet_links_and_serves_the_torrent() {
    let ix = running().await;
    let f = feed(ix.torznab_url(), KEY);
    let (found, _) = search(&f, &movie(Some("tt0096895"), None)).await;
    let found = found.unwrap();
    assert_eq!(found.len(), 13);
    for item in &found {
        let release = ix.release(&item.guid).unwrap();
        assert_eq!(item.seeders, Some(release.seeders));
        assert_eq!(item.peers, Some(release.seeders + release.leechers));
        assert_eq!(item.info_hash.as_deref(), Some(release.info_hash.as_str()));
        let magnet = item.magnet_url.as_deref().unwrap();
        assert_eq!(
            moss_download::info_hash_of_magnet(magnet).as_deref(),
            Some(release.info_hash.as_str())
        );
        assert_eq!(item.download_volume_factor, Some(1.0));
        assert!(item.flags.is_empty());
    }
    assert!(found.iter().any(|i| i.seeders == Some(0)), "a dead 480p");

    let item = &found[0];
    let (status, headers, body) = get(item.download_url.as_deref().unwrap()).await;
    assert_eq!(status, 200);
    assert_eq!(headers["content-type"], "application/x-bittorrent");
    assert_eq!(
        moss_download::info_hash_of_file(&body).as_deref(),
        item.info_hash.as_deref(),
        "the hash in the feed is the torrent's"
    );
    assert_eq!(ix.counters().downloads, 1);
}

#[tokio::test]
async fn the_nzb_names_its_release_and_reads_as_moss_reads_nzbs() {
    let ix = running().await;
    for edge in [None, Some(Edge::Fake), Some(Edge::SampleOnly)] {
        let release = ix
            .releases()
            .iter()
            .find(|r| r.guid.starts_with("m268-") && r.edge == edge)
            .unwrap();
        let (status, headers, body) = get(&format!(
            "{}/getnzb/{}.nzb?apikey={KEY}",
            ix.newznab_url(),
            release.guid
        ))
        .await;
        assert_eq!(status, 200);
        assert_eq!(
            headers["content-disposition"],
            format!("attachment; filename=\"{}.nzb\"", release.name)
        );
        let text = String::from_utf8(body.clone()).unwrap();
        assert!(text.contains(&format!("<meta type=\"name\">{}</meta>", release.name)));
        let segments = moss_download::engine_usenet::nzb_segments(&body).expect("a valid NZB");
        match edge {
            // The fake's only video is an .exe: nothing to check.
            Some(Edge::Fake) => {
                assert!(segments.is_empty());
                assert!(text.contains(".mkv.exe&quot;"));
            }
            _ => assert_eq!(segments.len(), 2, "the video's two segments"),
        }
    }
}

// --- paging ------------------------------------------------------------------

#[tokio::test]
async fn results_split_over_pages_and_moss_follows_them() {
    let ix = running().await;
    ix.set_behaviour(IndexerBehaviour {
        page_size: Some(10),
        ..IndexerBehaviour::default()
    });
    let f = feed(ix.newznab_url(), KEY);
    let caps = caps_of(&f).await.unwrap();
    assert_eq!(caps.limit_max, Some(10));
    let (found, calls) = search(&f, &episode(None, None)).await;
    let found = found.unwrap();
    assert_eq!(found.len(), 36);
    assert_eq!(calls, 4, "10, 10, 10 and 6");
    let mut guids: Vec<_> = found.iter().map(|i| i.guid.clone()).collect();
    guids.dedup();
    assert_eq!(guids.len(), 36);

    // A raw page past the end is empty, with the total.
    let (_, _, body) = get(&format!(
        "{}/api?t=tvsearch&tvdbid=81189&offset=30&limit=50&apikey={KEY}",
        ix.newznab_url()
    ))
    .await;
    let text = String::from_utf8_lossy(&body);
    assert_eq!(moss_download::indexer::parse_total(&text), Some(36));
    assert_eq!(parse_results(&text).unwrap().len(), 6);
    let (_, _, body) = get(&format!(
        "{}/api?t=tvsearch&tvdbid=81189&offset=40&apikey={KEY}",
        ix.newznab_url()
    ))
    .await;
    assert!(parse_results(&String::from_utf8_lossy(&body))
        .unwrap()
        .is_empty());
}

// --- behaviour knobs ---------------------------------------------------------

#[test]
fn a_behaviour_reads_from_its_file_form_and_refuses_unknown_knobs() {
    let b: IndexerBehaviour = serde_json::from_str(
        r#"{"latency_ms": 200, "jitter_ms": 50, "rate_limit": {"calls": 3, "window_secs": 60},
            "server_error_share": 0.1, "page_size": 25}"#,
    )
    .unwrap();
    assert_eq!(b.latency_ms, 200);
    assert_eq!(
        b.rate_limit,
        Some(CallLimit {
            calls: 3,
            window_secs: 60
        })
    );
    assert_eq!(b.page_size, Some(25));
    assert_eq!(b.timeout_share, 0.0);
    assert_eq!(
        serde_json::from_str::<IndexerBehaviour>("{}").unwrap(),
        IndexerBehaviour::default()
    );
    assert!(serde_json::from_str::<IndexerBehaviour>(r#"{"latency": 1}"#).is_err());
}

/// One request to the router itself, in this task: no socket, so paused
/// time moves only when every task waits on a timer. (With a real socket,
/// a paused clock can jump while a reply is still on its way.)
async fn call(ix: &MockIndexer, uri: &str) -> (http::StatusCode, http::HeaderMap, String) {
    use tower::ServiceExt as _;
    let request = http::Request::get(uri)
        .header(http::header::HOST, "127.0.0.1:18091")
        .body(axum::body::Body::empty())
        .unwrap();
    let response = router(ix.clone()).oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, String::from_utf8_lossy(&body).into_owned())
}

const CAPS_URI: &str = "/newznab/api?t=caps";

#[tokio::test(start_paused = true)]
async fn latency_delays_each_answer_by_its_fixed_part_and_some_jitter() {
    let ix = indexer();
    ix.set_behaviour(IndexerBehaviour {
        latency_ms: 2_000,
        jitter_ms: 500,
        ..IndexerBehaviour::default()
    });
    let mut waits = Vec::new();
    for _ in 0..5 {
        let started = tokio::time::Instant::now();
        let (status, _, body) = call(&ix, CAPS_URI).await;
        assert_eq!(status, 200);
        moss_download::indexer::parse_caps(&body).expect("a slow answer is still an answer");
        waits.push(started.elapsed());
    }
    for wait in &waits {
        assert!(*wait >= Duration::from_millis(2_000), "{wait:?}");
        assert!(*wait <= Duration::from_millis(2_500), "{wait:?}");
    }
    assert!(waits.windows(2).any(|w| w[0] != w[1]), "the jitter varies");
}

#[tokio::test(start_paused = true)]
async fn a_timeout_holds_the_answer_past_the_clients_wait() {
    let ix = indexer();
    ix.set_behaviour(IndexerBehaviour {
        timeout_share: 1.0,
        ..IndexerBehaviour::default()
    });
    let client_wait = moss_download::indexer::client::REQUEST_TIMEOUT;
    let started = tokio::time::Instant::now();
    assert!(
        tokio::time::timeout(client_wait, call(&ix, CAPS_URI))
            .await
            .is_err(),
        "no answer within the client's wait"
    );
    assert_eq!(started.elapsed(), client_wait);
    // Whoever waits longer gets it, at the hold.
    let started = tokio::time::Instant::now();
    let (status, _, _) = call(&ix, CAPS_URI).await;
    assert_eq!(status, 200);
    assert_eq!(started.elapsed(), TIMEOUT_HOLD);
    assert_eq!(ix.counters().timeouts, 2);
}

#[tokio::test]
async fn server_errors_are_5xx_answers() {
    let ix = running().await;
    ix.set_behaviour(IndexerBehaviour {
        server_error_share: 1.0,
        ..IndexerBehaviour::default()
    });
    let f = feed(ix.newznab_url(), KEY);
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..12 {
        match caps_of(&f).await.unwrap_err() {
            FetchError::Http(code) => {
                assert!((500..600).contains(&code));
                seen.insert(code);
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(seen.len() > 1, "{seen:?}");
    assert_eq!(ix.counters().server_errors, 12);
    // Half of them, roughly.
    ix.set_behaviour(IndexerBehaviour {
        server_error_share: 0.5,
        ..IndexerBehaviour::default()
    });
    let mut failed = 0;
    for _ in 0..40 {
        failed += u32::from(caps_of(&f).await.is_err());
    }
    assert!((10..=30).contains(&failed), "{failed}");
}

#[tokio::test(start_paused = true)]
async fn a_rate_limit_answers_429_with_the_seconds_left_in_its_window() {
    let ix = indexer();
    ix.set_behaviour(IndexerBehaviour {
        rate_limit: Some(CallLimit {
            calls: 2,
            window_secs: 600,
        }),
        ..IndexerBehaviour::default()
    });
    let retry_after = |headers: &http::HeaderMap| {
        headers[http::header::RETRY_AFTER]
            .to_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(call(&ix, CAPS_URI).await.0, 200);
    assert_eq!(call(&ix, CAPS_URI).await.0, 200);
    let (status, headers, _) = call(&ix, CAPS_URI).await;
    assert_eq!(status, 429);
    assert_eq!(retry_after(&headers), "600");
    tokio::time::advance(Duration::from_millis(249_500)).await;
    let (status, headers, _) = call(&ix, CAPS_URI).await;
    assert_eq!(status, 429);
    assert_eq!(retry_after(&headers), "351", "rounded up");
    tokio::time::advance(Duration::from_millis(350_500)).await;
    assert_eq!(call(&ix, CAPS_URI).await.0, 200, "a new window");
    let c = ix.counters();
    assert_eq!(c.rate_limited, 2);
    assert_eq!(c.requests_for("caps"), 5);
}

#[tokio::test(start_paused = true)]
async fn a_request_limit_answers_newznab_error_500() {
    let ix = indexer();
    ix.set_behaviour(IndexerBehaviour {
        request_limit: Some(CallLimit {
            calls: 1,
            window_secs: 3600,
        }),
        ..IndexerBehaviour::default()
    });
    let (_, _, body) = call(&ix, CAPS_URI).await;
    moss_download::indexer::parse_caps(&body).unwrap();
    let (status, _, body) = call(&ix, "/torznab/api?t=search&apikey=mock-key").await;
    assert_eq!(status, 200, "an error document, not an HTTP error");
    let error = parse_results(&body).unwrap_err();
    assert!(error.is_limit(), "{error:?}");
    tokio::time::advance(Duration::from_secs(3599)).await;
    let (_, _, body) = call(&ix, CAPS_URI).await;
    assert!(moss_download::indexer::parse_caps(&body)
        .unwrap_err()
        .is_limit());
    tokio::time::advance(Duration::from_secs(1)).await;
    let (_, _, body) = call(&ix, CAPS_URI).await;
    moss_download::indexer::parse_caps(&body).expect("a new window");
    assert_eq!(ix.counters().request_limited, 2);
}

#[tokio::test]
async fn an_empty_indexer_lists_nothing() {
    let ix = running().await;
    ix.set_behaviour(IndexerBehaviour {
        empty: true,
        ..IndexerBehaviour::default()
    });
    let f = feed(ix.newznab_url(), KEY);
    let (found, calls) = search(&f, &Query::Recent).await;
    assert!(found.unwrap().is_empty());
    assert_eq!(calls, 1);
    let (found, _) = search(&f, &movie(None, Some(268))).await;
    assert!(found.unwrap().is_empty());
}

#[tokio::test]
async fn malformed_answers_do_not_read() {
    let ix = running().await;
    ix.set_behaviour(IndexerBehaviour {
        malformed_share: 1.0,
        ..IndexerBehaviour::default()
    });
    let f = feed(ix.newznab_url(), KEY);
    let mut kinds = std::collections::BTreeSet::new();
    for _ in 0..12 {
        match caps_of(&f).await.unwrap_err() {
            FetchError::Parse(ParseError::Xml(_)) => kinds.insert("xml"),
            FetchError::Parse(ParseError::Unexpected(_)) => kinds.insert("html"),
            other => panic!("{other:?}"),
        };
    }
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    ix.set_behaviour(IndexerBehaviour::default());
    let caps = caps_of(&f).await.unwrap();
    ix.set_behaviour(IndexerBehaviour {
        malformed_share: 1.0,
        ..IndexerBehaviour::default()
    });
    let mut calls = 0;
    let error = fetch_results(&Outbound::new(), &f, &caps, &Query::Recent, 1, &mut calls)
        .await
        .unwrap_err();
    assert!(matches!(error, FetchError::Parse(_)), "{error:?}");
    assert_eq!(ix.counters().malformed, 13);
}

#[test]
fn a_window_counts_calls_and_starts_again_when_it_ends() {
    let limit = CallLimit {
        calls: 2,
        window_secs: 10,
    };
    let mut w = Window::default();
    let t0 = tokio::time::Instant::now();
    assert_eq!(w.hit(limit, t0), None);
    assert_eq!(w.hit(limit, t0 + Duration::from_secs(1)), None);
    assert_eq!(
        w.hit(limit, t0 + Duration::from_secs(4)),
        Some(Duration::from_secs(6))
    );
    assert_eq!(w.hit(limit, t0 + Duration::from_secs(10)), None);
}

/// The seed catalogue's titles in other scripts (`seed/base/catalogue`):
/// right to left, CJK, and emoji with a combining accent (`e` + U+0301).
const RTL: &str = "לילה בעיר";
const CJK: &str = "静かな川";
const EMOJI: &str = "Cafe\u{301} 👩\u{200d}🚀 Nights";

#[test]
fn release_names_keep_titles_in_every_script() {
    assert_eq!(scene_name(RTL), "לילה.בעיר");
    assert_eq!(scene_name(CJK), "静かな川");
    // The emoji is no letter: a separator, as punctuation is. The accent
    // written as its own character folds like a composed one.
    assert_eq!(scene_name(EMOJI), "Cafe.Nights");
    assert_eq!(scene_name("Café Nights"), "Cafe.Nights");
    // Marks of other scripts stay with their letters.
    assert_eq!(scene_name("שָׁלוֹם עוֹלָם"), "שָׁלוֹם.עוֹלָם");
    assert_eq!(scene_name("नमस्ते दुनिया"), "नमस्ते.दुनिया");
    // Spaces and punctuation are dots, as before.
    assert_eq!(
        scene_name("Cut/Paste: The \"Final\" Cut & Run"),
        "Cut.Paste.The.Final.Cut.and.Run"
    );

    let ix = MockIndexer::new_at(
        KEY,
        vec![
            IndexerTitle::movie(RTL, 2014, 990000108),
            IndexerTitle::movie(CJK, 2013, 990000109),
            IndexerTitle::movie(EMOJI, 2022, 990000110),
        ],
        7,
        ANCHOR,
    );
    for (id, title, year) in [
        ("m990000108-", "לילה.בעיר", 2014),
        ("m990000109-", "静かな川", 2013),
        ("m990000110-", "Cafe.Nights", 2022),
    ] {
        let names: Vec<&str> = ix
            .releases()
            .iter()
            .filter(|r| r.guid.starts_with(id))
            .map(|r| r.name.as_str())
            .collect();
        assert!(!names.is_empty(), "{title}: no releases");
        for name in names {
            assert!(
                name.starts_with(&format!("{title}.{year}.")),
                "{name} does not start with its title and year"
            );
        }
    }
}

#[tokio::test]
async fn text_searches_find_titles_in_other_scripts() {
    let ix = MockIndexer::new_at(
        KEY,
        vec![
            IndexerTitle::movie(RTL, 2014, 990000108),
            IndexerTitle::movie(CJK, 2013, 990000109),
            IndexerTitle::movie(EMOJI, 2022, 990000110),
        ],
        7,
        ANCHOR,
    )
    .start()
    .await;
    let f = feed(ix.newznab_url(), KEY);
    let text = |q: &str| Query::Text(q.into());
    for (q, title) in [
        ("לילה", "לילה.בעיר."),
        ("静かな川 2013", "静かな川."),
        ("café nights", "Cafe.Nights."),
    ] {
        let (found, _) = search(&f, &text(q)).await;
        let found = found.unwrap();
        assert!(!found.is_empty(), "{q}: nothing found");
        assert!(
            found.iter().all(|i| i.title.starts_with(title)),
            "{q}: {:?}",
            found.iter().map(|i| &i.title).collect::<Vec<_>>()
        );
    }
}
