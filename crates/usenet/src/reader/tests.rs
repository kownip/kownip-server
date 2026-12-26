// Derived from InfiniDysk (MIT), https://github.com/infinidysk/infinidysk crates/stream/tests/reader.rs at aef7af05. See LICENSES/infinidysk-MIT.txt.
//! Readers against loopback NNTP servers.

use std::io::SeekFrom;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt as _;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;

use super::{
    BlockingReader, Budget, Cache, Fault, Filler, Gaps, ReaderOpts, SegmentReader, Stage,
    MIN_HEDGE_DELAY,
};
use crate::layout::Layout;
use crate::nntp::Client;
use crate::testkit::{self, Corpus, LoopbackServer};

const ARTICLE_SIZE: usize = 16 * 1024;
const MISSING: usize = 5;

fn setup(corpus: &Corpus, servers: &[&LoopbackServer]) -> (Arc<Client>, Arc<Layout>) {
    setup_timed(corpus, servers, Duration::from_secs(5))
}

fn setup_timed(
    corpus: &Corpus,
    servers: &[&LoopbackServer],
    timeout: Duration,
) -> (Arc<Client>, Arc<Layout>) {
    let article_size = corpus.data.len() / corpus.articles.len();
    (
        testkit::client_timed(servers, 4, timeout),
        testkit::layout(&corpus.articles, corpus.data.len(), article_size),
    )
}

fn budget() -> Budget {
    Budget::new(64 << 20)
}

/// Playback with up to `window` segments in flight. It does not hedge: these tests count
/// requests, and on a slow machine a hedge comes due on the real clock. The hedge has tests
/// of its own, on a paused clock ([`hedging`]).
fn playback(window: usize) -> ReaderOpts {
    ReaderOpts {
        max_ahead: window,
        initial_ahead: 8.min(window),
        hedge: false,
        ..ReaderOpts::playback()
    }
}

async fn until(within: Duration, what: &str, mut done: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + within;
    while !done() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "never happened: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn reads_and_seeks_across_segments_filling_missing_ones() {
    let corpus = Corpus::generate(1025, 24, ARTICLE_SIZE);
    let mut served = corpus.articles.clone();
    served.remove(MISSING);
    let server = LoopbackServer::start(served).await.unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let mut expected = corpus.data.clone();
    expected[MISSING * ARTICLE_SIZE..(MISSING + 1) * ARTICLE_SIZE].fill(0);

    let mut reader = SegmentReader::new(client, layout, playback(8), budget());
    let mut all = Vec::new();
    reader.read_to_end(&mut all).await.unwrap();
    assert!(all == expected, "sequential read");

    // Backwards out of the window, forwards inside it, far forwards, from the end.
    for (seek, len) in [
        (
            SeekFrom::Start(2 * ARTICLE_SIZE as u64 + 7),
            3 * ARTICLE_SIZE,
        ),
        (SeekFrom::Current(i64::try_from(ARTICLE_SIZE).unwrap()), 100),
        (SeekFrom::Start(20 * ARTICLE_SIZE as u64 - 1), 2),
        (SeekFrom::End(-100), 100),
    ] {
        let pos = usize::try_from(reader.seek(seek).await.unwrap()).unwrap();
        let mut buf = vec![0; len];
        reader.read_exact(&mut buf).await.unwrap();
        assert!(buf == expected[pos..pos + len], "read at {pos}");
    }
    assert_eq!(reader.read(&mut [0; 8]).await.unwrap(), 0, "end of file");

    for opts in [ReaderOpts::probe(), ReaderOpts::download()] {
        let (client, layout) = setup(&corpus, &[&server]);
        let mut strict = SegmentReader::new(client, layout, opts, budget());
        let mut head = vec![0; MISSING * ARTICLE_SIZE];
        strict.read_exact(&mut head).await.unwrap();
        assert_eq!(head, corpus.data[..head.len()]);
        assert!(
            strict.read(&mut [0; 8]).await.is_err(),
            "strict reads fail instead of filling"
        );
    }

    let (client, layout) = setup(&corpus, &[&server]);
    let opts = playback(8).with_filler(Filler::Ts188);
    let mut ts = SegmentReader::new(client, layout, opts, budget());
    let mut all = Vec::new();
    ts.read_to_end(&mut all).await.unwrap();
    let gap = MISSING * ARTICLE_SIZE;
    assert_eq!(
        all[gap..gap + ARTICLE_SIZE],
        Filler::Ts188.fill(gap as u64, ARTICLE_SIZE),
        "null packets on the file's packet grid"
    );
    assert_eq!(all[..gap], corpus.data[..gap]);
}

#[tokio::test]
async fn known_holes_skip_providers_and_too_many_in_a_row_fail() {
    let corpus = Corpus::generate(1025, 12, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let gaps = Arc::new(Gaps::default());
    gaps.refresh([3, 4].into(), false);
    let (client, layout) = setup(&corpus, &[&server]);
    let mut reader =
        SegmentReader::new(client, layout, playback(8), budget()).with_gaps(Arc::clone(&gaps));
    let mut all = Vec::new();
    reader.read_to_end(&mut all).await.unwrap();
    assert_eq!(server.body_commands(), 10, "known holes are not requested");
    assert!(all[3 * ARTICLE_SIZE..5 * ARTICLE_SIZE]
        .iter()
        .all(|&b| b == 0));

    gaps.refresh([3, 4, 5].into(), false);
    let (client, layout) = setup(&corpus, &[&server]);
    let mut reader = SegmentReader::new(client, layout, playback(8), budget()).with_gaps(gaps);
    assert!(reader.read_to_end(&mut Vec::new()).await.is_err());
}

#[tokio::test]
async fn readers_share_fetches_and_reread_from_the_cache() {
    let corpus = Corpus::generate(1025, 12, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let cache = Arc::new(Cache::new(64 * ARTICLE_SIZE as u64));

    let read = || {
        let mut reader = SegmentReader::new(
            Arc::clone(&client),
            Arc::clone(&layout),
            playback(8),
            budget(),
        )
        .with_cache(Arc::clone(&cache));
        async move {
            let mut all = Vec::new();
            reader.read_to_end(&mut all).await.unwrap();
            all
        }
    };
    let (a, b) = tokio::join!(read(), read());
    assert!(a == corpus.data && b == corpus.data, "concurrent readers");
    assert_eq!(server.body_commands(), 12, "one request per segment");
    assert!(read().await == corpus.data, "cached reread");
    assert_eq!(server.body_commands(), 12, "reread from memory");
    let stats = cache.stats();
    assert_eq!((stats.misses, stats.memory_hits + stats.joined), (12, 24));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn blocking_reads_return_exact_bytes_and_stop_when_cancelled() {
    let corpus = Corpus::generate(1025, 24, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let reader = SegmentReader::new(client, layout, ReaderOpts::playback(), budget());
    let mut blocking = BlockingReader::new(reader, tokio::runtime::Handle::current());
    let data = corpus.data.clone();
    tokio::task::spawn_blocking(move || {
        let cancel = CancellationToken::new();
        for (offset, len) in [
            (0, 100),
            (5 * ARTICLE_SIZE - 3, 2 * ARTICLE_SIZE),
            (data.len() - 10, 64),
        ] {
            let mut buf = vec![0; len];
            let n = blocking.read_at(offset as u64, &mut buf, &cancel).unwrap();
            assert_eq!(n, len.min(data.len() - offset));
            assert_eq!(buf[..n], data[offset..offset + n]);
        }
        cancel.cancel();
        let error = blocking.read_at(0, &mut [0; 8], &cancel).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    })
    .await
    .unwrap();

    let hanging = LoopbackServer::start_hanging(corpus.articles.clone(), 0, 0, Duration::ZERO)
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&hanging]);
    let reader = SegmentReader::new(client, layout, ReaderOpts::playback(), budget());
    let mut blocking = BlockingReader::new(reader, tokio::runtime::Handle::current());
    let cancel = CancellationToken::new();
    let read = tokio::task::spawn_blocking({
        let cancel = cancel.clone();
        move || blocking.read_at(0, &mut [0; 8], &cancel)
    });
    until(
        Duration::from_secs(5),
        "the read reaches the server",
        || hanging.open_connections() > 0,
    )
    .await;
    cancel.cancel();
    let error = tokio::time::timeout(Duration::from_secs(1), read)
        .await
        .expect("a cancelled read returns at once")
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
}

#[tokio::test]
async fn flight_rechecks_memory_under_inflight_lock_without_duplicate_fetch() {
    use super::cache::{FlightLookup, Kind};
    use crate::nntp::{BodyOpts, Workload};
    use bytes::Bytes;

    let corpus = Corpus::generate(77, 1, ARTICLE_SIZE);
    let article = &corpus.articles[0];
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, _) = setup(&corpus, &[&server]);
    let cache = Arc::new(Cache::new(4 * ARTICLE_SIZE as u64));

    // Simulate Flight 1 finishing (inserting into memory and dropping Landing)
    // after Reader 2 missed the lock-free check in `Cache::body` and before
    // Reader 2 acquired `inflight.lock()` inside `Cache::start`.
    let expected = Bytes::from(corpus.data.clone());
    cache.insert(&article.message_id, expected.clone());

    match cache.start(
        &client,
        &article.message_id,
        Workload::Stream,
        Kind::Fetch,
        BodyOpts::default(),
        None,
    ) {
        FlightLookup::Hit(got) => assert_eq!(got, expected),
        FlightLookup::Join(..) => panic!("unexpected in-flight join"),
        FlightLookup::Start(_) => panic!("flight started a duplicate fetch for cached article"),
    }

    assert_eq!(server.body_commands(), 0, "no NNTP BODY command issued");
    let stats = cache.stats();
    assert_eq!(stats.misses, 0);
    assert_eq!(stats.memory_hits, 1);
    assert_eq!(stats.bytes_served, expected.len() as u64);

    // Concurrent `Cache::body` calls on an uncached held article share one NNTP fetch.
    let cache = Arc::new(Cache::new(4 * ARTICLE_SIZE as u64));
    let (arrived, release) = server.hold_article(&article.message_id);
    let f1 = tokio::spawn({
        let cache = Arc::clone(&cache);
        let client = Arc::clone(&client);
        let id = article.message_id.clone();
        async move {
            cache
                .body(&client, &id, Workload::Stream, BodyOpts::default(), None)
                .await
                .unwrap()
        }
    });
    arrived.await.unwrap();
    let f2 = cache.body(
        &client,
        &article.message_id,
        Workload::Stream,
        BodyOpts::default(),
        None,
    );
    let f3 = cache.body(
        &client,
        &article.message_id,
        Workload::Stream,
        BodyOpts::default(),
        None,
    );
    let _ = release.send(());
    let (r1, r2, r3) = tokio::join!(f1, f2, f3);
    assert_eq!(r1.unwrap(), expected);
    assert_eq!(r2.unwrap(), expected);
    assert_eq!(r3.unwrap(), expected);
    assert_eq!(server.body_commands(), 1, "at most one NNTP BODY command");
}

#[tokio::test]
async fn a_strict_read_reports_the_segment_it_fails_on() {
    let corpus = Corpus::generate(1026, 8, ARTICLE_SIZE);
    let mut served = corpus.articles.clone();
    served.remove(MISSING);
    let server = LoopbackServer::start(served).await.unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let reported = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = Arc::clone(&reported);
    let mut reader = SegmentReader::new(client, layout, ReaderOpts::download(), budget())
        .with_report(Arc::new(move |index, fault| {
            sink.lock().unwrap().push((index, fault));
        }));

    assert!(reader.read_to_end(&mut Vec::new()).await.is_err());
    assert_eq!(*reported.lock().unwrap(), [(MISSING, Fault::Missing)]);
    assert_eq!(reader.segments_read(), MISSING as u64, "the five before it");
}

#[tokio::test]
async fn a_reader_that_let_go_of_its_read_ahead_reads_on_from_where_it_stood() {
    let corpus = Corpus::generate(1027, 8, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let budget = budget();
    let mut reader = SegmentReader::new(client, layout, ReaderOpts::download(), budget.clone());

    let mut head = vec![0; 3 * ARTICLE_SIZE];
    reader.read_exact(&mut head).await.unwrap();
    assert!(head == corpus.data[..3 * ARTICLE_SIZE]);
    assert_eq!(reader.segments_read(), 3);

    reader.release_ahead();
    // The read-ahead held budget; letting go gives it back. Only the segment the
    // reader stands in stays held, which the rest of the budget being free at once shows.
    let all = tokio::time::timeout(
        Duration::from_secs(5),
        budget
            .semaphore
            .acquire_many(budget.capacity() - ARTICLE_SIZE as u32),
    )
    .await
    .expect("the read-ahead let go of the budget")
    .unwrap();
    drop(all);

    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).await.unwrap();
    assert!(rest == corpus.data[3 * ARTICLE_SIZE..]);
    assert_eq!(reader.segments_read(), 8);
}

/// The read-ahead of a playback reader grows with what it reads: one that stops
/// after a short read (a playlist's, an index's, a seek away) has asked the
/// provider for the opening window plus about what it read, not the whole window;
/// one that reads on has the whole window, so steady playback keeps its rate.
#[tokio::test]
async fn playback_read_ahead_grows_with_what_the_reader_read() {
    const READ: usize = 10;
    let opts = playback(64);
    let corpus = Corpus::generate(17, 4 * opts.max_ahead, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let mut reader = SegmentReader::new(client, layout, opts, budget());
    assert_eq!(reader.ahead(), opts.initial_ahead, "a fresh reader");

    let mut head = vec![0; READ * ARTICLE_SIZE];
    reader.read_exact(&mut head).await.unwrap();
    assert!(head == corpus.data[..head.len()]);
    // It stands at most on segment READ, having moved past at most READ
    // segments: its window ahead of it is the opening one plus those.
    let scheduled = reader.next;
    assert!(
        scheduled <= READ + opts.initial_ahead + READ,
        "scheduled {scheduled} segments after reading {READ}"
    );
    until(
        Duration::from_secs(5),
        "the scheduled fetches arrive",
        || server.body_commands() >= scheduled,
    )
    .await;
    assert_eq!(
        server.body_commands(),
        scheduled,
        "asked the provider for more than the reader scheduled"
    );
    assert!(
        scheduled < opts.max_ahead,
        "a short read must not open the whole window ({scheduled})"
    );

    let mut rest = vec![0; opts.max_ahead * ARTICLE_SIZE];
    reader.read_exact(&mut rest).await.unwrap();
    assert_eq!(reader.ahead(), opts.max_ahead, "a reader that reads on");
    assert_eq!(reader.next - reader.head, opts.max_ahead);
}

/// Provider requests for each of `articles`, in order.
fn requests(server: &LoopbackServer, articles: &[testkit::Article]) -> Vec<usize> {
    articles
        .iter()
        .map(|article| server.body_commands_for(&article.message_id))
        .collect()
}

/// A reader at the head of a file seeks to its end with its opening read-ahead in
/// flight, as vod's parse of a Matroska file does on the way to its Cues; the next reader
/// reads the head. What the provider was already sending lands in the cache and is
/// asked for once; what was not yet sent is not asked for until a reader wants it.
/// Before, the seek dropped the fetches on the wire and the next reader asked again for
/// each: a cold start fetched its first articles twice or more.
#[tokio::test]
async fn a_fetch_the_provider_is_sending_outlives_a_seek_away() {
    const ARTICLES: usize = 16;
    const SENT: std::ops::Range<usize> = 1..4;
    let corpus = Corpus::generate(1029, ARTICLES, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let cache = Arc::new(Cache::new((ARTICLES * ARTICLE_SIZE) as u64));
    let held: Vec<_> = SENT
        .map(|index| server.hold_article(&corpus.articles[index].message_id))
        .collect();
    // Room for the head and `SENT`: the rest of the opening window waits for budget.
    let mut parse = SegmentReader::new(
        Arc::clone(&client),
        Arc::clone(&layout),
        playback(8),
        Budget::new(SENT.end * ARTICLE_SIZE),
    )
    .with_cache(Arc::clone(&cache));

    read_article(&mut parse, &corpus.data, 0).await;
    let mut released = Vec::new();
    for (arrived, release) in held {
        arrived.await.unwrap();
        released.push(release);
    }
    read_article(&mut parse, &corpus.data, ARTICLES - 1).await;
    // The seek freed the room of the head. The next article of the old read-ahead does not
    // take it: its request would go before the one of the seek, on the only idle connection.
    let asked = requests(&server, &corpus.articles);
    assert_eq!(
        asked[SENT.end..ARTICLES - 1],
        [0; ARTICLES - 1 - SENT.end],
        "asked for after the seek away: {asked:?}"
    );
    for release in released {
        release.send(()).unwrap();
    }
    let mut play =
        SegmentReader::new(client, layout, playback(8), budget()).with_cache(Arc::clone(&cache));
    let mut head = vec![0; 8 * ARTICLE_SIZE];
    play.read_exact(&mut head).await.unwrap();
    assert!(head == corpus.data[..head.len()]);

    let asked = requests(&server, &corpus.articles);
    assert_eq!(
        asked[..8],
        [1; 8],
        "each article of the head once: {asked:?}"
    );
}

/// A seek while the old place is still read ahead: what the new read waits for goes
/// before every request not sent yet, whether nobody asked for it before or the reader at
/// the old place already has it queued.
#[tokio::test]
async fn what_a_read_waits_for_goes_before_read_ahead() {
    const ARTICLES: usize = 48;
    // One connection, 4 requests deep: 1 to 4 are sent, 5 to 8 wait for a slot.
    const SENT: usize = 5;
    const WINDOW: usize = 9;
    for target in [WINDOW - 1, 40] {
        let (data, posted, layout) = posted("film", 2701, ARTICLES);
        let server = LoopbackServer::start(posted.clone()).await.unwrap();
        let client = testkit::client(&[&server], 1);
        let cache = Arc::new(Cache::new((ARTICLES * ARTICLE_SIZE) as u64));
        let reader = || {
            SegmentReader::new(
                Arc::clone(&client),
                Arc::clone(&layout),
                playback(16),
                budget(),
            )
            .with_cache(Arc::clone(&cache))
        };
        let (stuck, go_on) = server.hold_article(&posted[1].message_id);
        let mut old = reader();
        read_article(&mut old, &data, 0).await;
        stuck.await.unwrap();

        let (asked, answer) = server.hold_article(&posted[target].message_id);
        let mut new = reader();
        let read = tokio::spawn(async move { read_article(&mut new, &data, target).await });
        for _ in 0..32 {
            tokio::task::yield_now().await;
        }
        go_on.send(()).unwrap();
        asked.await.unwrap();
        assert_eq!(
            fetched(&server, &posted, SENT..WINDOW - 1),
            0,
            "article {target} went before the read-ahead of the old place"
        );
        answer.send(()).unwrap();
        read.await.unwrap();
        drop(old);
    }
}

/// The player left a film after it read far into it: the reader at the old place gives up
/// the read-ahead no provider was asked for, and what it has holds no room that the reader
/// at the new place needs. It can still read on. A reader that only opened the file keeps
/// its short window.
#[tokio::test]
async fn a_reader_left_behind_asks_for_no_more_and_holds_no_room() {
    const ARTICLE: usize = 512 << 10;
    const ARTICLES: usize = 40;
    const WINDOW: usize = 8;
    // One connection, 4 requests deep.
    const DEPTH: usize = 4;
    for (read, left) in [(4, false), (12, true)] {
        let corpus = Corpus::generate(2703, ARTICLES, ARTICLE);
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let client = testkit::client(&[&server], 1);
        let layout = testkit::layout(&corpus.articles, corpus.data.len(), ARTICLE);
        let cache = Arc::new(Cache::new((12 * ARTICLE) as u64));
        let reader = || {
            let opts = ReaderOpts {
                initial_ahead: 2,
                ..playback(WINDOW)
            };
            SegmentReader::new(Arc::clone(&client), Arc::clone(&layout), opts, budget())
                .with_cache(Arc::clone(&cache))
        };
        // All that it reads arrives before the next article is held: two requests can reach
        // the connection in the other order, and then the read would wait behind the held one.
        let mut old = reader();
        old.set_end((read * ARTICLE) as u64);
        let mut buf = vec![0; read * ARTICLE];
        old.read_exact(&mut buf).await.unwrap();
        let (stuck, go_on) = server.hold_article(&corpus.articles[read].message_id);
        old.set_end(corpus.data.len() as u64);
        assert!(
            old.read(&mut [0]).now_or_never().is_none(),
            "nothing is there to read"
        );
        stuck.await.unwrap();

        let window = old.pending.len();
        old.stop_ahead();
        assert!(window > DEPTH, "some of it is not sent yet");
        if !left {
            assert_eq!(old.pending.len(), window);
            continue;
        }
        let stages: Vec<_> = (old.pending.iter())
            .map(|fetch| fetch.stage.as_ref().map(|stage| stage.borrow().stage))
            .collect();
        // One that went before the held article is answered, and is no longer on the connection.
        let answered = (stages.iter().flatten())
            .filter(|stage| **stage == Stage::Done)
            .count();
        assert!(stages.len() <= DEPTH + answered, "what is sent: {stages:?}");
        go_on.send(()).unwrap();
        let mut new = reader();
        let place = 24..36;
        new.set_end((place.end * ARTICLE) as u64);
        new.seek(SeekFrom::Start((place.start * ARTICLE) as u64))
            .await
            .unwrap();
        let mut buf = vec![0; place.len() * ARTICLE];
        new.read_exact(&mut buf).await.unwrap();
        let ahead = &corpus.articles[read..read + WINDOW];
        let asked: usize = requests(&server, ahead).iter().sum();
        assert!(asked <= DEPTH + answered, "{asked} asked for ahead");
        let there = requests(&server, &corpus.articles[place]);
        assert!(there.iter().all(|&n| n == 1), "no room for it: {there:?}");

        let mut buf = vec![0; 2 * ARTICLE];
        old.read_exact(&mut buf).await.unwrap();
        assert!(
            buf == corpus.data[read * ARTICLE..][..buf.len()],
            "reads on"
        );
    }
}

/// A reader that leaves gives up the fetches whose request is not sent yet, and only those.
/// One on a connection, and one answered whose body is not in the cache yet, go on: the next
/// reader would ask for them again. One that could be sent at the moment the reader leaves
/// is not sent any more.
#[tokio::test]
async fn a_fetch_is_given_up_only_before_its_request_is_sent() {
    use super::{unless_left, Step};
    use tokio::sync::{watch, Notify};

    for (stage, given_up) in [
        (Stage::Queued, true),
        (Stage::Permit, true),
        (Stage::Connection, true),
        (Stage::Pipeline, false),
        (Stage::Reply, false),
        (Stage::Transfer, false),
        (Stage::Done, false),
    ] {
        let (tx, rx) = watch::channel(Step::default());
        let (moves, lands, left) = (Notify::new(), Notify::new(), Notify::new());
        let fetch = async {
            moves.notified().await;
            tx.send_modify(|step| *step = step.to(stage));
            lands.notified().await;
            Ok(())
        };
        let mut task = std::pin::pin!(unless_left(fetch, &left, &rx));
        moves.notify_one();
        assert!(futures_util::poll!(&mut task).is_pending());
        left.notify_one();
        assert_eq!(
            futures_util::poll!(&mut task).is_ready(),
            given_up,
            "{stage:?}"
        );
        if !given_up {
            lands.notify_one();
            task.await.unwrap();
        }
    }
}

/// A read asks at once for every article it takes, also when they are more than the
/// opening window: here 12 articles with the first one held back.
#[tokio::test]
async fn a_read_asks_for_all_its_articles_at_once() {
    const READ: usize = 12;
    let (data, posted, layout) = posted("film", 2702, 32);
    let server = LoopbackServer::start(posted.clone()).await.unwrap();
    // A connection each, so the held one keeps no other back.
    let client = testkit::client(&[&server], READ);
    let mut reader = SegmentReader::new(client, layout, playback(32), budget());
    let (held, go_on) = server.hold_article(&posted[0].message_id);
    let read = tokio::spawn(async move {
        let mut buf = vec![0; READ * ARTICLE_SIZE];
        reader.read_exact(&mut buf).await.unwrap();
        assert!(buf == data[..buf.len()]);
    });
    held.await.unwrap();
    until(Duration::from_secs(5), "all of the read asked for", || {
        fetched(&server, &posted, 0..READ) == READ
    })
    .await;
    go_on.send(()).unwrap();
    read.await.unwrap();
}

/// The remux steps back at each segment to re-read its start: by about 325 KB at
/// 2.4 Mbit/s and up to 2.3 MB at 16 Mbit/s, measured on its reads. With production-sized
/// articles (700 KiB) the short one lands in the segment held from before, and the long
/// one reads a few segments again, from the cache, in front of the read-ahead.
#[tokio::test]
async fn the_remux_stepping_back_asks_for_no_article_again() {
    const ARTICLE: usize = 700 << 10;
    const ARTICLES: usize = 16;
    const HELD: usize = 9;
    let corpus = Corpus::generate(1030, ARTICLES, ARTICLE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let cache = Arc::new(Cache::new((ARTICLES * ARTICLE) as u64));
    let (arrived, release) = server.hold_article(&corpus.articles[HELD].message_id);
    let mut remux =
        SegmentReader::new(client, layout, playback(64), budget()).with_cache(Arc::clone(&cache));
    let read = |at: u64, len: usize| {
        let at = usize::try_from(at).unwrap();
        corpus.data[at..at + len].to_vec()
    };

    let mut buf = vec![0; 6 * ARTICLE + 100_000];
    remux.read_exact(&mut buf).await.unwrap();
    assert!(buf == corpus.data[..buf.len()]);
    arrived.await.unwrap();
    for back in [325_000, 2_300_000] {
        let to = remux.seek(SeekFrom::Current(-back)).await.unwrap();
        let mut again = vec![0; 200_000];
        remux.read_exact(&mut again).await.unwrap();
        assert!(again == read(to, again.len()), "stepped back {back}");
    }
    release.send(()).unwrap();
    let mut rest = Vec::new();
    remux.read_to_end(&mut rest).await.unwrap();

    let asked = requests(&server, &corpus.articles);
    assert_eq!(asked, [1; ARTICLES], "each article once: {asked:?}");
}

/// The remux reads each segment of the film in one go, a second of film past its end, and
/// starts the next one back where that one's film ends. Those steps back keep the
/// read-ahead, with and without a cache: it reaches a whole window past the reader as it
/// does for one that never steps back. Before, each was a seek away: it dropped the
/// fetches not on the wire yet and opened a new window, 8 articles long.
#[tokio::test]
async fn the_remux_stepping_back_keeps_its_read_ahead() {
    const SEGMENT: usize = 20;
    const BACK: usize = 6;
    const SEGMENTS: usize = 6;
    let opts = playback(64);
    let read = SEGMENTS * SEGMENT + BACK;
    let corpus = Corpus::generate(1031, read + 2 * opts.max_ahead, ARTICLE_SIZE);
    for cached in [true, false] {
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let (client, layout) = setup(&corpus, &[&server]);
        let mut remux = SegmentReader::new(client, layout, opts, budget());
        if cached {
            remux = remux.with_cache(Arc::new(Cache::new(corpus.data.len() as u64)));
        }
        for segment in 0..SEGMENTS {
            let at = segment * SEGMENT * ARTICLE_SIZE;
            remux.seek(SeekFrom::Start(at as u64)).await.unwrap();
            let mut buf = vec![0; (SEGMENT + BACK) * ARTICLE_SIZE];
            remux.read_exact(&mut buf).await.unwrap();
            assert!(buf == corpus.data[at..at + buf.len()], "segment {segment}");
        }
        // The reader is done with every article before `read`.
        let reached = read + opts.max_ahead;
        until(
            Duration::from_secs(5),
            "the read-ahead reaches a whole window past the reader",
            || requests(&server, &corpus.articles)[read..reached] == [1; 64],
        )
        .await;
        let asked = requests(&server, &corpus.articles);
        assert_eq!(
            asked[reached..].iter().sum::<usize>(),
            0,
            "and no further: {asked:?}"
        );
        if cached {
            assert_eq!(asked[..read], vec![1; read], "each article once");
        }

        // Back to the start of the film, further than the window is long, is a seek away.
        read_article(&mut remux, &corpus.data, 0).await;
        assert_eq!(remux.ahead(), opts.initial_ahead + 1, "a new window");
    }
}

/// A file of `articles` articles posted as `prefix`, and its layout.
fn posted(
    prefix: &str,
    seed: u64,
    articles: usize,
) -> (Vec<u8>, Vec<testkit::Article>, Arc<Layout>) {
    let data = Corpus::generate(seed, articles, ARTICLE_SIZE).data;
    let posted = testkit::post(prefix, prefix, &data, ARTICLE_SIZE);
    let layout = testkit::layout(&posted, data.len(), ARTICLE_SIZE);
    (data, posted, layout)
}

/// Reads article `index` of `data` with `reader`, from wherever it stands.
async fn read_article(reader: &mut SegmentReader, data: &[u8], index: usize) {
    let at = index * ARTICLE_SIZE;
    reader.seek(SeekFrom::Start(at as u64)).await.unwrap();
    let mut buf = vec![0; ARTICLE_SIZE];
    reader.read_exact(&mut buf).await.unwrap();
    assert!(buf == data[at..at + ARTICLE_SIZE], "article {index}");
}

/// Provider requests for `articles[range]`.
fn fetched(
    server: &LoopbackServer,
    articles: &[testkit::Article],
    range: std::ops::Range<usize>,
) -> usize {
    articles[range]
        .iter()
        .map(|article| server.body_commands_for(&article.message_id))
        .sum()
}

/// What the cache holds for a remux and a transcode reading one film: a 16-article gap
/// between them, each with an 8-article read-ahead, in a cache of 64 articles.
const GAP: usize = 16;
const CACHE_ARTICLES: usize = 64;

/// Two readers of one file `GAP` articles apart (a remux and a transcode's ffmpeg reading
/// the same film), the leader at `range`, the other following: a step each, in turn.
/// `step` runs after each, for a reader of another file.
async fn play_two(
    lead: &mut SegmentReader,
    trail: &mut SegmentReader,
    data: &[u8],
    range: std::ops::Range<usize>,
    mut step: impl FnMut(usize) -> futures_util::future::BoxFuture<'static, ()>,
) {
    for at in range.start..range.end + GAP {
        if at < range.end {
            read_article(lead, data, at).await;
        }
        if at >= range.start + GAP {
            read_article(trail, data, at - GAP).await;
        }
        step(at).await;
    }
}

/// Two readers of one file, the second `GAP` articles behind, play it through: eight
/// times the cache, with a third reader on another file at the same time. Each article
/// is fetched once, and the memory stays within its bound. Before, the cache admitted
/// new bodies to a probation area of 3% of its size once full, and every article from
/// there on was fetched twice: the second reader came back for what the first had read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_readers_of_one_file_fetch_each_article_once_over_a_long_play() {
    const ARTICLES: usize = 8 * CACHE_ARTICLES;
    let (film, film_posted, film_layout) = posted("film", 31, ARTICLES);
    let (other, other_posted, other_layout) = posted("other", 32, ARTICLES);
    let server = LoopbackServer::start(film_posted.iter().chain(&other_posted).cloned())
        .await
        .unwrap();
    let client = testkit::client(&[&server], 4);
    let capacity = (CACHE_ARTICLES * ARTICLE_SIZE) as u64;
    let cache = Arc::new(Cache::new(capacity));
    let open = |layout: &Arc<Layout>| {
        SegmentReader::new(
            Arc::clone(&client),
            Arc::clone(layout),
            playback(8),
            budget(),
        )
        .with_cache(Arc::clone(&cache))
    };
    let (mut remux, mut transcode) = (open(&film_layout), open(&film_layout));
    let alone = Arc::new(tokio::sync::Mutex::new(open(&other_layout)));
    let other = Arc::new(other);

    play_two(&mut transcode, &mut remux, &film, 0..ARTICLES, |at| {
        let (alone, other) = (Arc::clone(&alone), Arc::clone(&other));
        Box::pin(async move {
            if at < ARTICLES {
                read_article(&mut *alone.lock().await, &other, at).await;
            }
        })
    })
    .await;

    let twice = fetched(&server, &film_posted, 0..ARTICLES);
    assert!(
        twice <= ARTICLES + ARTICLES / 20,
        "the two readers fetched {twice} articles for a film of {ARTICLES}"
    );
    assert_eq!(fetched(&server, &other_posted, 0..ARTICLES), ARTICLES);
    let stats = cache.stats();
    assert!(
        stats.memory_bytes <= capacity,
        "the cache holds {} bytes, over its bound of {capacity}",
        stats.memory_bytes
    );
}

/// A second viewer starts a film when the first is one and a half memories into it, and
/// follows at that distance. It fetches again the third that is gone and little more, and
/// finds the rest. Before, it fetched 80 of these 96 articles again: the least recently
/// used article went first, which was always the one it needed next.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_viewer_far_behind_another_finds_what_the_memory_still_has() {
    const BEHIND: usize = CACHE_ARTICLES * 3 / 2;
    const ARTICLES: usize = 2 * BEHIND;
    let (film, film_posted, layout) = posted("film", 33, ARTICLES);
    let server = LoopbackServer::start(film_posted.clone()).await.unwrap();
    let client = testkit::client(&[&server], 4);
    let cache = Arc::new(Cache::new((CACHE_ARTICLES * ARTICLE_SIZE) as u64));
    let open = || {
        SegmentReader::new(
            Arc::clone(&client),
            Arc::clone(&layout),
            playback(8),
            budget(),
        )
        .with_cache(Arc::clone(&cache))
    };
    let mut first = open();
    for at in 0..BEHIND {
        read_article(&mut first, &film, at).await;
    }
    assert_eq!(fetched(&server, &film_posted, 0..BEHIND), BEHIND);

    let mut second = open();
    for at in 0..BEHIND {
        read_article(&mut first, &film, BEHIND + at).await;
        read_article(&mut second, &film, at).await;
    }
    let again = fetched(&server, &film_posted, 0..BEHIND) - BEHIND;
    assert!(again <= BEHIND * 5 / 8, "fetched {again} of {BEHIND} again");
}

/// After both readers of a file seek far ahead with the cache full of what they read
/// before, they share again what they read after the seek: each article once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn readers_that_seek_together_fetch_each_article_once_after_the_seek() {
    const ARTICLES: usize = 8 * CACHE_ARTICLES;
    const BEFORE: std::ops::Range<usize> = 0..3 * CACHE_ARTICLES;
    const AFTER: std::ops::Range<usize> = 5 * CACHE_ARTICLES..7 * CACHE_ARTICLES;
    let (film, film_posted, film_layout) = posted("film", 33, ARTICLES);
    let server = LoopbackServer::start(film_posted.clone()).await.unwrap();
    let client = testkit::client(&[&server], 4);
    let cache = Arc::new(Cache::new((CACHE_ARTICLES * ARTICLE_SIZE) as u64));
    let open = || {
        SegmentReader::new(
            Arc::clone(&client),
            Arc::clone(&film_layout),
            playback(8),
            budget(),
        )
        .with_cache(Arc::clone(&cache))
    };
    let (mut remux, mut transcode) = (open(), open());
    let none = |_: usize| -> futures_util::future::BoxFuture<'static, ()> { Box::pin(async {}) };

    play_two(&mut transcode, &mut remux, &film, BEFORE, none).await;
    assert_eq!(
        cache.stats().memory_bytes,
        (CACHE_ARTICLES * ARTICLE_SIZE) as u64,
        "the cache is full at the seek"
    );
    play_two(&mut transcode, &mut remux, &film, AFTER, none).await;

    let after = fetched(&server, &film_posted, AFTER);
    let len = AFTER.len();
    assert!(
        after <= len + len / 20,
        "the readers fetched {after} articles for the {len} after the seek"
    );
}

/// A playback reader on `client` through `cache`, with `budget` and up to `window`
/// segments in flight.
fn hedging(
    client: &Arc<Client>,
    layout: &Arc<Layout>,
    cache: &Arc<Cache>,
    window: usize,
    budget: Budget,
) -> SegmentReader {
    SegmentReader::new(
        Arc::clone(client),
        Arc::clone(layout),
        ReaderOpts {
            hedge: true,
            ..playback(window)
        },
        budget,
    )
    .with_cache(Arc::clone(cache))
}

/// Reads article `index` of `data` with `reader` in a task of its own.
fn read_in_task(
    mut reader: SegmentReader,
    data: &[u8],
    index: usize,
) -> tokio::task::JoinHandle<SegmentReader> {
    let data = data.to_vec();
    tokio::spawn(async move {
        read_article(&mut reader, &data, index).await;
        reader
    })
}

/// Lets the runtime run until it has nothing to do but wait for a timer, and again, while
/// the paused clock moves 1 µs each time: the loopback sockets carry their bytes and no
/// timer of the code under test comes due. Awaiting anything else would let the clock jump
/// to the next timer, a hedge's included, whenever the sockets are quiet for a moment.
async fn tick() {
    tokio::time::sleep(Duration::from_micros(1)).await;
}

/// Ticks until the runtime has settled: a hedge due now has reached the provider.
async fn settle() {
    for _ in 0..32 {
        tick().await;
    }
}

/// Awaits `fut`, ticking.
async fn still<F: std::future::Future>(fut: F) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    loop {
        tokio::select! {
            biased;
            out = &mut fut => return out,
            () = tick() => {}
        }
    }
}

/// Ticks until `done`.
async fn still_until(mut done: impl FnMut() -> bool) {
    while !done() {
        tick().await;
    }
}

/// Moves the clock on in 10 ms steps, settling after each, until `done`.
async fn step_until(mut done: impl FnMut() -> bool) {
    while !done() {
        tokio::time::advance(Duration::from_millis(10)).await;
        settle().await;
    }
}

/// Whether the cache holds any of `articles`: a fetch behind the head has landed.
fn landed(cache: &Cache, articles: &[testkit::Article]) -> bool {
    articles
        .iter()
        .any(|article| cache.holds(&article.message_id))
}

/// A fetch that waits for its connection is not slow: its hedge clock starts when its
/// request is sent. Here the provider lets the connections in after 2 s, and answers the
/// head well within the hedge delay after that. Before, the clock started when the fetch
/// was queued, so a head that waited out a connect was raced by a duplicate as soon as
/// its request went out (kn-dev, U23: the cold starts' repeats).
#[tokio::test(start_paused = true)]
async fn a_fetch_waiting_for_its_connection_is_not_hedged() {
    let corpus = Corpus::generate(1101, 16, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let cache = Arc::new(Cache::new(64 << 20));
    let head = &corpus.articles[0].message_id;
    let (arrived, release) = server.hold_article(head);
    server.hold_greetings();

    let read = read_in_task(
        hedging(&client, &layout, &cache, 8, budget()),
        &corpus.data,
        0,
    );
    still_until(|| server.open_connections() > 0).await;
    tokio::time::advance(Duration::from_secs(2)).await;
    server.greet();
    still(arrived).await.unwrap();
    still_until(|| landed(&cache, &corpus.articles[1..8])).await;
    tokio::time::advance(MIN_HEDGE_DELAY / 2).await;
    settle().await;
    release.send(()).unwrap();
    still(read).await.unwrap();

    assert_eq!(server.body_commands_for(head), 1, "the head once, unhedged");
}

/// Likewise a fetch that waits for budget while the reader stays on the segment before
/// it: its clock starts once the reader moves on and its request is sent.
#[tokio::test(start_paused = true)]
async fn a_fetch_waiting_for_budget_is_not_hedged() {
    let corpus = Corpus::generate(1102, 16, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let cache = Arc::new(Cache::new(64 << 20));
    let next = &corpus.articles[1].message_id;
    let (arrived, release) = server.hold_article(next);
    // Room for one article: the read-ahead waits until the reader moves on.
    let reader = hedging(&client, &layout, &cache, 8, Budget::new(ARTICLE_SIZE));

    let reader = still(read_in_task(reader, &corpus.data, 0)).await.unwrap();
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(server.body_commands_for(next), 0, "waiting for budget");
    let read = read_in_task(reader, &corpus.data, 1);
    still(arrived).await.unwrap();
    tokio::time::advance(MIN_HEDGE_DELAY / 2).await;
    settle().await;
    release.send(()).unwrap();
    still(read).await.unwrap();

    assert_eq!(
        server.body_commands_for(next),
        1,
        "the next article once, unhedged"
    );
}

/// Two readers of one file stuck on the same article (a remux and a transcode's ffmpeg)
/// race it with one hedge between them: the second joins the first's. Before, hedges went
/// round the shared fetch and each reader sent its own (kn-dev, U23: one article hedged
/// twice, 0.5 s apart).
#[tokio::test(start_paused = true)]
async fn readers_stuck_on_one_article_hedge_it_once() {
    let corpus = Corpus::generate(1103, 16, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup_timed(&corpus, &[&server], Duration::from_secs(30));
    let cache = Arc::new(Cache::new(64 << 20));
    let stuck = &corpus.articles[0].message_id;
    // The fetch and the first hedge both stall.
    server.stall_article(stuck, 2, Duration::from_secs(10));

    let reads: Vec<_> = (0..2)
        .map(|_| {
            read_in_task(
                hedging(&client, &layout, &cache, 8, budget()),
                &corpus.data,
                0,
            )
        })
        .collect();
    step_until(|| server.stalled(stuck) == 2).await;
    tokio::time::advance(Duration::from_secs(10)).await;
    for read in reads {
        still(read).await.unwrap();
    }

    assert_eq!(
        server.body_commands_for(stuck),
        2,
        "one fetch and one hedge for both readers"
    );
}

/// The hedge still races a request that is really stuck, and wins: a reply that never
/// comes, and a body that stops halfway.
#[tokio::test(start_paused = true)]
async fn a_stuck_request_is_still_hedged_and_the_hedge_wins() {
    let corpus = Corpus::generate(1104, 16, ARTICLE_SIZE);
    let server = LoopbackServer::start(corpus.articles.clone())
        .await
        .unwrap();
    let (client, layout) = setup(&corpus, &[&server]);
    let cache = Arc::new(Cache::new(64 << 20));
    let stuck = &corpus.articles[0].message_id;
    let (arrived, _never) = server.hold_article(stuck);

    let started = tokio::time::Instant::now();
    let read = read_in_task(
        hedging(&client, &layout, &cache, 8, budget()),
        &corpus.data,
        0,
    );
    still(arrived).await.unwrap();
    step_until(|| read.is_finished()).await;
    assert!(
        started.elapsed() < 2 * MIN_HEDGE_DELAY,
        "raced at the hedge delay"
    );
    assert_eq!(
        server.body_commands_for(stuck),
        2,
        "the fetch and its hedge"
    );

    // The first body halfway, then nothing for 10 s.
    let corpus = Corpus::generate(1105, 16, ARTICLE_SIZE);
    let server =
        LoopbackServer::start_stalling_midway(corpus.articles.clone(), 0, Duration::from_secs(10))
            .await
            .unwrap();
    let (client, layout) = setup_timed(&corpus, &[&server], Duration::from_secs(30));
    let cache = Arc::new(Cache::new(64 << 20));

    // One segment in flight, so the stalled body is the head's.
    let started = tokio::time::Instant::now();
    let read = read_in_task(
        hedging(&client, &layout, &cache, 1, budget()),
        &corpus.data,
        0,
    );
    step_until(|| read.is_finished()).await;
    assert!(
        started.elapsed() < 2 * MIN_HEDGE_DELAY,
        "raced at the hedge delay"
    );
    assert_eq!(
        server.body_commands_for(&corpus.articles[0].message_id),
        2,
        "the fetch and its hedge"
    );
}

/// When the memory is full it lets go first of what no open reader will read, the least
/// recently used first, then of what the readers reach last; never over its bound.
#[test]
fn the_cache_lets_go_of_what_no_reader_will_read_first() {
    const SIZE: u64 = 10;
    let cache = Arc::new(Cache::new(4 * SIZE));
    let file: Arc<str> = "film".into();
    let place = |index: u64| {
        Some(super::Place {
            file: Arc::clone(&file),
            start: index * SIZE,
            end: (index + 1) * SIZE,
            opening: false,
        })
    };
    let body = || bytes::Bytes::from(vec![0; SIZE as usize]);
    let trail = cache.cursor(Arc::clone(&file), 2 * SIZE, u64::MAX);
    let _lead = cache.cursor(Arc::clone(&file), 6 * SIZE, u64::MAX);
    // Read the first article and stopped: not expected to read on.
    let _stopped = cache.cursor(Arc::clone(&file), SIZE, SIZE);

    // Passed by both readers: 0 and 1. Ahead of the trailing reader: 3, then 7 ahead of
    // the leader. A body kept with no reader: "drained".
    cache.keep("a0", body(), place(0));
    cache.keep("drained", body(), None);
    cache.keep("a1", body(), place(1));
    cache.keep("a3", body(), place(3));
    assert!(cache.touch("a0"), "used again: now more recent than a1");
    cache.keep("a7", body(), place(7));
    assert!(
        !cache.holds("drained"),
        "least recently used of what no reader reads"
    );
    cache.keep("a8", body(), place(8));
    assert!(
        !cache.holds("a1") && cache.holds("a0"),
        "not kept for the reader that stopped before it"
    );
    cache.keep("a9", body(), place(9));
    assert!(!cache.holds("a0"), "nothing left that no reader reads");
    cache.keep("a4", body(), place(4));
    assert!(!cache.holds("a9"), "the readers reach it last");
    assert!(["a3", "a4", "a7", "a8"].iter().all(|id| cache.holds(id)));

    // The trailing reader closes: what only it would have read goes first.
    drop(trail);
    cache.keep("a10", body(), place(10));
    assert!(
        !cache.holds("a3") && cache.holds("a4"),
        "behind the leader, used last"
    );
    let stats = cache.stats();
    assert_eq!((stats.memory_items, stats.memory_bytes), (4, 4 * SIZE));
}

/// Two viewers of one film, the second far enough behind that the memory does not hold all
/// the film between them: what it still holds ahead of the second stays, the nearest
/// longest, though the second one has only begun and is not yet expected to read that far.
/// Before, the least recently read went first: always what the second viewer needed next.
#[test]
fn the_cache_keeps_what_a_second_viewer_reaches() {
    const SIZE: u64 = super::PROBE_BYTES;
    let cache = Arc::new(Cache::new(10 * SIZE));
    let file: Arc<str> = "film".into();
    let keep = |index: u64| {
        let place = super::Place {
            file: Arc::clone(&file),
            start: index * SIZE,
            end: (index + 1) * SIZE,
            opening: false,
        };
        let body = bytes::Bytes::from(vec![0; SIZE as usize]);
        cache.keep(&format!("a{index}"), body, Some(place));
    };
    let held = |indexes: std::ops::Range<u64>| -> Vec<u64> {
        indexes
            .filter(|index| cache.holds(&format!("a{index}")))
            .collect()
    };
    // The first viewer reads two articles ahead, and stands at 30.
    let first = cache.cursor(Arc::clone(&file), 0, 0);
    first.moved(30 * SIZE, 32 * SIZE, u64::MAX);
    (0..32).for_each(keep);
    assert_eq!(held(0..32), (22..32).collect::<Vec<_>>());

    // The second viewer begins at 18: it fetches 18 to 21, and finds the rest.
    let second = cache.cursor(Arc::clone(&file), 0, 0);
    for index in 18..22 {
        second.moved(index * SIZE, (index + 1) * SIZE, u64::MAX);
        keep(index);
    }
    // What it read goes first; before that is read, the last it reaches.
    assert_eq!(held(0..32), [21, 22, 23, 24, 25, 26, 27, 28, 30, 31]);

    // The first viewer reads on, and is told that its player may have left (that was the
    // second one's start). What it read ahead stays before what the second reaches later,
    // and goes before what the second reads now.
    first.moved(30 * SIZE, 32 * SIZE, u64::MAX);
    first.stopped(30 * SIZE);
    first.stopped(30 * SIZE);
    second.moved(21 * SIZE, 22 * SIZE, u64::MAX);
    keep(40);
    assert_eq!(held(0..41), [21, 22, 23, 24, 25, 26, 27, 30, 31, 40]);
    second.moved(21 * SIZE, 41 * SIZE, u64::MAX);
    keep(29);
    assert_eq!(held(0..41), [21, 22, 23, 24, 25, 26, 27, 29, 30, 31]);

    // Its range ends: a reader that only looks at a few bytes reaches nothing after them.
    second.moved(21 * SIZE, 22 * SIZE, 22 * SIZE);
    keep(41);
    assert!(!held(0..42).contains(&22), "the least recently used");
}

/// A player seeks. Its first reader reads the start of the new place and goes to the index;
/// the second one, a new ffmpeg, comes there a little later. Until then no reader is on its
/// way to what the first one read, and it stays: the place the player left goes first, the
/// last a reader there would reach before the next. Before, the furthest from the reader
/// left behind went first, which was the new place, and the ffmpeg fetched it again.
#[test]
fn the_cache_keeps_the_new_place_of_a_seek_before_the_old_one() {
    const SIZE: u64 = 10;
    // Within what the reader left behind was expected to read, and past all it reaches.
    for new in [40, 80] {
        let cache = Arc::new(Cache::new(8 * SIZE));
        let file: Arc<str> = "film".into();
        let keep = |index: u64| {
            let place = super::Place {
                file: Arc::clone(&file),
                start: index * SIZE,
                end: (index + 1) * SIZE,
                opening: false,
            };
            let body = bytes::Bytes::from(vec![0; SIZE as usize]);
            cache.keep(&format!("a{index}"), body, Some(place));
        };
        let held = || -> Vec<u64> {
            (0..100)
                .filter(|index| cache.holds(&format!("a{index}")))
                .collect()
        };
        let left = cache.cursor(Arc::clone(&file), 0, 0);
        (28..36).for_each(keep);
        left.moved(30 * SIZE, 60 * SIZE, u64::MAX);
        left.stopped(30 * SIZE);

        let first = cache.cursor(Arc::clone(&file), 0, 0);
        for index in new..new + 4 {
            first.moved(index * SIZE, (index + 1) * SIZE, u64::MAX);
            keep(index);
        }
        first.moved(1000 * SIZE, 1001 * SIZE, u64::MAX);
        let new_place = [new, new + 1, new + 2, new + 3];
        assert_eq!(held(), [&[30, 31, 32, 33], &new_place[..]].concat());
        // Its read-ahead still lands.
        keep(new + 4);
        keep(new + 5);
        let read_ahead = [new + 4, new + 5];
        assert_eq!(held(), [&[30, 31], &new_place[..], &read_ahead].concat());

        // It was another viewer's start: the reader left behind reads on, and what it
        // reaches stays before what nobody does.
        left.moved(30 * SIZE, 31 * SIZE, 32 * SIZE);
        keep(new + 6);
        assert!(cache.holds("a31") && !cache.holds(&format!("a{new}")));
    }
}

/// A stream that nobody reads any more, and nobody told so (an ffmpeg that has ended),
/// reaches nothing once a whole memory of articles has come in since it last read: the
/// memory holds what the viewers read last, not what lies next to that stream.
#[test]
fn the_cache_holds_nothing_for_a_stream_that_reads_no_more() {
    const SIZE: u64 = 10;
    let cache = Arc::new(Cache::new(4 * SIZE));
    let file: Arc<str> = "film".into();
    let ended = cache.cursor(Arc::clone(&file), 0, 0);
    ended.moved(0, SIZE, u64::MAX);
    let viewer = cache.cursor(Arc::clone(&file), 0, 0);
    for index in 1..9 {
        viewer.moved(index * SIZE, (index + 1) * SIZE, u64::MAX);
        let place = super::Place {
            file: Arc::clone(&file),
            start: index * SIZE,
            end: (index + 1) * SIZE,
            opening: false,
        };
        let body = bytes::Bytes::from(vec![0; SIZE as usize]);
        cache.keep(&format!("a{index}"), body, Some(place));
    }
    let held: Vec<u64> = (0..9)
        .filter(|index| cache.holds(&format!("a{index}")))
        .collect();
    assert_eq!(held, [5, 6, 7, 8]);
}

/// A viewer more than twice the memory behind another does not keep the memory for itself:
/// the articles just read stay, for one that follows nearer.
#[test]
fn the_cache_holds_nothing_for_a_viewer_too_far_behind() {
    const SIZE: u64 = 10;
    let cache = Arc::new(Cache::new(4 * SIZE));
    let file: Arc<str> = "film".into();
    let far = cache.cursor(Arc::clone(&file), 0, 0);
    far.moved(0, SIZE, u64::MAX);
    let near = cache.cursor(Arc::clone(&file), 0, 0);
    for index in 9..40 {
        near.moved(index * SIZE, (index + 1) * SIZE, u64::MAX);
        let place = super::Place {
            file: Arc::clone(&file),
            start: index * SIZE,
            end: (index + 1) * SIZE,
            opening: false,
        };
        let body = bytes::Bytes::from(vec![0; SIZE as usize]);
        cache.keep(&format!("a{index}"), body, Some(place));
    }
    let held: Vec<u64> = (0..40)
        .filter(|index| cache.holds(&format!("a{index}")))
        .collect();
    assert_eq!(held, [36, 37, 38, 39]);
}

/// The stream of an ffmpeg that has ended stands at the head and nobody reads it on: the
/// far end of what it was expected to read goes before the index, which the next ffmpeg
/// reads. What a reader reaches soon stays longer than the index. Before, the index went
/// first, and was fetched again at the next open.
#[test]
fn the_index_outlives_the_far_end_of_what_a_stream_would_read() {
    const SIZE: u64 = super::PROBE_BYTES / 4;
    let cache = Arc::new(Cache::new(6 * SIZE));
    let file: Arc<str> = "film".into();
    let keep = |index: u64, opening: bool| {
        let place = super::Place {
            file: Arc::clone(&file),
            start: index * SIZE,
            end: (index + 1) * SIZE,
            opening,
        };
        let body = bytes::Bytes::from(vec![0; SIZE as usize]);
        cache.keep(&format!("a{index}"), body, Some(place));
    };
    let _ended = cache.cursor(Arc::clone(&file), 0, 8 * SIZE);
    let _player = cache.cursor(Arc::clone(&file), 50 * SIZE, 54 * SIZE);
    // The index, at the end of the film, then the head; articles 6 and 7 are further ahead
    // than what opens a file.
    keep(99, true);
    for index in [3, 6, 7, 50, 51, 52, 53] {
        keep(index, false);
    }
    let held = |index: u64| cache.holds(&format!("a{index}"));
    assert!(!held(7) && !held(6), "the far end of the stream left");
    assert!([99, 3, 50, 51, 52, 53].into_iter().all(held));
    keep(1, false);
    assert!(!held(99), "then the index");
    assert!([1, 3, 50, 51, 52, 53].into_iter().all(held));
}

/// What opened a file stays while somebody reads it: it goes after what no reader needs
/// and before what a reader is on its way to, and like anything else once the file is
/// closed. Only the first articles open a file: not what a reader reads on past its
/// opening window, nor where a later reader starts.
#[tokio::test]
async fn what_opened_a_file_is_kept_while_it_is_read() {
    const OPENING: usize = 8;
    let (data, articles, layout) = posted("film", 1032, 128);
    let (other_data, other_articles, other_layout) = posted("other", 1033, 128);
    let server = LoopbackServer::start([articles.clone(), other_articles].concat())
        .await
        .unwrap();
    let client = testkit::client_timed(&[&server], 4, Duration::from_secs(5));
    let cache = Arc::new(Cache::new(64 * ARTICLE_SIZE as u64));
    let reader = |layout: &Arc<Layout>| {
        SegmentReader::new(
            Arc::clone(&client),
            Arc::clone(layout),
            playback(OPENING),
            budget(),
        )
        .with_cache(Arc::clone(&cache))
    };

    // The index at the end, then the film from its head, past the memory's bound.
    let last = articles.len() - 1;
    let mut play = reader(&layout);
    read_article(&mut play, &data, last).await;
    for index in 0..100 {
        read_article(&mut play, &data, index).await;
    }
    // A seek: a new reader opens the film again, as a new ffmpeg does.
    let mut opens = reader(&layout);
    for index in [0, 1, last] {
        read_article(&mut opens, &data, index).await;
    }
    for index in [0, 1, last] {
        assert_eq!(fetched(&server, &articles, index..index + 1), 1, "{index}");
    }
    assert!(
        !cache.holds(&articles[3 * OPENING].message_id),
        "what the film played goes"
    );

    // Closed, the film makes room for another.
    drop((play, opens));
    let mut other = reader(&other_layout);
    for index in 0..100 {
        read_article(&mut other, &other_data, index).await;
    }
    assert!(!cache.holds(&articles[0].message_id), "nobody reads it");
}

/// A reader that steps back claims what it steps back into, also beside a stream that a
/// seek left behind after a long run: that one claims as much again as it had read, and
/// the articles the others read past it are the last it would reach. Before, those went
/// first, and the remux asked the provider again at every segment.
#[tokio::test]
async fn a_remux_steps_back_into_the_cache_beside_a_stream_a_seek_left() {
    const SEGMENT: usize = 10;
    const BACK: usize = 3;
    let (data, articles, layout) = posted("film", 1034, 256);
    let server = LoopbackServer::start(articles.clone()).await.unwrap();
    let client = testkit::client_timed(&[&server], 4, Duration::from_secs(5));
    let cache = Arc::new(Cache::new(32 * ARTICLE_SIZE as u64));
    let reader = || {
        SegmentReader::new(
            Arc::clone(&client),
            Arc::clone(&layout),
            playback(8),
            budget(),
        )
        .with_cache(Arc::clone(&cache))
    };
    let mut left = reader();
    for index in 0..110 {
        read_article(&mut left, &data, index).await;
    }
    let mut remux = reader();
    for segment in 13..20 {
        for index in segment * SEGMENT..(segment + 1) * SEGMENT + BACK {
            read_article(&mut remux, &data, index).await;
        }
    }
    let asked = requests(&server, &articles);
    assert_eq!(asked[130..203], [1; 73], "each article once: {asked:?}");
}

/// The most connections `readers` readers of one film use at once, each at a place of its
/// own and with some given up in the middle of a read, as phones do.
async fn connections_of(opts: ReaderOpts, readers: usize) -> usize {
    let corpus = Corpus::generate(4242, 160, ARTICLE_SIZE);
    let slow = testkit::Impairment {
        response_delay: Duration::from_millis(20),
        ..testkit::Impairment::default()
    };
    let server = LoopbackServer::start_impaired(corpus.articles.clone(), slow)
        .await
        .unwrap();
    let client = testkit::client_timed(&[&server], 40, Duration::from_secs(5));
    let layout = testkit::layout(&corpus.articles, corpus.data.len(), ARTICLE_SIZE);
    let data = Arc::new(corpus.data);
    let reads = (0..readers).map(|number| {
        let (client, layout, data) = (Arc::clone(&client), Arc::clone(&layout), Arc::clone(&data));
        tokio::spawn(async move {
            let start = number * data.len() / readers;
            let len = data.len() / readers;
            for wanted in [len / 3, len] {
                let (client, layout) = (Arc::clone(&client), Arc::clone(&layout));
                let mut reader = SegmentReader::new(client, layout, opts, budget());
                reader.seek(SeekFrom::Start(start as u64)).await.unwrap();
                let mut got = vec![0; wanted];
                reader.read_exact(&mut got).await.unwrap();
                assert!(got == data[start..start + wanted], "reader {number}");
            }
        })
    });
    for read in futures_util::future::join_all(reads).await {
        read.unwrap();
    }
    server.peak_connections()
}

#[tokio::test]
async fn saves_together_use_eight_connections() {
    let peak = connections_of(ReaderOpts::save(), 5).await;
    assert!(
        (2..=super::SAVE_CONNECTIONS).contains(&peak),
        "{peak} connections"
    );
    // The same readers without the limit show that this film asks for more.
    let unlimited = ReaderOpts {
        save: false,
        ..ReaderOpts::save()
    };
    let peak = connections_of(unlimited, 5).await;
    assert!(peak > super::SAVE_CONNECTIONS, "{peak} connections");
}
