//! A player's cold start of an on-demand Usenet file, through vod and the
//! Usenet engine, against the loopback NNTP server: what the provider is asked
//! for, against what the player asked for.
//!
//! The film is made with ffmpeg (without one the test says so and passes) and
//! posted in small articles, so that its proportions are a real film's: a 4 s
//! segment is about 9 articles, and the 64-article read-ahead window is 7
//! segments (a 1080p film in 700 KiB articles: 2 to 6 segments).

use std::collections::BTreeSet;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use moss_download::engine_usenet::{StoredLayout, UsenetRuntime, UsenetRuntimes};
use moss_download::usenet_testkit::{
    account, downloader, plain_layout, post, Article, Impairment, LoopbackServer,
};
use moss_vodengine::storage::stream::{CheckError, OnDemand, OpenError, Opener, Stream};
use moss_vodengine::VodRequest;
use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};

const ARTICLE: usize = 128 << 10;
const FILM_MS: u64 = 150_000;
const SEGMENT_MS: u64 = 4000;
/// The engine's read-ahead window, in articles (`ReaderOpts::playback`).
const WINDOW: usize = 64;
/// Its opening window.
const OPENING: usize = 8;
/// How many segments a transcode run over an on-demand file may get ahead of
/// the player's last request (vod's `ON_DEMAND_MAX_AHEAD`).
const LEAD: u64 = 2;
/// What sits between the run's reader and ffmpeg's muxer, read but not yet
/// cut into a segment: the loopback connection's 4 frames of 64 KiB and its
/// socket buffers, and ffmpeg's demuxer queue. A few MiB at most.
const IN_TRANSIT: usize = 4 << 20;

/// The articles the readers of the file read bytes of.
type Read = Arc<Mutex<BTreeSet<usize>>>;

/// A stream that notes the articles it reads.
struct Watched {
    inner: Pin<Box<dyn Stream>>,
    pos: u64,
    read: Read,
    article: usize,
}

impl AsyncRead for Watched {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = self.inner.as_mut().poll_read(cx, buf);
        let got = (buf.filled().len() - before) as u64;
        if let (Poll::Ready(Ok(())), true) = (&polled, got > 0) {
            let first = self.pos as usize / self.article;
            let last = (self.pos + got - 1) as usize / self.article;
            self.read.lock().unwrap().extend(first..=last);
            self.pos += got;
        }
        polled
    }
}

impl AsyncSeek for Watched {
    fn start_seek(mut self: Pin<&mut Self>, to: std::io::SeekFrom) -> std::io::Result<()> {
        self.inner.as_mut().start_seek(to)
    }
    fn poll_complete(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<u64>> {
        let polled = self.inner.as_mut().poll_complete(cx);
        if let Poll::Ready(Ok(at)) = polled {
            self.pos = at;
        }
        polled
    }
}

impl Stream for Watched {
    fn set_end(mut self: Pin<&mut Self>, end: u64) {
        self.inner.as_mut().set_end(end);
    }

    fn stop_ahead(mut self: Pin<&mut Self>) {
        self.inner.as_mut().stop_ahead();
    }
}

/// Opens the film's streams on the downloader, as moss's opener does
/// (`UsenetRuntime::open_stream` without the stored post list).
struct UsenetOpener {
    runtime: Arc<UsenetRuntime>,
    layout: StoredLayout,
    handle: tokio::runtime::Handle,
    read: Read,
    article: usize,
}

#[async_trait::async_trait]
impl Opener for UsenetOpener {
    async fn check(&self, _: &OnDemand) -> Result<(), CheckError> {
        Ok(())
    }
    fn open(
        &self,
        _: &OnDemand,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError> {
        let _on = self.handle.enter();
        let inner = self
            .runtime
            .open_stored(&self.layout, "film.mkv", None)
            .map_err(|e| OpenError::Failed(e.to_string()))?;
        let watched = Watched {
            inner,
            pos: 0,
            read: Arc::clone(&self.read),
            article: self.article,
        };
        Ok((Box::pin(watched), self.handle.clone()))
    }
}

/// ffmpeg on PATH.
fn ffmpeg() -> Option<std::path::PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join("ffmpeg"))
        .find(|p| p.is_file())
}

/// A film-shaped Matroska file: `ms` of constant 2.4 Mbit/s H.264 with a key
/// frame every 2 s, and AC-3 audio (Chrome cannot play it, so it is
/// transcoded), with the Cues at the end as a muxer writes them.
fn film(ffmpeg: &std::path::Path, dir: &std::path::Path, ms: u64) -> Vec<u8> {
    film_at(ffmpeg, dir, ms, "320x180", 2400)
}

/// [`film`] in `size` pictures at `kbps` kbit/s.
fn film_at(
    ffmpeg: &std::path::Path,
    dir: &std::path::Path,
    ms: u64,
    size: &str,
    kbps: u32,
) -> Vec<u8> {
    let rate = format!("{kbps}k");
    let out = dir.join("film.mkv");
    let status = std::process::Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg(format!("testsrc2=size={size}:rate=24,noise=alls=40:allf=t"))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-t", &(ms / 1000).to_string()])
        .args(["-c:v", "libx264", "-preset", "ultrafast"])
        .args(["-b:v", &rate, "-minrate", &rate, "-maxrate", &rate])
        .args(["-bufsize", &rate, "-g", "48", "-keyint_min", "48"])
        .args([
            "-sc_threshold",
            "0",
            "-c:a",
            "ac3",
            "-b:a",
            "192k",
            "-ac",
            "2",
        ])
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg could not make the film");
    std::fs::read(out).unwrap()
}

/// What one cold start cost.
struct Start {
    /// Article bodies the provider sent.
    fetched: usize,
    /// Of those, bodies of an article it had sent before.
    again: usize,
    /// Articles the readers read bytes of.
    read: usize,
    /// The articles from the start of the file that the readers read without a
    /// gap (the head, then the media the requests needed).
    read_through: usize,
    /// Bytes the player was sent.
    delivered: usize,
}

impl std::fmt::Display for Start {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "fetched {} articles ({} of them again) for {} bytes delivered; read {} \
             articles, the first {} without a gap",
            self.fetched, self.again, self.delivered, self.read, self.read_through
        )
    }
}

async fn get(engine: &dyn moss_vodengine::Engine, path: &str) -> Vec<u8> {
    let r = engine
        .serve(VodRequest {
            method: "GET".into(),
            path: path.into(),
            ..VodRequest::default()
        })
        .await;
    assert_eq!(
        r.status,
        200,
        "{path}: {}",
        String::from_utf8_lossy(&r.body)
    );
    r.body
}

fn uris(text: &str) -> Vec<String> {
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// The quoted value after `key` in `text`.
fn quoted<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split(key).nth(1)?.split('"').next()
}

/// A provider some way off: each answer waits, each connection is limited.
const NEAR: Impairment = Impairment {
    handshake_delay: Duration::ZERO,
    response_delay: Duration::from_millis(20),
    bandwidth: Some(8 << 20),
    slow_start: None,
};

/// The film posted in `article`-sized articles on `provider`,
/// opened by vod through a downloader with the article memory bounded to `cache`
/// bytes (the product's is 256 MiB).
struct Rig {
    nntp: LoopbackServer,
    articles: Vec<Article>,
    runtime: Arc<UsenetRuntime>,
    engine: moss_vodengine::adapter::VodAdapter,
    read: Read,
    _dirs: [tempfile::TempDir; 3],
    _runtimes: UsenetRuntimes,
}

impl Rig {
    async fn new(
        data: &[u8],
        article: usize,
        cache: Option<u64>,
        provider: Impairment,
        ffmpeg: &std::path::Path,
    ) -> Rig {
        let articles = post("f", "film.mkv", data, article);
        let nntp = LoopbackServer::start_impaired(articles.clone(), provider)
            .await
            .unwrap();
        let folder = tempfile::tempdir().unwrap();
        let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
        if let Some(cache) = cache {
            runtimes.set_segment_cache_capacity(cache);
        }
        let runtime = runtimes
            .ensure(&downloader(
                "od",
                vec![account("a", nntp.addr().port(), 10, 0)],
            ))
            .await
            .unwrap();
        let layout =
            StoredLayout::from_json(&plain_layout(&articles, data.len(), article)).unwrap();
        let root = tempfile::tempdir().unwrap();
        // The opener ignores the marker: any on-demand kind opens the film.
        let marker = OnDemand::Torrent {
            hash: "film".into(),
            file: 0,
            size: data.len() as u64,
            name: "film.mkv".into(),
            client: None,
        };
        let read = Read::default();
        let source = moss_vodengine::storage::local::new(Arc::new(
            moss_vodengine::storage::local::Fixed::default().with_stream(
                "f1",
                root.path().to_str().unwrap(),
                "film.mkv",
                marker,
            ),
        ))
        .with_opener(Arc::new(UsenetOpener {
            runtime: Arc::clone(&runtime),
            layout,
            handle: tokio::runtime::Handle::current(),
            read: Arc::clone(&read),
            article,
        }));
        let work = tempfile::tempdir().unwrap();
        let engine = moss_vodengine::adapter::open_engine(moss_vodengine::adapter::EngineOptions {
            source: Arc::new(source),
            segment_duration_ms: SEGMENT_MS,
            // Served through its Cues, as a film is (vod's default is 256 MiB).
            mkv_cues_min_size: 1 << 20,
            transcode: moss_vodengine::TranscodeOptions {
                ffmpeg_path: ffmpeg.to_str().unwrap().into(),
                work_dir: work.path().to_str().unwrap().into(),
                ..moss_vodengine::TranscodeOptions::default()
            },
            ..moss_vodengine::adapter::EngineOptions::default()
        })
        .unwrap();
        Rig {
            nntp,
            articles,
            runtime,
            engine,
            read,
            _dirs: [folder, root, work],
            _runtimes: runtimes,
        }
    }

    /// The master playlist `master`, then each track's playlist; their text, and the
    /// bytes sent.
    async fn playlists(&self, master: &str) -> (Vec<String>, usize) {
        let engine: &dyn moss_vodengine::Engine = &self.engine;
        let master = String::from_utf8(get(engine, &format!("{BASE}{master}")).await).unwrap();
        let mut delivered = master.len();
        let mut playlists = vec![uris(&master)
            .into_iter()
            .find(|u| u.contains("index-v"))
            .unwrap()];
        playlists.extend(
            master
                .lines()
                .filter(|l| l.starts_with("#EXT-X-MEDIA:TYPE=AUDIO"))
                .filter_map(|l| quoted(l, "URI=\""))
                .map(str::to_string),
        );
        let mut tracks = Vec::new();
        for playlist in &playlists {
            let text = String::from_utf8(get(engine, &format!("{BASE}{playlist}")).await).unwrap();
            delivered += text.len();
            tracks.push(text);
        }
        (tracks, delivered)
    }

    /// Each track's init segment; the bytes sent.
    async fn inits(&self, tracks: &[String]) -> usize {
        let mut delivered = 0;
        for text in tracks {
            let init = quoted(text, "#EXT-X-MAP:URI=\"").unwrap();
            delivered += get(&self.engine, &format!("{BASE}{init}")).await.len();
        }
        delivered
    }

    /// Segment `i` of every track at once, as a player asks for them; the bytes sent.
    async fn segments(&self, tracks: &[String], i: usize) -> usize {
        let paths: Vec<String> = tracks
            .iter()
            .map(|text| format!("{BASE}{}", uris(text)[i]))
            .collect();
        let bodies =
            futures_util::future::join_all(paths.iter().map(|p| get(&self.engine, p))).await;
        bodies.iter().map(Vec::len).sum()
    }

    /// Waits until no request has been on a connection for a while: the read-ahead is
    /// full and a transcode run is paused.
    async fn settle(&self) {
        let mut last = (self.nntp.body_commands(), tokio::time::Instant::now());
        while last.1.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let busy: usize = self
                .runtime
                .snapshot()
                .await
                .servers
                .iter()
                .map(|s| s.connections.busy)
                .sum();
            let fetched = self.nntp.body_commands();
            if fetched != last.0 || busy > 0 {
                last = (fetched, tokio::time::Instant::now());
            }
        }
    }
}

/// The engine tests the speed of the machine from when it opens; only a close
/// stops that ffmpeg.
impl Drop for Rig {
    fn drop(&mut self) {
        let engine: &dyn moss_vodengine::Engine = &self.engine;
        tokio::task::block_in_place(|| {
            let _ = tokio::runtime::Handle::current().block_on(engine.close());
        });
    }
}

const BASE: &str = "/hlsfmp4/f1/";

/// A cold start as a player makes it of the film posted in `article`-sized
/// articles: the master playlist `master`, the video (and audio) playlist, the
/// init segments, then the first 3 segments of each track together. Then it
/// waits until the engine stops asking the provider.
async fn cold_start(
    data: &[u8],
    article: usize,
    provider: Impairment,
    master: &str,
    ffmpeg: &std::path::Path,
) -> Start {
    let rig = Rig::new(data, article, None, provider, ffmpeg).await;
    let (tracks, mut delivered) = rig.playlists(master).await;
    delivered += rig.inits(&tracks).await;
    for i in 0..3 {
        delivered += rig.segments(&tracks, i).await;
    }
    rig.settle().await;
    let read = rig.read.lock().unwrap();
    let fetched = rig.nntp.body_commands();
    let distinct = rig
        .articles
        .iter()
        .filter(|a| rig.nntp.body_commands_for(&a.message_id) > 0)
        .count();
    Start {
        fetched,
        again: fetched - distinct,
        read: read.len(),
        read_through: read.iter().zip(0..).take_while(|(a, i)| *a == i).count(),
        delivered,
    }
}

/// A cold start fetches what its readers read plus read-ahead sized to what
/// they read, and a transcode run reads only a short way past the player.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cold_start_fetches_about_what_the_player_asked_for() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg on PATH to make the film");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = film(&ffmpeg, dir.path(), FILM_MS);
    // Articles of the film's first `n` segments (it is constant bitrate).
    let segments =
        |n: u64| (data.len() as u64 * n * SEGMENT_MS / FILM_MS).div_ceil(ARTICLE as u64) as usize;

    // A player that plays the audio (remux): the head and the Cues, then
    // segments 1 to 3. Each reader's read-ahead is its opening window plus what
    // it read, so the provider is asked for at most twice what was read, plus
    // the opening windows of the reader at the head and of the one at the
    // Cues. Before, a reader opened the whole 64-article window after its
    // first article: 95 articles for 3 segments of 9.
    let remux = cold_start(&data, ARTICLE, NEAR, "master.m3u8", &ffmpeg).await;
    eprintln!("remux: {remux}; 3 segments are {} articles", segments(3));
    let read = remux.read;
    assert!(
        remux.read_through >= segments(3),
        "the readers read segments 1 to 3"
    );
    let bound = 2 * read + 2 * OPENING;
    assert!(
        remux.fetched <= bound,
        "the remux cold start fetched {} articles, more than twice the {read} read plus \
         two opening windows ({bound})",
        remux.fetched
    );

    // Chrome: video remuxed, audio transcoded. ffmpeg reads the whole
    // interleaved file, so the audio run reads the film itself, as far as its
    // lead past the player's last request: segment 3 + LEAD, the one its muxer
    // is cutting, and what is in transit to ffmpeg. The provider is asked for
    // at most one full window past that (the run's reader reads on) and the
    // opening windows at the head and the Cues. Before, the run's lead was 15
    // segments: it read through segment 18 and the start fetched 257 articles.
    let chrome = cold_start(
        &data,
        ARTICLE,
        NEAR,
        "master-v1-a1-t-qaac1r96.m3u8",
        &ffmpeg,
    )
    .await;
    let run_end = segments(3 + LEAD + 1) + IN_TRANSIT / ARTICLE;
    eprintln!("chrome: {chrome}; the run may read {run_end} articles");
    assert!(
        chrome.read_through <= run_end,
        "the transcode run read through article {}, past segment {} and what is in \
         transit ({run_end})",
        chrome.read_through,
        3 + LEAD + 1
    );
    let bound = run_end + WINDOW + 2 * OPENING;
    assert!(
        chrome.fetched <= bound,
        "Chrome's cold start fetched {} articles, more than the {run_end} its run needs \
         plus one window ({bound})",
        chrome.fetched
    );
}

/// Articles as most posts have them: about 700 KiB.
const POSTED_ARTICLE: usize = 700 << 10;

/// A cold start in articles of the usual size asks the provider for each article
/// once, as a remux and as Chrome's remux plus audio transcode. Before, the reader
/// that parsed the head seeked to the Cues with its opening window on the wire and
/// dropped it, and the readers after it asked again for each of those articles: the
/// first 7 were fetched twice (U21).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cold_start_fetches_each_article_once() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg on PATH to make the film");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = film(&ffmpeg, dir.path(), FILM_MS);
    for master in ["master.m3u8", "master-v1-a1-t-qaac1r96.m3u8"] {
        let start = cold_start(&data, POSTED_ARTICLE, NEAR, master, &ffmpeg).await;
        eprintln!("{master}: {start}");
        assert_eq!(start.again, 0, "{master}: {start}");
    }
}

/// Articles of the long play: small, so the read-ahead window (64 articles) is 4 MiB
/// and a film of five minutes is several times the article memory.
const LONG_ARTICLE: usize = 64 << 10;
const LONG_FILM_MS: u64 = 300_000;
const LONG_CACHE: u64 = 16 << 20;

/// Chrome plays a film several times the article memory through, with a seek: video
/// remuxed, audio transcoded. The remux and the audio run's ffmpeg both read the
/// interleaved film, a few segments apart; the provider is asked for each article once,
/// before and after the seek. Before, the memory kept a body read once for about 3% of
/// its size once full, so the second reader fetched every article again; and the seek's new
/// ffmpeg fetched the head and the Cues again, gone as no reader was on its way there (26
/// and 2 articles). In articles this small it still reads ahead a few articles past what
/// opened the film, never as many as an opening window.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_long_play_with_a_transcode_fetches_each_article_once() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg on PATH to make the film");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = film(&ffmpeg, dir.path(), LONG_FILM_MS);
    assert!(
        data.len() as u64 > 5 * LONG_CACHE,
        "the film is several times the memory"
    );
    let rig = Rig::new(&data, LONG_ARTICLE, Some(LONG_CACHE), NEAR, &ffmpeg).await;
    let (tracks, _) = rig.playlists("master-v1-a1-t-qaac1r96.m3u8").await;
    assert_eq!(tracks.len(), 2, "a video and a transcoded audio track");
    rig.inits(&tracks).await;
    let count = uris(&tracks[0]).len();
    let (stop, seek) = (count * 2 / 5, count * 3 / 5);
    for i in (0..stop).chain(seek..count) {
        rig.segments(&tracks, i).await;
    }
    rig.settle().await;

    // Constant bitrate: segment `seek` starts about this far into the file.
    let after_seek = data.len() * seek / count / LONG_ARTICLE;
    let fetches = |articles: &[Article]| {
        let counts: Vec<usize> = articles
            .iter()
            .map(|a| rig.nntp.body_commands_for(&a.message_id))
            .collect();
        let distinct = counts.iter().filter(|&&n| n > 0).count();
        (counts.iter().sum::<usize>(), distinct)
    };
    let (all, distinct) = fetches(&rig.articles);
    let (after, after_distinct) = fetches(&rig.articles[after_seek..]);
    eprintln!(
        "long play: {all} fetches of {distinct} articles ({} in the file); after the seek \
         {after} of {after_distinct}",
        rig.articles.len()
    );
    assert!(
        all - distinct < OPENING,
        "{all} fetches for {distinct} articles: more again than an opening window"
    );
    assert_eq!(
        after, after_distinct,
        "after the seek, each article once, the Cues too"
    );
}

/// A provider on another continent, 120 ms away: a connect (TCP, TLS, greeting and
/// login) takes 5 round trips, an answer one and a bit, and a connection's window grows
/// from TCP's first one to about 5 MB/s.
const FAR: Impairment = Impairment {
    handshake_delay: Duration::from_millis(600),
    response_delay: Duration::from_millis(130),
    bandwidth: Some(5 << 20),
    slow_start: Some(Duration::from_millis(120)),
};

/// A cold start of a film at a Blu-ray's bitrate (about 14 articles a segment) from a far
/// provider asks for each article once, with playback's hedging. The readers' first
/// fetches wait out the connects, and the new connections' windows are still small when
/// their bodies come in. Before, a fetch's hedge clock ran from when it was queued, so
/// such a head was raced as soon as its request went out, and a body still coming in on a
/// new connection was raced too: 2 articles fetched twice (kn-dev, U23: 3 a start).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cold_start_from_a_far_provider_fetches_each_article_once() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg on PATH to make the film");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = film_at(&ffmpeg, dir.path(), 40_000, "1280x720", 20_000);
    for master in ["master.m3u8", "master-v1-a1-t-qaac1r96.m3u8"] {
        let start = cold_start(&data, POSTED_ARTICLE, FAR, master, &ffmpeg).await;
        eprintln!("{master}: {start}");
        assert_eq!(start.again, 0, "{master}: {start}");
    }
}

/// A seek while the film is still read ahead: only what is on the connections comes in of
/// the old place, as it cannot be taken back; nothing more is asked for there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_seek_leaves_the_old_place_to_what_is_on_the_connections() {
    /// The downloader's connections, each with at most 4 requests on it.
    const ON_CONNECTIONS: usize = 10 * 4;
    const PLAYED: usize = 8;
    const SEEK: usize = 20;
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg on PATH to make the film");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let data = film_at(&ffmpeg, dir.path(), 92_000, "1280x720", 16_000);
    for master in ["master.m3u8", "master-v1-a1-t-qaac1r96.m3u8"] {
        let rig = Rig::new(&data, POSTED_ARTICLE, None, FAR, &ffmpeg).await;
        let (tracks, _) = rig.playlists(master).await;
        rig.inits(&tracks).await;
        for i in 0..PLAYED {
            rig.segments(&tracks, i).await;
        }
        // Constant bitrate; a margin for where the segment starts.
        let seek = rig.articles.len() * SEEK / uris(&tracks[0]).len() - 5;
        let asked = || -> usize {
            rig.articles[..seek]
                .iter()
                .map(|a| rig.nntp.body_commands_for(&a.message_id))
                .sum()
        };
        let before = asked();
        rig.segments(&tracks, SEEK).await;
        rig.settle().await;
        let after = asked() - before;
        eprintln!("{master}: {after} articles of the old place after the seek");
        assert!(after <= ON_CONNECTIONS, "{master}: {after}");
        assert!(rig.nntp.peak_connections() <= 10, "{master}");
    }
}
