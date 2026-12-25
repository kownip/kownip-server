//! Reading an on-demand file through the local source.
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};

use crate::storage::local;
use crate::storage::local::testing::{CursorOpener, SlowOpener};
use crate::storage::stream::{CheckError, OnDemand, OpenError, Opener, Stream};
use crate::Error;

#[test]
fn local_storage_reads_an_on_demand_file_through_the_opener() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let data: Vec<u8> = (0..5000u32).map(|i| (i % 199) as u8).collect();
    let root = tempfile::tempdir().unwrap();
    let marker = OnDemand::Torrent {
        hash: "abc".into(),
        file: 3,
        size: data.len() as u64,
        name: "x.mkv".into(),
        client: None,
    };
    let source = local::new(Arc::new(local::Fixed::default().with_stream(
        "f1",
        root.path().to_str().unwrap(),
        "Film.mkv",
        marker.clone(),
    )))
    .with_opener(Arc::new(CursorOpener {
        data: data.clone(),
        runtime: rt.handle().clone(),
    }));
    let ctx = vod::context::Context::background();
    let file = vod::source::Source::open(&source, &ctx, &vod::source::Id::from("f1")).unwrap();
    assert_eq!(file.size(), data.len() as i64);
    assert_eq!(file.version(), marker.version());
    let mut buf = vec![0u8; 100];
    let (n, err) = file.read_at(&mut buf, 1000);
    assert_eq!((n, err.is_none()), (100, true));
    assert_eq!(buf, data[1000..1100]);
    let (n, err): (usize, Option<Error>) = file.read_at(&mut buf, 4950);
    assert_eq!(n, 50);
    assert!(err.is_some(), "a short read reports EOF");
}

/// When the client goes away, axum drops the request future; the vod build
/// behind it (still on its blocking thread) stops reading the download.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropping_a_serve_stops_reading_the_download() {
    use crate::Engine as _;
    use std::sync::atomic::Ordering::SeqCst;
    use std::time::Duration;

    let root = tempfile::tempdir().unwrap();
    let marker = OnDemand::Torrent {
        hash: "abc".into(),
        file: 0,
        size: 1 << 30,
        name: "Slow.mkv".into(),
        client: None,
    };
    let read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let source = local::new(Arc::new(local::Fixed::default().with_stream(
        "f1",
        root.path().to_str().unwrap(),
        "Slow.mkv",
        marker.clone(),
    )))
    .with_opener(Arc::new(SlowOpener {
        read: Arc::clone(&read),
        runtime: tokio::runtime::Handle::current(),
    }));
    let engine = crate::adapter::open_engine(crate::adapter::EngineOptions {
        source: Arc::new(source),
        ..crate::adapter::EngineOptions::default()
    })
    .unwrap();

    let request = crate::VodRequest {
        method: "GET".into(),
        path: "/hls/f1/master.m3u8".into(),
        ..crate::VodRequest::default()
    };
    // The client gives up before the answer is built: the future is dropped.
    let got = tokio::time::timeout(Duration::from_millis(100), engine.serve(request)).await;
    assert!(got.is_err(), "the answer was built");

    // The head read alone takes far longer than the wait, so a build that was
    // not stopped keeps the count rising.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let at = read.load(SeqCst);
    assert!(at > 0, "the build never read");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        read.load(SeqCst),
        at,
        "the download kept being read after the client went away"
    );
}

/// A stream whose first read waits until `fail` turns true, then breaks off as one does
/// whose provider refuses the connection.
struct RefusedStream {
    reading: std::sync::mpsc::Sender<()>,
    fail: tokio::sync::watch::Receiver<bool>,
    waits: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl AsyncRead for RefusedStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.waits.is_none() {
            let mut fail = self.fail.clone();
            self.waits = Some(Box::pin(async move {
                let _ = fail.wait_for(|fail| *fail).await;
            }));
            let _ = self.reading.send(());
        }
        std::task::ready!(self.waits.as_mut().expect("set above").as_mut().poll(cx));
        Poll::Ready(Err(std::io::Error::other("the provider refused")))
    }
}

impl AsyncSeek for RefusedStream {
    fn start_seek(self: Pin<&mut Self>, _: std::io::SeekFrom) -> std::io::Result<()> {
        Ok(())
    }
    fn poll_complete(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<u64>> {
        Poll::Ready(Ok(0))
    }
}

impl Stream for RefusedStream {}

struct RefusedOpener {
    reading: std::sync::mpsc::Sender<()>,
    fail: tokio::sync::watch::Receiver<bool>,
    runtime: tokio::runtime::Handle,
}

#[async_trait::async_trait]
impl Opener for RefusedOpener {
    async fn check(&self, _: &OnDemand) -> Result<(), CheckError> {
        Ok(())
    }
    fn open(
        &self,
        _: &OnDemand,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError> {
        let stream = RefusedStream {
            reading: self.reading.clone(),
            fail: self.fail.clone(),
            waits: None,
        };
        Ok((Box::pin(stream), self.runtime.clone()))
    }
}

/// A player that seeks drops the requests it no longer needs. vod ends their reads and
/// logs nothing: no one failed, and no one gets an answer. A read that the provider fails
/// is logged as an error.
#[test]
fn a_dropped_request_is_no_server_error() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (reading, read) = std::sync::mpsc::channel();
    let (fails, fail) = tokio::sync::watch::channel(false);
    let root = tempfile::tempdir().unwrap();
    let marker = OnDemand::Torrent {
        hash: "abc".into(),
        file: 0,
        size: 1 << 30,
        name: "Film.mkv".into(),
        client: None,
    };
    let source = local::new(Arc::new(local::Fixed::default().with_stream(
        "f1",
        root.path().to_str().unwrap(),
        "Film.mkv",
        marker,
    )))
    .with_opener(Arc::new(RefusedOpener {
        reading,
        fail,
        runtime: rt.handle().clone(),
    }));
    let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
    let logged = Arc::clone(&lines);
    let engine = Arc::new(
        vod::api::new(vod::api::Options {
            source: Some(Arc::new(source)),
            logger: Some(vod::transcode::session::Logger::new(Arc::new(
                move |level: &str, line: &str| {
                    logged.lock().unwrap().push(format!("{level} {line}"))
                },
            ))),
            ..vod::api::Options::default()
        })
        .unwrap(),
    );
    // The request, once its read is under way.
    let request = || {
        let (context, cancel) = vod::context::Context::background().with_cancel();
        let request = crate::VodRequest {
            method: "GET".into(),
            path: "/hls/f1/seg-1-v1.ts".into(),
            context,
            ..crate::VodRequest::default()
        };
        let engine = Arc::clone(&engine);
        let answer = std::thread::spawn(move || engine.handler().handle(&request));
        read.recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        (cancel, answer)
    };
    let requests = || -> Vec<String> {
        let lines = lines.lock().unwrap();
        lines
            .iter()
            .filter(|l| l.contains("video: request"))
            .cloned()
            .collect()
    };

    let (cancel, answer) = request();
    cancel.cancel();
    assert!(answer.join().unwrap().cancelled);
    assert_eq!(requests(), Vec::<String>::new());

    let (_cancel, answer) = request();
    fails.send(true).unwrap();
    assert_eq!(answer.join().unwrap().status, 502);
    let logged = requests();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(logged[0].starts_with("ERROR ") && logged[0].contains("status=502"));
}
