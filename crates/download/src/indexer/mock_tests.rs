//! The indexer client against the mock indexer (`kownip_mocks::indexer`), for
//! each way the mock can answer. Real time over a real socket (paused time can
//! jump while a reply is on its way): a timeout is tested with the client's
//! wait cut short ([`Outbound::with_max_timeout`]).

use std::time::Duration;

use kownip_mocks::indexer::{
    CallLimit, IndexerBehaviour, IndexerTitle, MockIndexer, RunningIndexer, TIMEOUT_HOLD,
};
use moss_platform::secrets::Secret;

use super::client::REQUEST_TIMEOUT;
use super::*;

const KEY: &str = "k3y";

async fn mock() -> RunningIndexer {
    MockIndexer::new_at(
        KEY,
        vec![
            IndexerTitle::movie("Batman", 1989, 268).with_imdb("tt0096895"),
            IndexerTitle::show("Breaking Bad", 2008, 81189, &[(1, 7)]).with_tmdb(1396),
        ],
        1,
        1_766_000_000,
    )
    .start()
    .await
}

fn feed(base: String) -> Feed {
    Feed {
        base_url: base,
        api_path: "/api".into(),
        api_key: Secret::new(KEY),
        categories: vec![2000, 5000],
        extra_query: None,
        base_local: true,
    }
}

fn batman() -> Query {
    Query::Movie {
        title: "Batman".into(),
        year: Some(1989),
        imdb_id: Some("tt0096895".into()),
        tmdb_id: Some(268),
    }
}

/// Caps, then up to three pages of `query`: the result and the requests the
/// search took.
async fn ask(
    mock: &RunningIndexer,
    query: &Query,
) -> (Result<Vec<IndexerRelease>, FetchError>, u32) {
    ask_with(&Outbound::new(), mock, query).await
}

async fn ask_with(
    http: &Outbound,
    mock: &RunningIndexer,
    query: &Query,
) -> (Result<Vec<IndexerRelease>, FetchError>, u32) {
    let f = feed(mock.newznab_url());
    let caps = match fetch_caps(http, &f).await {
        Ok(caps) => caps,
        Err(e) => return (Err(e), 0),
    };
    let mut calls = 0;
    let found = fetch_results(http, &f, &caps, query, 3, &mut calls).await;
    (found, calls)
}

#[test]
fn the_mocks_held_answer_outlasts_the_clients_wait() {
    assert!(TIMEOUT_HOLD > REQUEST_TIMEOUT);
}

#[tokio::test]
async fn the_client_reads_the_mock_in_every_behaviour() {
    let mock = mock().await;
    let set = |b: IndexerBehaviour| mock.set_behaviour(b);
    let off = IndexerBehaviour::default;

    // Happy: one page, every attribute.
    let (found, calls) = ask(&mock, &batman()).await;
    let found = found.unwrap();
    assert_eq!((found.len(), calls), (13, 1));
    assert!(found.iter().all(|r| r.tmdb_id == Some(268)
        && r.imdb_id.as_deref() == Some("tt0096895")
        && r.size.is_some()
        && r.published.is_some()
        && r.grabs.is_some()));

    // Latency below the timeout: slower, same answer.
    set(IndexerBehaviour {
        latency_ms: 40,
        jitter_ms: 10,
        ..off()
    });
    let started = std::time::Instant::now();
    let (found, _) = ask(&mock, &batman()).await;
    assert_eq!(found.unwrap().len(), 13);
    assert!(
        started.elapsed() >= Duration::from_millis(80),
        "two slow calls"
    );

    // Timeout: the call fails at the client's limit, named as a timeout.
    set(IndexerBehaviour {
        timeout_share: 1.0,
        ..off()
    });
    let wait = Duration::from_millis(300);
    let started = std::time::Instant::now();
    let (found, _) = ask_with(&Outbound::new().with_max_timeout(wait), &mock, &batman()).await;
    assert_eq!(found.unwrap_err(), FetchError::Connect("timed out".into()));
    assert!(started.elapsed() >= wait);

    // 5xx.
    set(IndexerBehaviour {
        server_error_share: 1.0,
        ..off()
    });
    let (found, _) = ask(&mock, &batman()).await;
    assert!(matches!(found.unwrap_err(), FetchError::Http(500..=599)));

    // HTTP 429 after two calls: the wait it asks for is kept.
    set(IndexerBehaviour {
        rate_limit: Some(CallLimit {
            calls: 2,
            window_secs: 900,
        }),
        ..off()
    });
    let (found, _) = ask(&mock, &batman()).await;
    assert_eq!(found.unwrap().len(), 13);
    let (found, _) = ask(&mock, &batman()).await;
    assert_eq!(
        found.unwrap_err(),
        FetchError::Limited {
            retry_after: Some(900)
        }
    );

    // Newznab "request limit reached".
    set(IndexerBehaviour {
        request_limit: Some(CallLimit {
            calls: 1,
            window_secs: 3600,
        }),
        ..off()
    });
    let (found, _) = ask(&mock, &batman()).await;
    assert_eq!(
        found.unwrap_err(),
        FetchError::Limited { retry_after: None }
    );

    // Empty.
    set(IndexerBehaviour {
        empty: true,
        ..off()
    });
    let (found, calls) = ask(&mock, &Query::Recent).await;
    assert_eq!((found.unwrap().len(), calls), (0, 1));

    // Malformed.
    set(IndexerBehaviour {
        malformed_share: 1.0,
        ..off()
    });
    let (found, _) = ask(&mock, &batman()).await;
    assert!(matches!(found.unwrap_err(), FetchError::Parse(_)));

    // Pages of five: the client follows them up to its budget of three.
    set(IndexerBehaviour {
        page_size: Some(5),
        ..off()
    });
    let (found, calls) = ask(&mock, &batman()).await;
    assert_eq!((found.unwrap().len(), calls), (13, 3));
    let show = Query::Episode {
        title: "Breaking Bad".into(),
        tvdb_id: Some(81189),
        tmdb_id: None,
        imdb_id: None,
        season: Some(1),
        episode: None,
        absolute: None,
    };
    let (found, calls) = ask(&mock, &show).await;
    assert_eq!((found.unwrap().len(), calls), (15, 3), "the budget ends it");
}
