// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/nntp/tests/client.rs and crates/nntp/src/client.rs at aef7af05. See LICENSES/infinidysk-MIT.txt.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::TcpListener;

use super::{eventually, new_client, options, provider, slot, ARTICLE_SIZE};
use crate::nntp::metrics::{Metrics, Outcome};
use crate::nntp::{Body, BodyOpts, Client, Error, Provider, Reason, Received, Workload};
use crate::testkit::{Corpus, LoopbackServer};

async fn body(client: &Client, id: &str) -> Result<Body, Error> {
    client.body(id, Workload::Stream, BodyOpts::default()).await
}

fn port(server: &LoopbackServer) -> u16 {
    server.addr().port()
}

/// A port nothing listens on.
async fn dead_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[tokio::test]
async fn repaired_bodies_and_stat_use_no_provider_or_request_slot() {
    let server = LoopbackServer::start([]).await.unwrap();
    let (client, _) = new_client([provider(port(&server), 0)], options(2));
    client.set_repairs(Box::new(|id| {
        (id == "repair@loopback").then(|| {
            Box::pin(async {
                Ok(Some(Body {
                    data: bytes::Bytes::from_static(b"repaired"),
                    offset: 100,
                    file_size: 200,
                    part: Some(2),
                    total: Some(3),
                    name: None,
                }))
            }) as crate::nntp::RepairFuture<'_>
        })
    }));
    let available = client.free_permits();
    let at = |begin| BodyOpts {
        begin: Some(begin),
        ..BodyOpts::default()
    };
    let got = client
        .body("repair@loopback", Workload::Stream, at(100))
        .await
        .unwrap();
    assert_eq!(got.data.as_ref(), b"repaired");
    let got = client
        .hedge("repair@loopback", Workload::Stream, at(100))
        .await
        .unwrap();
    assert_eq!(got.data.as_ref(), b"repaired");
    client
        .stat("repair@loopback", Workload::Health)
        .await
        .unwrap();
    assert!(client.may_repair("repair@loopback"));
    assert!(!client.may_repair("other@loopback"));
    assert_eq!(server.body_commands() + server.stat_commands(), 0);
    assert_eq!(client.free_permits(), available);
    assert!(client
        .body("repair@loopback", Workload::Stream, at(101))
        .await
        .is_err());
}

#[tokio::test]
async fn client_fails_over_and_reports_misses_conclusively() {
    let corpus = Corpus::generate(1025, 8, ARTICLE_SIZE);
    let full = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let empty = LoopbackServer::start([]).await.unwrap();
    let dead = dead_port().await;

    let (client, recorder) = new_client(
        [
            provider(dead, 0),
            provider(port(&empty), 0),
            provider(port(&full), 1),
        ],
        options(2),
    );
    for (index, article) in corpus.articles.iter().enumerate() {
        let got = body(&client, &article.message_id).await.unwrap();
        let start = index * ARTICLE_SIZE;
        assert_eq!(got.data, corpus.data[start..start + ARTICLE_SIZE]);
    }
    client
        .stat(&corpus.articles[0].message_id, Workload::Health)
        .await
        .unwrap();
    // The dead provider's circuit is open, so a miss everywhere else is inconclusive.
    assert!(matches!(
        body(&client, "missing@test").await,
        Err(Error::Unavailable)
    ));
    let states = client.providers();
    assert!(recorder.connect_failures(dead) >= 1);
    let (reason, problem) = recorder.connect_problem(dead).expect("a connect failed");
    assert_eq!(reason, Reason::Network);
    assert!(
        problem.starts_with("Could not reach the server"),
        "{problem}"
    );
    assert!(!states[0].connected);
    assert!(
        states[0]
            .connect_error
            .as_deref()
            .is_some_and(|e| e.starts_with("Could not reach the server")),
        "{:?}",
        states[0].connect_error
    );
    assert!(states[1].connected && states[1].connect_error.is_none());
    assert_eq!(recorder.total(dead, Workload::Stream), 0);
    assert_eq!(
        recorder.attempts(port(&empty), Workload::Stream)[..3],
        [0, 9, 0]
    );
    // The health check skipped the provider that just lacked the article.
    assert_eq!(recorder.total(port(&empty), Workload::Health), 0);
    assert_eq!(client.missing_hits(), 1);
    assert_eq!(
        recorder.attempts(port(&full), Workload::Stream)[..3],
        [8, 1, 0]
    );
    assert_eq!(recorder.bytes(port(&full)), corpus.data.len() as u64);
    assert_eq!(
        recorder.attempts(port(&full), Workload::Health)[..3],
        [1, 0, 0]
    );

    let (client, recorder) = new_client(
        [provider(port(&empty), 0), provider(port(&full), 1)],
        options(2),
    );
    assert!(matches!(
        body(&client, "missing@test").await,
        Err(Error::NotFound)
    ));
    // A repeat miss is answered without asking anyone.
    let asked = || {
        recorder.total(port(&empty), Workload::Stream)
            + recorder.total(port(&full), Workload::Stream)
    };
    let before = asked();
    assert!(matches!(
        body(&client, "missing@test").await,
        Err(Error::NotFound)
    ));
    assert_eq!(asked(), before);
    assert_eq!(client.missing_hits(), 2);
    // An article the NZB never listed is missing without asking anyone.
    assert!(matches!(body(&client, "").await, Err(Error::NotFound)));
    assert_eq!(asked(), before);

    // New providers forget the misses; without providers nothing is proven missing.
    client.replace([]).unwrap();
    assert!(matches!(
        body(&client, &corpus.articles[0].message_id).await,
        Err(Error::Unavailable)
    ));
    client
        .replace([provider(port(&empty), 0), provider(port(&full), 1)])
        .unwrap();
    assert!(matches!(
        body(&client, "missing@test").await,
        Err(Error::NotFound)
    ));
    assert_eq!(asked(), before + 2, "both providers were asked again");

    client.replace([provider(port(&full), 0)]).unwrap();
    body(&client, &corpus.articles[0].message_id).await.unwrap();
    // A caller that leaves mid-request still completes exactly once, as cancelled.
    tokio::select! {
        biased;
        _ = body(&client, &corpus.articles[1].message_id) => panic!("answered on first poll"),
        () = std::future::ready(()) => {}
    }
    let attempts = || recorder.attempts(port(&full), Workload::Stream);
    eventually(Duration::from_secs(5), "the abandoned request ends", || {
        attempts()[slot(Outcome::Cancelled)] > 0
    })
    .await;
    assert_eq!(attempts()[..3], [1, 2, 1]);
    eventually(Duration::from_secs(5), "every slot is free", || {
        client.free_permits() == 4
    })
    .await;
}

/// For each article the metrics count: its size, and what [`Received`] was told by then.
#[derive(Default)]
struct Told {
    received: Arc<AtomicU64>,
    counted: Mutex<Vec<(u64, u64)>>,
}

impl Metrics for Told {
    fn request(&self, _: &str, _: Workload, _: Outcome, bytes: u32, _: Duration) {
        let told = self.received.load(Ordering::Relaxed);
        self.counted.lock().unwrap().push((bytes.into(), told));
    }
}

/// A reader is told of an article before its provider counts it. So who looks at the provider
/// first and at the reader second never misses bytes on the reader.
#[tokio::test]
async fn a_reader_is_told_of_an_article_before_its_provider_counts_it() {
    let corpus = Corpus::generate(1, 1, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let told = Arc::new(Told::default());
    let metrics = Arc::clone(&told) as Arc<dyn Metrics>;
    let client = Client::new([provider(port(&server), 0)], options(1), metrics).unwrap();
    let received = Arc::clone(&told.received);
    let opts = BodyOpts {
        received: Some(Received::new(move |bytes| {
            received.fetch_add(bytes.into(), Ordering::Relaxed);
        })),
        ..BodyOpts::default()
    };
    client
        .body(&corpus.articles[0].message_id, Workload::Stream, opts)
        .await
        .unwrap();
    let size = ARTICLE_SIZE as u64;
    assert_eq!(*told.counted.lock().unwrap(), [(size, size)]);
}

/// A provider for `server` with a warm floor.
fn kept(server: &LoopbackServer, max: usize, floor: usize) -> Provider {
    Provider {
        max_connections: max,
        min_connections: floor,
        ..provider(port(server), 0)
    }
}

async fn open_now(server: &LoopbackServer, want: usize) {
    eventually(
        Duration::from_secs(1),
        "the server sees the connections",
        || server.open_connections() == want,
    )
    .await;
}

/// Starts a read of article `index` that the server holds until released.
async fn held_read(
    client: &Arc<Client>,
    server: &LoopbackServer,
    corpus: &Corpus,
    index: usize,
) -> (
    tokio::task::JoinHandle<Result<(), Error>>,
    tokio::sync::oneshot::Sender<()>,
) {
    let id = corpus.articles[index].message_id.clone();
    let (arrived, release) = server.hold_article(&id);
    let reader = Arc::clone(client);
    let read = tokio::spawn(async move { body(&reader, &id).await.map(drop) });
    arrived.await.unwrap();
    (read, release)
}

#[tokio::test]
async fn a_removed_provider_reopens_nothing_and_closes_after_its_read() {
    let corpus = Corpus::generate(9, 2, 16 * 1024);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, _) = new_client([kept(&server, 4, 2)], options(2));
    let client = Arc::new(client);
    client.warm().await;
    open_now(&server, 2).await;
    let (read, release) = held_read(&client, &server, &corpus, 0).await;

    client.replace([]).unwrap();
    open_now(&server, 1).await;
    client.warm().await;
    open_now(&server, 1).await;
    release.send(()).unwrap();
    read.await.unwrap().unwrap();
    open_now(&server, 0).await;
    assert_eq!(server.peak_connections(), 2);
}

#[tokio::test]
async fn a_provider_removed_and_added_again_still_counts_its_old_connections() {
    let corpus = Corpus::generate(10, 2, 16 * 1024);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, _) = new_client([kept(&server, 1, 0)], options(1));
    let client = Arc::new(client);
    let (read, release) = held_read(&client, &server, &corpus, 0).await;

    client.replace([]).unwrap();
    client.replace([kept(&server, 1, 0)]).unwrap();
    let (reader, id) = (Arc::clone(&client), corpus.articles[1].message_id.clone());
    let second = tokio::spawn(async move { body(&reader, &id).await.map(drop) });
    // Time for the second read to open a connection, if the pool lets it.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let peak = server.peak_connections();

    release.send(()).unwrap();
    read.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(peak, 1, "max_connections is 1 and the old read holds it");
}

#[tokio::test]
async fn empty_provider_client_returns_unavailable_until_replaced() {
    let corpus = Corpus::generate(11, 1, 1024);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, _) = new_client([], options(1));
    assert!(matches!(
        body(&client, &corpus.articles[0].message_id).await,
        Err(Error::Unavailable)
    ));
    assert!(matches!(
        client
            .stat(&corpus.articles[0].message_id, Workload::Queue)
            .await,
        Err(Error::Unavailable)
    ));

    client.replace([kept(&server, 1, 0)]).unwrap();
    let got = body(&client, &corpus.articles[0].message_id).await.unwrap();
    assert_eq!(got.data.as_ref(), corpus.data.as_slice());
}
