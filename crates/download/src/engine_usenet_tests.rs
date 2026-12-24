//! The built-in Usenet engine against the loopback NNTP server: a
//! posted file is imported, then downloaded whole or read on demand.

use crate::engine_usenet::layouts::StoredLayout;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::engine_usenet::{
    safe, JobState, LayoutHeader, Level, Patch, Pause, Server, UsenetEngine, UsenetRuntime,
    UsenetRuntimes, UsenetSnapshot, STREAM_PREFIX, WAITING_STEP,
};
use super::usenet_testkit::{
    account, counting_proxy, downloader, plain_layout, post, Article, Impairment, LoopbackServer,
};
use super::ItemStatus;
use super::Verify;

const ARTICLE: usize = 16 << 10;

/// `len` bytes behind a Matroska signature, so the planner sees a video.
fn mkv(len: usize) -> Vec<u8> {
    let mut data: Vec<u8> = (0..len as u32).map(|i| (i * 13 % 241) as u8).collect();
    data[..4].copy_from_slice(&[0x1A, 0x45, 0xDF, 0xA3]);
    data
}

/// An NZB for one posted file, segment sizes padded like yEnc overhead.
fn nzb(name: &str, articles: &[Article], len: usize) -> Vec<u8> {
    nzb_sized(name, articles, len, ARTICLE)
}

/// [`nzb`] for articles of `article` bytes.
fn nzb_sized(name: &str, articles: &[Article], len: usize, article: usize) -> Vec<u8> {
    let mut xml = String::from("<?xml version=\"1.0\"?>\n<nzb>\n");
    write!(
        xml,
        "<file poster=\"p\" date=\"0\" subject=\"{name}\"><groups><group>a.b</group></groups><segments>"
    )
    .unwrap();
    for (i, a) in articles.iter().enumerate() {
        let payload = article.min(len - i * article);
        let bytes = payload + payload / 50 + 1;
        write!(
            xml,
            "<segment bytes=\"{bytes}\" number=\"{}\">{}</segment>",
            i + 1,
            a.message_id
        )
        .unwrap();
    }
    xml.push_str("</segments></file>\n</nzb>\n");
    xml.into_bytes()
}

/// The account "news" of the loopback server at `port`, 4 connections.
fn server(port: u16) -> Server {
    account("news", port, 4, 0)
}

async fn wait_done(engine: &UsenetEngine, id: &str) -> super::DownloadItem {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let item = engine
            .items("kownip")
            .into_iter()
            .find(|i| i.id == id)
            .expect("the job is listed");
        if matches!(item.status, ItemStatus::Completed | ItemStatus::Failed) {
            return item;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the job did not finish"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The downloaders of `folder`, and downloader "dl" on `server` in download mode.
async fn start_runtime(
    server: &Server,
    folder: std::path::PathBuf,
) -> (UsenetRuntimes, Arc<UsenetRuntime>) {
    let runtimes = UsenetRuntimes::new(folder);
    let runtime = runtimes
        .ensure(&downloader("dl", vec![server.clone()]))
        .await
        .unwrap();
    (runtimes, runtime)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_post_is_downloaded_or_read_on_demand() {
    let data = mkv(100_000);
    let articles = post("m", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (_runtimes, runtime) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let engine = runtime.engine();

    // Download mode: the file lands in the job folder.
    let id = engine
        .add(&xml, "The.Movie.2021", "kownip", false, Verify::Full)
        .unwrap();
    let item = wait_done(engine, &id).await;
    assert_eq!(item.status, ItemStatus::Completed, "{:?}", item.message);
    let dir = std::path::PathBuf::from(item.output_path.unwrap());
    assert_eq!(dir, folder.path().join("kownip").join("The.Movie.2021"));
    let written: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(written.len(), 1, "{written:?}");
    assert_eq!(std::fs::read(&written[0]).unwrap(), data);

    // On demand: the layout is kept and bytes are read as asked.
    let id = engine
        .add(&xml, "The.Movie.2021.OD", "kownip", true, Verify::Full)
        .unwrap();
    let item = wait_done(engine, &id).await;
    assert_eq!(item.status, ItemStatus::Completed, "{:?}", item.message);
    assert_eq!(
        item.output_path.as_deref(),
        Some(format!("{STREAM_PREFIX}{id}").as_str())
    );
    let files = engine.files(&id).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].1.size(), data.len() as u64);
    let mut reader = runtime
        .open_stored(&files[0].1, &files[0].0, Some(&id))
        .unwrap();
    reader.seek(std::io::SeekFrom::Start(40_000)).await.unwrap();
    let mut buf = vec![0u8; 30_000];
    reader.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf, data[40_000..70_000]);

    engine.remove(&id, true).await.unwrap();
    assert!(engine.items("kownip").iter().all(|i| i.id != id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jobs_survive_a_restart() {
    let data = mkv(60_000);
    let articles = post("r", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (first_all, first_rt) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let id = first_rt
        .engine()
        .add(&xml, "Kept", "kownip", true, Verify::Full)
        .unwrap();
    assert_eq!(
        wait_done(first_rt.engine(), &id).await.status,
        ItemStatus::Completed
    );
    drop(first_rt);
    drop(first_all);

    let (_second_all, second_rt) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let second = second_rt.engine();
    let item = second
        .items("kownip")
        .into_iter()
        .find(|i| i.id == id)
        .expect("the job is back");
    assert_eq!(item.status, ItemStatus::Completed);
    let files = second.files(&id).unwrap();
    let mut reader = second_rt
        .open_stored(&files[0].1, &files[0].0, Some(&id))
        .unwrap();
    let mut buf = vec![0u8; 1000];
    reader.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf, data[..1000]);
    second.remove(&id, true).await.unwrap();
    assert!(!folder
        .path()
        .join(".jobs")
        .join(safe(second.id()))
        .join(format!("{id}.json"))
        .exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_playback_read_keeps_the_window_in_flight() {
    // 8 MiB in 256 KiB articles.
    let article = 256 << 10;
    let data = mkv(8 << 20);
    let articles = post("w", "movie.mkv", &data, article);
    let xml = nzb_sized("movie.mkv", &articles, data.len(), article);

    // Import on one provider; read the kept layout through another that
    // answers each BODY after 20 ms and counts its connections.
    let import = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (_first_all, first_rt) =
        start_runtime(&server(import.addr().port()), folder.path().to_path_buf()).await;
    let first = first_rt.engine();
    let id = first
        .add(&xml, "Window", "kownip", true, Verify::Full)
        .unwrap();
    assert_eq!(wait_done(first, &id).await.status, ItemStatus::Completed);
    let files = first.files(&id).unwrap();

    let impairment = Impairment {
        response_delay: Duration::from_millis(20),
        ..Default::default()
    };
    let nntp = LoopbackServer::start_impaired(articles, impairment)
        .await
        .unwrap();
    let other = tempfile::tempdir().unwrap();
    let reading = Server {
        connections: 16,
        ..server(nntp.addr().port())
    };
    let (_all, rt) = start_runtime(&reading, other.path().to_path_buf()).await;
    let mut reader = rt.open_stored(&files[0].1, &files[0].0, None).unwrap();
    let mut got = Vec::new();
    reader.read_to_end(&mut got).await.unwrap();
    assert!(got == data, "the bytes read back as posted");
    // The analysis reader held exactly 2 articles in flight, so 2 sockets.
    let peak = nntp.peak_connections();
    assert!(peak > 2, "{peak} connections at most");
}

// --- verify at grab, and the PAR2 set ---

// ---- kept-open connections ----

fn kept(port: u16, connections: usize, idle_connections: usize) -> Server {
    Server {
        connections,
        idle_connections,
        ..server(port)
    }
}

/// Waits until the server has exactly `n` connections open.
async fn open_now(nntp: &LoopbackServer, n: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while nntp.open_connections() != n {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{} connections open, not {n}",
            nntp.open_connections()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_closes_the_kept_open_connections() {
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let nntp = LoopbackServer::start(Vec::new()).await.unwrap();
    let server = kept(nntp.addr().port(), 4, 2);
    runtimes
        .ensure(&downloader("dl", vec![server]))
        .await
        .unwrap();
    open_now(&nntp, 2).await;
    runtimes.stop("dl").await;
    assert!(runtimes.get("dl").await.is_none());
    open_now(&nntp, 0).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_registries_are_isolated_in_the_same_process() {
    let data_a = mkv(32_000);
    let data_b = mkv(32_000)
        .into_iter()
        .map(|b| b ^ 0x5A)
        .collect::<Vec<_>>();
    let articles_a = post("iso-a", "a.mkv", &data_a, ARTICLE);
    let articles_b = post("iso-b", "b.mkv", &data_b, ARTICLE);
    let xml_a = nzb("a.mkv", &articles_a, data_a.len());
    let layout_a = plain_layout(&articles_a, data_a.len(), ARTICLE);

    let nntp_a = LoopbackServer::start(articles_a).await.unwrap();
    let nntp_b = LoopbackServer::start(articles_b).await.unwrap();
    let srv_a = server(nntp_a.addr().port());
    let srv_b = server(nntp_b.addr().port());

    let folder_a = tempfile::tempdir().unwrap();
    let folder_b = tempfile::tempdir().unwrap();
    let all_a = UsenetRuntimes::new(folder_a.path().to_path_buf());
    let all_b = UsenetRuntimes::new(folder_b.path().to_path_buf());
    let settled_a = settled(&all_a);
    let settled_b = Arc::new(AtomicUsize::new(0));
    {
        let c = Arc::clone(&settled_b);
        all_b.on_settled(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
    }
    let rt_a = all_a
        .ensure(&downloader("a", vec![srv_a.clone()]))
        .await
        .unwrap();
    let rt_b = all_b
        .ensure(&downloader("b", vec![srv_b.clone()]))
        .await
        .unwrap();

    // Patches are isolated per registry.
    let seg_id = format!("patch-{}", srv_a.port);
    let patch_rel = "job-a/0.bin".to_string();
    let patch_file = all_a.patches_dir().join(&patch_rel);
    std::fs::create_dir_all(patch_file.parent().unwrap()).unwrap();
    std::fs::write(&patch_file, b"repaired").unwrap();
    all_a.add_patches(
        "job-a",
        vec![Patch {
            message_id: seg_id.clone(),
            path: patch_rel,
            offset: 0,
            length: 8,
            file_size: 8,
        }],
    );
    assert!(all_a.patched(&seg_id));
    assert!(!all_b.patched(&seg_id));

    // Downloader lookup & callback firing are isolated per registry.
    assert!(all_b.get("a").await.is_none());
    let id = rt_a
        .engine()
        .add(&xml_a, "Iso.A", "kownip", true, Verify::Full)
        .unwrap();
    within(settled_a.notified()).await;
    assert_eq!(
        wait_done(rt_a.engine(), &id).await.status,
        ItemStatus::Completed
    );
    assert_eq!(settled_b.load(Ordering::SeqCst), 0);

    // Providers are isolated per registry: rt_a reads real bytes with zero misses;
    // rt_b only knows srv_b, so playback zero-fills + records a miss on rt_b alone.
    let mut reader_a = rt_a
        .open_stored(
            &StoredLayout::from_json(&layout_a).unwrap(),
            "a.mkv",
            Some(&id),
        )
        .unwrap();
    let mut buf = Vec::new();
    reader_a.read_to_end(&mut buf).await.unwrap();
    assert_eq!(buf, data_a);
    assert!(rt_a.take_misses().is_empty());

    let mut reader_b = rt_b
        .open_stored(&StoredLayout::from_json(&layout_a).unwrap(), "a.mkv", None)
        .unwrap();
    let mut dummy = Vec::new();
    reader_b.read_to_end(&mut dummy).await.unwrap();
    assert_eq!(dummy, vec![0u8; data_a.len()]);
    assert!(!rt_b.take_misses().is_empty());
    assert!(rt_a.take_misses().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_downloader_does_not_resume_the_first_ones_jobs() {
    let data = mkv(ARTICLE * 8);
    let articles = post("shared-rt", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp_a = LoopbackServer::start(articles.clone()).await.unwrap();
    let nntp_b = LoopbackServer::start(Vec::new()).await.unwrap();

    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let settled = settled(&runtimes);
    let a = runtimes
        .ensure(&downloader(
            "a",
            vec![account("a-news", nntp_a.addr().port(), 4, 0)],
        ))
        .await
        .unwrap();

    // Downloader A's download waits mid-flight after `<id>.json` is saved.
    let (arrived, release) = nntp_a.hold_article(&articles[5].message_id);
    let id = a
        .engine()
        .add(&xml, "Scoped.Job", "kownip", false, Verify::Full)
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), arrived)
        .await
        .expect("download reaches held middle segment")
        .unwrap();

    assert!(folder
        .path()
        .join(".jobs")
        .join(safe(a.id()))
        .join(format!("{id}.json"))
        .exists());

    // Starting downloader B beside it must NOT load or run A's job.
    let b = runtimes
        .ensure(&downloader(
            "b",
            vec![account("b-news", nntp_b.addr().port(), 4, 0)],
        ))
        .await
        .unwrap();
    assert!(b.engine().items("kownip").is_empty());
    assert_eq!(
        runtimes.with_job(&id).await.map(|e| e.id().to_string()),
        Some("a".to_string())
    );

    let _ = release.send(());
    within(settled.notified()).await;
    let item = wait_done(a.engine(), &id).await;
    assert_eq!(item.status, ItemStatus::Completed, "{:?}", item.message);
    assert!(b.engine().items("kownip").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_active_download_cancels_task_and_deletes_state_and_files() {
    let data = mkv(ARTICLE * 8);
    let articles = post("cancel-dl", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let srv = server(nntp.addr().port());
    let folder = tempfile::tempdir().unwrap();
    let (_rt, engine_rt) = start_runtime(&srv, folder.path().to_path_buf()).await;
    let engine = engine_rt.engine();

    let (arrived, release) = nntp.hold_article(&articles[5].message_id);
    let id = engine
        .add(&xml, "Cancel.Download", "kownip", false, Verify::Full)
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), arrived)
        .await
        .expect("download reaches held middle segment")
        .unwrap();

    let job_dir = folder.path().join("kownip").join("Cancel.Download");
    let partial = job_dir.join("Cancel.Download.kownip-partial");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !partial.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "partial download never created partial file"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    tokio::time::timeout(Duration::from_secs(5), engine.remove(&id, true))
        .await
        .expect("remove cancels active download promptly")
        .unwrap();

    // Releasing the held article after removal must not resurrect files or JSON.
    let _ = release.send(());
    tokio::time::sleep(Duration::from_millis(50)).await;

    let job_file = folder
        .path()
        .join(".jobs")
        .join(safe(engine.id()))
        .join(format!("{id}.json"));
    assert!(!job_file.exists(), "job json must stay deleted");
    assert!(!job_file.with_extension("json.tmp").exists());
    assert!(!job_dir.exists(), "job dir must stay deleted");

    let (_rt2, fresh_rt) = start_runtime(&srv, folder.path().to_path_buf()).await;
    let fresh = fresh_rt.engine();
    assert!(fresh.items("kownip").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remove_importing_job_mid_plan_or_retry_wait_never_resurrects_json() {
    // 1. Mid-plan cancellation when first article is held on NNTP.
    let data = mkv(ARTICLE);
    let articles = post("cancel-plan", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let srv = server(nntp.addr().port());
    let folder = tempfile::tempdir().unwrap();
    let (_rt, engine_rt) = start_runtime(&srv, folder.path().to_path_buf()).await;
    let engine = engine_rt.engine();

    let (arrived, release) = nntp.hold_article(&articles[0].message_id);
    let id = engine
        .add(&xml, "Cancel.Plan", "kownip", false, Verify::Full)
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), arrived)
        .await
        .expect("plan requests first article")
        .unwrap();

    tokio::time::timeout(Duration::from_secs(5), engine.remove(&id, true))
        .await
        .expect("remove cancels mid-plan promptly")
        .unwrap();
    let _ = release.send(());
    tokio::time::sleep(Duration::from_millis(50)).await;

    let job_file = folder
        .path()
        .join(".jobs")
        .join(safe(engine.id()))
        .join(format!("{id}.json"));
    assert!(!job_file.exists(), "mid-plan job json must not resurrect");

    // 2. Mid-retry-wait cancellation when providers are unavailable.
    let closed_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let offline = server(closed_port);
    let folder2 = tempfile::tempdir().unwrap();
    let (_rt2, engine2_rt) = start_runtime(&offline, folder2.path().to_path_buf()).await;
    let engine2 = engine2_rt.engine();
    engine2.set_retry_delays(vec![Duration::from_secs(30)]);
    let id2 = engine2
        .add(&xml, "Cancel.RetryWait", "kownip", false, Verify::Full)
        .unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if engine2
            .items("kownip")
            .into_iter()
            .any(|i| i.id == id2 && i.step.as_deref() == Some(WAITING_STEP))
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "job never entered retry wait"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    tokio::time::timeout(Duration::from_secs(5), engine2.remove(&id2, true))
        .await
        .expect("remove cancels retry wait promptly")
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let job_file2 = folder2
        .path()
        .join(".jobs")
        .join(safe(engine2.id()))
        .join(format!("{id2}.json"));
    assert!(
        !job_file2.exists(),
        "retry-wait job json must not resurrect"
    );
}

/// Concurrent `ensure` calls for one downloader, with different accounts, start it
/// once, and it ends with the accounts of one of the calls, its NNTP client and
/// its installed list agreeing (the snapshot lists the accounts in both).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_ensures_start_one_downloader_on_the_accounts_of_one_call() {
    let one = account("one", 11191, 4, 0);
    let two = account("two", 11192, 4, 0);
    let configs = [
        vec![one.clone()],
        vec![two.clone()],
        vec![one.clone(), two.clone()],
    ];

    for _ in 0..8 {
        let folder = tempfile::tempdir().unwrap();
        let runtimes = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));

        let mut tasks = tokio::task::JoinSet::new();
        for round in 0..6 {
            let runtimes = Arc::clone(&runtimes);
            let servers = configs[round % 3].clone();
            tasks.spawn(async move { runtimes.ensure(&downloader("dl", servers)).await.unwrap() });
        }
        let mut started = Vec::new();
        while let Some(res) = tasks.join_next().await {
            started.push(res.unwrap());
        }

        assert!(started.iter().all(|r| Arc::ptr_eq(r, &started[0])));
        assert_eq!(runtimes.ids().await, vec!["dl".to_string()]);
        let mut ids: Vec<String> = started[0]
            .snapshot()
            .await
            .servers
            .into_iter()
            .map(|s| s.id)
            .collect();
        ids.sort();
        assert!(
            configs
                .iter()
                .any(|c| c.iter().map(|s| s.id.clone()).collect::<Vec<_>>() == ids),
            "{ids:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refused_post_fails_with_the_reason_alone() {
    let data = mkv(100_000);
    let articles = post("m", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let mut served = articles.clone();
    served.remove(2);
    let nntp = LoopbackServer::start(served).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (_runtimes, runtime) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let engine = runtime.engine();

    let id = engine
        .add(&xml, "The.Movie.2021", "kownip", false, Verify::Full)
        .unwrap();
    let item = wait_done(engine, &id).await;
    assert_eq!(item.status, ItemStatus::Failed);
    // The message is the reason alone, without the file it names.
    let message = item.message.expect("a message");
    assert!(message.starts_with("Missing articles"), "{message}");
    assert!(!message.contains(".mkv"), "{message}");
}

/// The download client's account changed (here to another provider) while a
/// job waits: the downloader keeps the job, and it runs on the new account.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_account_change_keeps_the_jobs_and_they_run_on_the_new_account() {
    let data = mkv(ARTICLE * 8);
    let articles = post("rekey", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let old_nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let new_nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let old = Server {
        username: "old".into(),
        ..server(old_nntp.addr().port())
    };
    let new = Server {
        username: "new".into(),
        ..server(new_nntp.addr().port())
    };
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let settled = settled(&runtimes);
    let dl = runtimes.ensure(&downloader("dl", vec![old])).await.unwrap();
    // Held by a pause, the job waits before its first article.
    dl.set_pause(Some(Pause::Indefinite));
    let id = dl
        .engine()
        .add(&xml, "Moved.Job", "kownip", false, Verify::Full)
        .unwrap();
    within(dl.wait_parked(1)).await;
    let saved = folder
        .path()
        .join(".jobs")
        .join("dl")
        .join(format!("{id}.json"));
    assert!(saved.exists());

    let changed = runtimes.ensure(&downloader("dl", vec![new])).await.unwrap();
    assert!(Arc::ptr_eq(&dl, &changed), "the same downloader goes on");
    changed.set_pause(None);
    within(settled.notified()).await;

    let item = wait_done(changed.engine(), &id).await;
    assert_eq!(item.status, ItemStatus::Completed, "{:?}", item.message);
    assert_eq!(downloaded(folder.path(), "Moved.Job"), data);
    assert_eq!(
        old_nntp.body_commands() + old_nntp.stat_commands(),
        0,
        "the old account was not asked"
    );
    assert!(new_nntp.body_commands() >= articles.len());
    let snapshot = changed.snapshot().await;
    assert_eq!(snapshot.servers.len(), 1);
    assert_eq!(snapshot.servers[0].username, "new");
    assert!(saved.exists());
}

/// A deleted download client's downloader is removed: it stops, its saved jobs
/// are deleted, and its engine, which a grab may still hold, adds nothing (a job
/// there would sit in a folder no downloader reads).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_downloader_deletes_its_jobs_and_adds_nothing() {
    let data = mkv(ARTICLE * 4);
    let articles = post("retire", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let dl = runtimes
        .ensure(&downloader("dl", vec![server(nntp.addr().port())]))
        .await
        .unwrap();
    let engine = Arc::clone(dl.engine());
    drop(dl);
    let (arrived, release) = nntp.hold_article(&articles[1].message_id);
    let id = engine
        .add(&xml, "Held.Job", "kownip", false, Verify::Full)
        .unwrap();
    within(arrived).await.unwrap();
    let jobs = folder.path().join(".jobs").join("dl");
    assert!(jobs.join(format!("{id}.json")).exists());

    let removing = {
        let runtimes = Arc::clone(&runtimes);
        tokio::spawn(async move { runtimes.remove("dl").await })
    };
    let _ = release.send(());
    removing.await.unwrap();

    assert!(runtimes.get("dl").await.is_none());
    assert!(runtimes.with_job(&id).await.is_none());
    assert!(!jobs.exists(), "the saved jobs are gone");
    let refused = engine.add(&xml, "Late.Job", "kownip", false, Verify::Full);
    assert!(refused.is_err(), "the removed downloader adds nothing");
    assert!(!jobs.exists(), "nothing was written to its folder");
}

/// Fires each time a job of any of `runtimes`' downloaders completes or fails.
fn settled(runtimes: &UsenetRuntimes) -> Arc<tokio::sync::Notify> {
    let settled = Arc::new(tokio::sync::Notify::new());
    let hook = Arc::clone(&settled);
    runtimes.on_settled(move || hook.notify_one());
    settled
}

/// `f`, failing the test if it takes over 30 s.
async fn within<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(30), f)
        .await
        .expect("did not happen in time")
}

fn downloaded(folder: &std::path::Path, job: &str) -> Vec<u8> {
    let dir = folder.join("kownip").join(job);
    let files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    std::fs::read(&files[0]).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_shows_in_the_snapshot_by_server_job_and_rate() {
    let data = mkv(ARTICLE * 8);
    let articles = post("snap", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, runtime) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let engine = runtime.engine();
    let settled = settled(&runtimes);

    let idle = runtime.snapshot().await;
    assert!(!idle.paused && idle.jobs.is_empty() && idle.warnings.is_empty());
    assert_eq!(idle.speed_limit_bytes_per_second, None);
    assert_eq!(idle.rate_history.len(), 300);
    assert_eq!(idle.working_folder, folder.path());
    assert!(idle.free_bytes.is_some_and(|free| free > 0));
    assert_eq!(idle.servers.len(), 1);
    assert_eq!(idle.servers[0].id, "news");
    assert_eq!(idle.servers[0].articles.ok, 0);

    let id = engine
        .add(&xml, "The.Movie.2021", "kownip", false, Verify::Full)
        .unwrap();
    within(settled.notified()).await;

    let snapshot = runtime.snapshot().await;
    let [job] = snapshot.jobs.as_slice() else {
        panic!("one job: {:?}", snapshot.jobs)
    };
    assert_eq!(job.id, id);
    assert_eq!(job.state, JobState::Completed);
    assert_eq!(job.articles_done, 8);
    assert_eq!(job.articles_missing, 0);
    assert_eq!(job.total_bytes, Some(data.len() as u64));
    assert_eq!(job.remaining_bytes, Some(0));
    assert!(job.finished_at.is_some_and(|at| at >= job.added_at));
    assert_eq!(snapshot.remaining_bytes, 0);
    assert_eq!(snapshot.downloads, 0);

    // The server counted the articles of the check and of the download, and their bytes.
    let server = &snapshot.servers[0];
    assert!(server.articles.ok >= 8, "{:?}", server.articles);
    assert_eq!((server.articles.missing, server.articles.failed), (0, 0));
    assert!(server.bytes >= data.len() as u64);
    // Every byte the server delivered, for the check and the download, is in the
    // history, in the last seconds.
    assert_eq!(snapshot.rate_history.iter().sum::<u64>(), server.bytes);
    assert_eq!(server.error, None);
    assert!(snapshot.warnings.is_empty(), "{:?}", snapshot.warnings);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_missing_article_fails_the_job_and_is_counted_and_warned_about() {
    let data = mkv(ARTICLE * 8);
    let articles = post("gone", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    // The header check reads the first articles and the tail; the fourth is only
    // reached by the download.
    let mut served = articles.clone();
    served.remove(4);
    let nntp = LoopbackServer::start(served).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, runtime) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let engine = runtime.engine();
    let settled = settled(&runtimes);

    let id = engine
        .add(&xml, "The.Movie.2021", "kownip", false, Verify::Header)
        .unwrap();
    within(settled.notified()).await;

    let snapshot = runtime.snapshot().await;
    let job = &snapshot.jobs[0];
    assert_eq!(job.state, JobState::Failed, "{:?}", job.message);
    assert_eq!(job.articles_missing, 1);
    assert_eq!(job.articles_done, 4, "the four before it were written");
    assert!(job.message.is_some());
    assert!(snapshot.servers[0].articles.missing >= 1);

    let [warning] = snapshot.warnings.as_slice() else {
        panic!("one warning: {:?}", snapshot.warnings)
    };
    assert_eq!(warning.level, Level::Error);
    assert_eq!(warning.job.as_deref(), Some(id.as_str()));
    assert!(
        warning.text.starts_with("The.Movie.2021: "),
        "{}",
        warning.text
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pause_holds_the_check_and_asks_no_server_until_it_ends() {
    let data = mkv(ARTICLE * 8);
    let articles = post("hold", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, runtime) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let engine = runtime.engine();
    let settled = settled(&runtimes);

    runtime.set_pause(Some(Pause::Indefinite));
    engine
        .add(&xml, "The.Movie.2021", "kownip", false, Verify::Full)
        .unwrap();
    within(runtime.wait_parked(1)).await;

    let held = runtime.snapshot().await;
    assert!(held.paused);
    assert_eq!(held.resume_at, None);
    assert_eq!(held.jobs[0].state, JobState::Waiting);
    assert_eq!(held.jobs[0].step.as_deref(), Some("Paused"));
    assert_eq!(nntp.body_commands() + nntp.stat_commands(), 0);

    runtime.set_pause(None);
    within(settled.notified()).await;
    let done = runtime.snapshot().await;
    assert!(!done.paused);
    assert_eq!(done.jobs[0].state, JobState::Completed);
    assert_eq!(downloaded(folder.path(), "The.Movie.2021"), data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pause_stops_a_download_at_the_next_article_and_it_goes_on_whole() {
    let data = mkv(ARTICLE * 8);
    let articles = post("mid", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, runtime) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let engine = runtime.engine();
    let settled = settled(&runtimes);

    // The download's read-ahead asks for the sixth article, which waits; the check
    // never asks for it.
    let (arrived, release) = nntp.hold_article(&articles[5].message_id);
    engine
        .add(&xml, "The.Movie.2021", "kownip", false, Verify::Header)
        .unwrap();
    within(arrived).await.unwrap();
    runtime.set_pause(Some(Pause::Indefinite));
    let _ = release.send(());
    within(runtime.wait_parked(1)).await;

    let held = runtime.snapshot().await;
    let job = &held.jobs[0];
    assert_eq!(job.state, JobState::Waiting);
    // The reader cannot pass the held article before the pause was set, so it stopped
    // at the next boundary, short of the end; what it wrote is whole articles.
    assert!(job.articles_done <= 6, "{job:?}");
    assert_eq!(
        job.remaining_bytes,
        Some((8 - job.articles_done) * ARTICLE as u64)
    );
    assert_eq!(held.downloads, 0, "a held download is no activity");
    assert!(!runtime.busy());

    runtime.set_pause(None);
    within(settled.notified()).await;
    let done = runtime.snapshot().await;
    assert_eq!(done.jobs[0].state, JobState::Completed);
    assert_eq!(done.jobs[0].articles_done, 8, "{:?}", done.jobs[0]);
    assert_eq!(downloaded(folder.path(), "The.Movie.2021"), data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_timed_pause_reports_when_it_ends() {
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let runtime = runtimes.ensure(&downloader("dl", vec![])).await.unwrap();
    let at = std::time::SystemTime::now() + Duration::from_secs(3600);
    runtime.set_pause(Some(Pause::Until(at)));
    let snapshot = runtime.snapshot().await;
    assert!(snapshot.paused);
    assert_eq!(snapshot.resume_at, Some(at));
    assert_eq!(runtime.pause(), Some(Pause::Until(at)));

    runtime.set_pause(Some(Pause::Until(
        std::time::SystemTime::now() - Duration::from_secs(1),
    )));
    assert!(!runtime.snapshot().await.paused);
    assert_eq!(runtime.pause(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn controls_read_and_applied_together_and_a_failed_read_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let runtime = runtimes.ensure(&downloader("dl", vec![])).await.unwrap();
    runtime
        .apply_controls(async { Ok::<_, ()>((Some(Pause::Indefinite), Some(4096))) })
        .await
        .unwrap();
    assert_eq!(runtime.pause(), Some(Pause::Indefinite));
    assert_eq!(runtime.speed_limit(), Some(4096));

    let failed = runtime
        .apply_controls(async { Err::<(Option<Pause>, Option<u64>), _>("gone") })
        .await;
    assert_eq!(failed, Err("gone"));
    assert_eq!(runtime.pause(), Some(Pause::Indefinite));
    assert_eq!(runtime.speed_limit(), Some(4096));

    runtime
        .apply_controls(async { Ok::<_, ()>((None, None)) })
        .await
        .unwrap();
    assert_eq!(runtime.pause(), None);
    assert_eq!(runtime.speed_limit(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_speed_limit_slows_downloads_and_not_playback_and_a_change_applies_at_once() {
    let data = mkv(ARTICLE * 8);
    let articles = post("slow", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, runtime) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let engine = runtime.engine();
    let settled = settled(&runtimes);

    // An on-demand copy to play while the download is limited.
    let od = engine
        .add(&xml, "The.Movie.OD", "kownip", true, Verify::Full)
        .unwrap();
    within(settled.notified()).await;
    let files = engine.files(&od).unwrap();

    // 1 KiB/s: the download of 128 KiB would take over two minutes.
    runtime.set_speed_limit(Some(1024));
    assert_eq!(
        runtime.snapshot().await.speed_limit_bytes_per_second,
        Some(1024)
    );
    engine
        .add(&xml, "The.Movie.2021", "kownip", false, Verify::Header)
        .unwrap();

    // Playback is not charged: 64 KiB are read while the download waits on its limit.
    let mut reader = runtime
        .open_stored(&files[0].1, &files[0].0, Some(&od))
        .unwrap();
    let mut buf = vec![0u8; 64 * 1024];
    within(reader.read_exact(&mut buf)).await.unwrap();
    assert_eq!(buf, data[..64 * 1024]);
    assert!(
        settled_count(&runtime).await == 0,
        "the download is still limited"
    );

    // Lifting the limit frees the running download at once.
    runtime.set_speed_limit(None);
    within(settled.notified()).await;
    assert_eq!(downloaded(folder.path(), "The.Movie.2021"), data);
}

/// Jobs of `runtime` that are over and are downloads.
async fn settled_count(runtime: &UsenetRuntime) -> usize {
    runtime
        .snapshot()
        .await
        .jobs
        .iter()
        .filter(|j| !j.is_active() && j.name == "The.Movie.2021")
        .count()
}

// ---- one downloader per download client ----

/// Reads all of `articles` (`len` bytes in `article`-byte posts) through a
/// playback stream of `runtime`.
async fn play(
    runtime: &UsenetRuntime,
    articles: &[Article],
    len: usize,
    article: usize,
) -> Vec<u8> {
    let layout = StoredLayout::from_json(&plain_layout(articles, len, article)).unwrap();
    let mut reader = runtime.open_stored(&layout, "movie.mkv", None).unwrap();
    let mut got = Vec::new();
    within(reader.read_to_end(&mut got)).await.unwrap();
    got
}

/// Two download clients on the same provider account (same host, port and
/// login) are two downloaders, each with its own `N` connections: the provider
/// sees `2N`, where one shared set would be `N`. Each keeps its `N` open
/// (kept-open connections) while both stream reads that want more, so a
/// downloader that went over `N` would put the provider above `2N`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_downloaders_on_one_account_each_open_their_own_connections() {
    const N: usize = 2;
    let article = 256 << 10;
    let data_a = mkv(16 * article);
    let data_b: Vec<u8> = data_a.iter().map(|b| b ^ 0x5A).collect();
    let articles_a = post("own-a", "a.mkv", &data_a, article);
    let articles_b = post("own-b", "b.mkv", &data_b, article);
    let slow = Impairment {
        response_delay: Duration::from_millis(20),
        ..Default::default()
    };
    let nntp = LoopbackServer::start_impaired(articles_a.iter().chain(&articles_b).cloned(), slow)
        .await
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let on_account = |id: &str| Server {
        idle_connections: N,
        ..account(id, nntp.addr().port(), N, 0)
    };
    let a = runtimes
        .ensure(&downloader("a", vec![on_account("a-news")]))
        .await
        .unwrap();
    let b = runtimes
        .ensure(&downloader("b", vec![on_account("b-news")]))
        .await
        .unwrap();
    open_now(&nntp, 2 * N).await;

    // A playback read keeps more than 2 articles in flight when it may
    // (a_playback_read_keeps_the_window_in_flight), so each wants more than N.
    let (got_a, got_b) = tokio::join!(
        play(&a, &articles_a, data_a.len(), article),
        play(&b, &articles_b, data_b.len(), article),
    );
    assert!(got_a == data_a && got_b == data_b, "each read its file");
    assert_eq!(nntp.peak_connections(), 2 * N);
    for runtime in [&a, &b] {
        let snapshot = runtime.snapshot().await;
        assert_eq!(snapshot.servers[0].connections.limit, N);
        assert!(snapshot.servers[0].connections.open <= N);
    }
}

/// An article the priority 0 account lacks comes from the priority 1 account,
/// which is asked for nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_priority_1_account_is_asked_only_for_what_priority_0_lacks() {
    let data = mkv(ARTICLE * 8);
    let articles = post("prio", "movie.mkv", &data, ARTICLE);
    let mut lacking = articles.clone();
    let gone = lacking.remove(3).message_id;
    let first = LoopbackServer::start(lacking).await.unwrap();
    let second = LoopbackServer::start(articles.clone()).await.unwrap();
    let asked_second = counting_proxy(second.addr(), Duration::ZERO).await;
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let dl = runtimes
        .ensure(&downloader(
            "dl",
            vec![
                account("second", asked_second.addr.port(), 4, 1),
                account("first", first.addr().port(), 4, 0),
            ],
        ))
        .await
        .unwrap();

    assert!(play(&dl, &articles, data.len(), ARTICLE).await == data);
    let asked: Vec<String> = asked_second
        .bodies
        .lock()
        .unwrap()
        .iter()
        .map(|id| id.trim_matches(['<', '>']).to_string())
        .collect();
    assert_eq!(asked, vec![gone]);
    assert!(first.body_commands() >= articles.len() - 1);
}

/// Two accounts at the same priority both serve the articles of one read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn accounts_of_equal_priority_share_the_load() {
    let data = mkv(ARTICLE * 32);
    let articles = post("share", "movie.mkv", &data, ARTICLE);
    let slow = Impairment {
        response_delay: Duration::from_millis(10),
        ..Default::default()
    };
    let one = LoopbackServer::start_impaired(articles.clone(), slow)
        .await
        .unwrap();
    let two = LoopbackServer::start_impaired(articles.clone(), slow)
        .await
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let dl = runtimes
        .ensure(&downloader(
            "dl",
            vec![
                account("one", one.addr().port(), 2, 0),
                account("two", two.addr().port(), 2, 0),
            ],
        ))
        .await
        .unwrap();

    assert!(play(&dl, &articles, data.len(), ARTICLE).await == data);
    let (by_one, by_two) = (one.body_commands(), two.body_commands());
    assert!(by_one > 0 && by_two > 0, "{by_one} and {by_two}");
    assert!(by_one + by_two >= articles.len());
}

/// Downloaders "a" and "b" in download mode, each on its own account of `nntp`.
async fn two_downloaders(
    runtimes: &UsenetRuntimes,
    nntp: &LoopbackServer,
) -> (Arc<UsenetRuntime>, Arc<UsenetRuntime>) {
    let port = nntp.addr().port();
    let a = runtimes
        .ensure(&downloader("a", vec![account("a-news", port, 4, 0)]))
        .await
        .unwrap();
    let b = runtimes
        .ensure(&downloader("b", vec![account("b-news", port, 4, 0)]))
        .await
        .unwrap();
    (a, b)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pausing_one_downloader_leaves_another_downloading() {
    let data = mkv(ARTICLE * 8);
    let articles = post("pause-one", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let settled = settled(&runtimes);
    let (a, b) = two_downloaders(&runtimes, &nntp).await;

    a.set_pause(Some(Pause::Indefinite));
    a.engine()
        .add(&xml, "Held.Movie", "kownip", false, Verify::Full)
        .unwrap();
    within(a.wait_parked(1)).await;
    b.engine()
        .add(&xml, "Free.Movie", "kownip", false, Verify::Full)
        .unwrap();
    within(settled.notified()).await;

    let free = b.snapshot().await;
    assert!(!free.paused);
    assert_eq!(free.jobs[0].state, JobState::Completed);
    assert_eq!(downloaded(folder.path(), "Free.Movie"), data);
    let held = a.snapshot().await;
    assert!(held.paused);
    assert_eq!(held.jobs[0].state, JobState::Waiting);
    assert_eq!(held.jobs[0].articles_done, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_speed_limit_on_one_downloader_does_not_limit_another() {
    let data = mkv(ARTICLE * 8);
    let articles = post("limit-one", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let settled = settled(&runtimes);
    let (a, b) = two_downloaders(&runtimes, &nntp).await;

    // 1 KiB/s: a's download of 128 KiB would take over two minutes.
    a.set_speed_limit(Some(1024));
    a.engine()
        .add(&xml, "Slow.Movie", "kownip", false, Verify::Header)
        .unwrap();
    b.engine()
        .add(&xml, "Fast.Movie", "kownip", false, Verify::Header)
        .unwrap();
    within(settled.notified()).await;

    assert_eq!(downloaded(folder.path(), "Fast.Movie"), data);
    assert_eq!(b.snapshot().await.speed_limit_bytes_per_second, None);
    let limited = a.snapshot().await;
    assert_eq!(limited.speed_limit_bytes_per_second, Some(1024));
    assert!(limited.jobs[0].is_active(), "{:?}", limited.jobs[0]);

    // a's own limit was what held it.
    a.set_speed_limit(None);
    within(settled.notified()).await;
    assert_eq!(downloaded(folder.path(), "Slow.Movie"), data);
}

/// Waits until the accounts of `dl` delivered `bytes`, and nothing more is on its way.
async fn delivered(dl: &UsenetRuntime, bytes: usize) -> UsenetSnapshot {
    let quiet = async {
        loop {
            let s = dl.snapshot().await;
            if s.servers[0].bytes >= bytes as u64 && s.servers[0].connections.busy == 0 {
                return s;
            }
            tokio::task::yield_now().await;
        }
    };
    let s = tokio::time::timeout(Duration::from_secs(10), quiet)
        .await
        .expect("the accounts delivered it");
    assert_eq!(s.servers[0].bytes, bytes as u64);
    s
}

/// A stream is listed until it is dropped, with what the accounts delivered for it: the
/// read-ahead too, and nothing for what it reads again from the article cache.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_open_playback_stream_is_listed_with_what_its_accounts_delivered() {
    let data = mkv(ARTICLE * 8);
    let articles = post("listed", "movie.mkv", &data, ARTICLE);
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, dl) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let layout = StoredLayout::from_json(&plain_layout(&articles, data.len(), ARTICLE)).unwrap();
    let header = LayoutHeader {
        database: "db-1".into(),
        file_id: "file-1".into(),
        library_id: "lib-1".into(),
        library_root: "/media/movies".into(),
        rel_path: "Movie (2021)/Movie (2021).mkv".into(),
        name: "movie.mkv".into(),
        size: 0,
        job: None,
        layout_key: String::new(),
        target: None,
    };
    let stored = runtimes.store_layout(&header, &layout).unwrap();
    assert!(dl.snapshot().await.open_streams.is_empty());

    let mut stream = dl
        .open_stream("file-1", &stored.layout_key, "movie.mkv", None)
        .await
        .unwrap();
    let mut buf = vec![0u8; 1000];
    stream.read_exact(&mut buf).await.unwrap();
    let listed = dl.snapshot().await.open_streams;
    let [open] = listed.as_slice() else {
        panic!("one open stream: {listed:?}")
    };
    assert_eq!(
        (open.file_id.as_str(), open.name.as_str()),
        ("file-1", "movie.mkv")
    );
    // The opening window is the whole file.
    let open = delivered(&dl, data.len()).await.open_streams.remove(0);
    assert_eq!(open.bytes_read, data.len() as u64);

    let mut more = vec![0u8; 30_000];
    stream.read_exact(&mut more).await.unwrap();
    assert_eq!(more, data[1000..31_000]);
    let open = delivered(&dl, data.len()).await.open_streams.remove(0);
    assert_eq!(open.bytes_read, data.len() as u64);

    drop(stream);
    assert!(dl.snapshot().await.open_streams.is_empty());
}

/// While a stream is read, no snapshot shows bytes on its account that the stream does not have.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_snapshot_never_shows_more_on_the_account_than_on_its_stream() {
    const SMALL: usize = 512;
    let data = mkv(SMALL * 8000);
    let articles = post("agree", "movie.mkv", &data, SMALL);
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, dl) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let layout = StoredLayout::from_json(&plain_layout(&articles, data.len(), SMALL)).unwrap();
    let stored = runtimes.store_layout(&header("file-1"), &layout).unwrap();
    let mut stream = dl
        .open_stream("file-1", &stored.layout_key, "movie.mkv", None)
        .await
        .unwrap();
    let read = tokio::spawn(async move {
        let mut all = Vec::new();
        stream.read_to_end(&mut all).await.unwrap();
        (stream, all)
    });
    let mut during = 0;
    while !read.is_finished() {
        let s = dl.snapshot().await;
        let (account, stream) = (s.servers[0].bytes, s.open_streams[0].bytes_read);
        assert!(
            account <= stream,
            "{account} on the account, {stream} on the stream"
        );
        during += usize::from(account > 0 && account < data.len() as u64);
        tokio::task::yield_now().await;
    }
    assert!(
        during > 0,
        "no snapshot was taken while the stream was read"
    );
    let (_stream, all) = read.await.unwrap();
    assert!(all == data);
}

/// The header of `file_id`'s layout in [`stored_file`].
fn header(file_id: &str) -> LayoutHeader {
    LayoutHeader {
        database: "db-1".into(),
        file_id: file_id.into(),
        library_id: "lib-1".into(),
        library_root: "/media/movies".into(),
        rel_path: format!("{file_id}.mkv"),
        name: "movie.mkv".into(),
        size: 0,
        job: None,
        layout_key: String::new(),
        target: None,
    }
}

/// Stores the post list of `data` (posted as `articles`) for `file_id`; returns
/// its layout key.
fn stored_file(
    runtimes: &UsenetRuntimes,
    file_id: &str,
    articles: &[Article],
    len: usize,
) -> String {
    let layout = StoredLayout::from_json(&plain_layout(articles, len, ARTICLE)).unwrap();
    runtimes
        .store_layout(&header(file_id), &layout)
        .unwrap()
        .layout_key
}

/// The readers vod's pool opens on one file are one entry on the downloader's page:
/// their bytes and rates summed, since the first opened, with their number. An article
/// that several readers read counts once: the accounts delivered it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_readers_of_one_file_are_one_entry() {
    let data = mkv(ARTICLE * 8);
    let articles = post("pooled", "movie.mkv", &data, ARTICLE);
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, dl) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let key = stored_file(&runtimes, "file-1", &articles, data.len());
    let other = stored_file(&runtimes, "file-2", &articles, data.len());

    let mut readers = Vec::new();
    for (n, at) in [
        (1000usize, 0u64),
        (2000, 40_000),
        (3000, 80_000),
        (4000, 120_000),
    ] {
        let mut r = dl
            .open_stream("file-1", &key, "movie.mkv", None)
            .await
            .unwrap();
        r.seek(std::io::SeekFrom::Start(at)).await.unwrap();
        let mut buf = vec![0u8; n];
        r.read_exact(&mut buf).await.unwrap();
        assert_eq!(buf, data[at as usize..at as usize + n]);
        readers.push(r);
    }
    let mut second = dl
        .open_stream("file-2", &other, "movie.mkv", None)
        .await
        .unwrap();
    second.read_exact(&mut [0u8; 500]).await.unwrap();

    let listed = delivered(&dl, data.len()).await.open_streams;
    let [first, two] = listed.as_slice() else {
        panic!("one entry per file: {listed:?}")
    };
    assert_eq!(
        (first.file_id.as_str(), first.readers, first.bytes_read),
        ("file-1", 4, data.len() as u64)
    );
    assert_eq!(
        (two.file_id.as_str(), two.readers, two.bytes_read),
        ("file-2", 1, 0),
        "the same articles, from the cache"
    );
    assert!(first.opened_at <= two.opened_at);

    // A reader that closes leaves the file listed with what was delivered for it.
    readers.truncate(1);
    let listed = dl.snapshot().await.open_streams;
    assert_eq!(
        (listed[0].readers, listed[0].bytes_read),
        (1, data.len() as u64)
    );
    assert_eq!(listed[0].opened_at, first.opened_at);
    readers.clear();
    let listed = dl.snapshot().await.open_streams;
    let [only] = listed.as_slice() else {
        panic!("file-1 is gone with its last reader: {listed:?}")
    };
    assert_eq!(only.file_id, "file-2");
}

/// Reads `len` bytes at `at` through vod's reader on a blocking thread, as vod
/// does (a small read when `small`).
async fn pooled_read(
    reader: &Arc<moss_vodengine::storage::stream::BlockingReader>,
    at: u64,
    len: usize,
    small: bool,
) -> Vec<u8> {
    let reader = Arc::clone(reader);
    tokio::task::spawn_blocking(move || {
        let mut buf = vec![0u8; len];
        let n = if small {
            reader.read_small(&mut buf, at)
        } else {
            reader.read_at(&mut buf, at)
        }
        .unwrap();
        assert_eq!(n, len);
        buf
    })
    .await
    .unwrap()
}

/// A downloader's stream that counts in `closed` once it is dropped.
struct Closing {
    inner: Option<std::pin::Pin<Box<dyn moss_vodengine::storage::stream::Stream>>>,
    closed: Arc<tokio::sync::watch::Sender<usize>>,
}

impl Closing {
    fn inner(&mut self) -> std::pin::Pin<&mut dyn moss_vodengine::storage::stream::Stream> {
        self.inner.as_mut().expect("open").as_mut()
    }
}

impl Drop for Closing {
    fn drop(&mut self) {
        drop(self.inner.take());
        self.closed.send_modify(|n| *n += 1);
    }
}

impl tokio::io::AsyncRead for Closing {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        self.get_mut().inner().poll_read(cx, buf)
    }
}

impl tokio::io::AsyncSeek for Closing {
    fn start_seek(self: std::pin::Pin<&mut Self>, at: std::io::SeekFrom) -> std::io::Result<()> {
        self.get_mut().inner().start_seek(at)
    }

    fn poll_complete(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        self.get_mut().inner().poll_complete(cx)
    }
}

impl moss_vodengine::storage::stream::Stream for Closing {
    fn set_end(self: std::pin::Pin<&mut Self>, end: u64) {
        self.get_mut().inner().set_end(end);
    }
}

/// A player stops while vod keeps the file open: `IDLE_CLOSE` after the last read
/// the file leaves the downloader's page and the downloader is no longer busy. A
/// later read opens a reader again and lists the file again.
#[tokio::test]
async fn a_file_left_open_unread_frees_the_downloader() {
    use moss_vodengine::storage::stream::IDLE_CLOSE;
    let data = mkv(ARTICLE * 8);
    let articles = post("idle", "movie.mkv", &data, ARTICLE);
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, dl) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let key = stored_file(&runtimes, "file-1", &articles, data.len());
    let closed = Arc::new(tokio::sync::watch::Sender::new(0));
    let reader = vod_file(&dl, "file-1", &key, data.len(), &closed).await;

    tokio::time::pause();
    // A probe's small read, then playback from the start: two readers.
    assert_eq!(
        pooled_read(&reader, 100_000, 4096, true).await,
        data[100_000..104_096]
    );
    assert_eq!(pooled_read(&reader, 0, 32_000, false).await, data[..32_000]);
    let listed = dl.snapshot().await.open_streams;
    let [file] = listed.as_slice() else {
        panic!("one entry: {listed:?}")
    };
    assert_eq!(file.readers, 2);
    assert!(dl.busy());

    tokio::time::advance(IDLE_CLOSE - Duration::from_millis(1)).await;
    assert_eq!(
        dl.snapshot().await.open_streams.len(),
        1,
        "listed until IDLE_CLOSE"
    );
    assert!(dl.busy());

    tokio::time::advance(Duration::from_millis(1)).await;
    tokio::time::timeout(
        Duration::from_millis(1),
        closed.subscribe().wait_for(|n| *n == 2),
    )
    .await
    .expect("both readers close at IDLE_CLOSE")
    .unwrap();
    assert!(!dl.busy());
    assert!(dl.snapshot().await.open_streams.is_empty());
    assert_eq!(
        reader.streams(),
        0,
        "the file is still open, with no reader"
    );

    // Playback goes on: the bytes are right and the file is listed again.
    tokio::time::resume();
    assert_eq!(
        pooled_read(&reader, 32_000, 32_000, false).await,
        data[32_000..64_000]
    );
    let listed = dl.snapshot().await.open_streams;
    let [file] = listed.as_slice() else {
        panic!("listed again: {listed:?}")
    };
    assert_eq!(
        (file.readers, file.bytes_read),
        (1, 0),
        "a new entry, read from the cache"
    );
    assert!(dl.busy());
}

/// `streams` counts the files streamed, as `open_streams` lists them, not their
/// readers: vod's pool opens several on one file. When the readers close at
/// `IDLE_CLOSE`, the count drops to 0 with the list.
#[tokio::test]
async fn streams_counts_files_not_readers() {
    use moss_vodengine::storage::stream::IDLE_CLOSE;
    let data = mkv(ARTICLE * 8);
    let articles = post("counted", "movie.mkv", &data, ARTICLE);
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, dl) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let first_key = stored_file(&runtimes, "file-1", &articles, data.len());
    let second_key = stored_file(&runtimes, "file-2", &articles, data.len());
    let closed = Arc::new(tokio::sync::watch::Sender::new(0));
    let first = vod_file(&dl, "file-1", &first_key, data.len(), &closed).await;

    tokio::time::pause();
    // A probe's small read, then playback from the start: two readers, one file.
    pooled_read(&first, 100_000, 4096, true).await;
    pooled_read(&first, 0, 32_000, false).await;
    let snapshot = dl.snapshot().await;
    let [file] = snapshot.open_streams.as_slice() else {
        panic!("one entry: {:?}", snapshot.open_streams)
    };
    assert_eq!(file.readers, 2);
    assert_eq!(snapshot.streams, 1, "one file, however many readers");

    let second = vod_file(&dl, "file-2", &second_key, data.len(), &closed).await;
    pooled_read(&second, 0, 32_000, false).await;
    let snapshot = dl.snapshot().await;
    assert_eq!(snapshot.open_streams.len(), 2);
    assert_eq!(snapshot.streams, 2);

    tokio::time::advance(IDLE_CLOSE).await;
    tokio::time::timeout(
        Duration::from_millis(1),
        closed.subscribe().wait_for(|n| *n == 3),
    )
    .await
    .expect("every reader closes at IDLE_CLOSE")
    .unwrap();
    let snapshot = dl.snapshot().await;
    assert!(snapshot.open_streams.is_empty());
    assert_eq!(snapshot.streams, 0);
}

/// vod's open file `file_id` (layout `key`, `len` bytes): a pool whose readers
/// the downloader opens, as the app's opener does
/// (crates/acquisition/src/streams.rs). `closed` counts the readers the pool
/// dropped.
async fn vod_file(
    dl: &Arc<UsenetRuntime>,
    file_id: &str,
    key: &str,
    len: usize,
    closed: &Arc<tokio::sync::watch::Sender<usize>>,
) -> Arc<moss_vodengine::storage::stream::BlockingReader> {
    use moss_vodengine::storage::stream::{BlockingReader, Reopen, Stream, POOL_STREAMS};
    let closing = {
        let closed = Arc::clone(closed);
        move |inner| -> std::pin::Pin<Box<dyn Stream>> {
            Box::pin(Closing {
                inner: Some(inner),
                closed: Arc::clone(&closed),
            })
        }
    };
    let handle = tokio::runtime::Handle::current();
    let open = {
        let (dl, file_id, key, handle, closing) = (
            Arc::clone(dl),
            file_id.to_string(),
            key.to_string(),
            handle.clone(),
            closing.clone(),
        );
        move || {
            let (dl, file_id, key) = (Arc::clone(&dl), file_id.clone(), key.clone());
            let (tx, rx) = std::sync::mpsc::channel();
            handle.spawn(async move {
                let _ = tx.send(dl.open_stream(&file_id, &key, "movie.mkv", None).await);
            });
            rx.recv().unwrap().map(&closing).map_err(|e| e.to_string())
        }
    };
    let first = closing(
        dl.open_stream(file_id, key, "movie.mkv", None)
            .await
            .unwrap(),
    );
    let reopen: Reopen = Arc::new(open);
    Arc::new(BlockingReader::new(first, handle, len as u64).with_pool(reopen, POOL_STREAMS))
}

/// An on-demand downloader's work is its streams: the bytes a stream reads from the
/// accounts are the downloader's rate, and bytes served again from the shared cache
/// are neither in it nor in the stream's own count: no account delivered them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_counts_in_the_downloader_rate_with_the_bytes_its_accounts_delivered() {
    let data = mkv(ARTICLE * 8);
    let articles = post("rated", "movie.mkv", &data, ARTICLE);
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let (runtimes, dl) =
        start_runtime(&server(nntp.addr().port()), folder.path().to_path_buf()).await;
    let layout = StoredLayout::from_json(&plain_layout(&articles, data.len(), ARTICLE)).unwrap();
    let header = LayoutHeader {
        database: "db-1".into(),
        file_id: "file-1".into(),
        library_id: "lib-1".into(),
        library_root: "/media/movies".into(),
        rel_path: "Movie (2021)/Movie (2021).mkv".into(),
        name: "movie.mkv".into(),
        size: 0,
        job: None,
        layout_key: String::new(),
        target: None,
    };
    let stored = runtimes.store_layout(&header, &layout).unwrap();
    let history = |s: &UsenetSnapshot| s.rate_history.iter().sum::<u64>();
    assert_eq!(history(&dl.snapshot().await), 0);

    let mut stream = dl
        .open_stream("file-1", &stored.layout_key, "movie.mkv", None)
        .await
        .unwrap();
    let mut read = vec![0u8; data.len()];
    stream.read_exact(&mut read).await.unwrap();
    assert_eq!(read, data);
    let first = dl.snapshot().await;
    assert_eq!(first.downloads, 0, "no download ran");
    assert_eq!(first.servers[0].bytes, data.len() as u64);
    assert_eq!(history(&first), data.len() as u64);

    assert_eq!(first.open_streams[0].bytes_read, data.len() as u64);

    // The same bytes again come from the shared cache.
    stream.seek(std::io::SeekFrom::Start(0)).await.unwrap();
    stream.read_exact(&mut read).await.unwrap();
    let again = dl.snapshot().await;
    assert_eq!(again.open_streams[0].bytes_read, data.len() as u64);
    assert_eq!(again.servers[0].bytes, data.len() as u64);
    assert_eq!(history(&again), data.len() as u64);
}

/// A client switched off after an adapter read it on: the adapter does not start
/// its downloader again (it would hold its connections until the next sync).
#[tokio::test]
async fn an_adapter_that_read_a_client_on_does_not_start_it_once_switched_off() {
    use crate::DownloadClient as _;

    let nntp = LoopbackServer::start(Vec::new()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let servers = vec![server(nntp.addr().port())];
    runtimes
        .ensure(&downloader("dl", servers.clone()))
        .await
        .unwrap();
    let adapter = super::engine_usenet::BuiltinUsenet::new(
        crate::Connection {
            client_id: "dl".into(),
            enabled: true,
            servers,
            ..Default::default()
        },
        Some(Arc::clone(&runtimes)),
    );

    runtimes.stop("dl").await;

    assert!(adapter.items().await.is_err());
    assert!(
        runtimes.get("dl").await.is_none(),
        "the downloader started again"
    );
}

/// Switching a downloader off then on again: the old downloader's job task has
/// ended before the new one loads the job, so the job never runs twice, and it
/// finishes whole on the new one.
#[tokio::test]
async fn off_then_on_runs_a_job_in_one_downloader_at_a_time() {
    use futures_util::FutureExt as _;

    let data = mkv(ARTICLE * 8);
    let articles = post("off-on", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let settled = settled(&runtimes);
    let config = downloader("dl", vec![server(nntp.addr().port())]);
    let old = runtimes.ensure(&config).await.unwrap();

    let (arrived, release) = nntp.hold_article(&articles[5].message_id);
    let id = old
        .engine()
        .add(&xml, "Off.On", "kownip", false, Verify::Full)
        .unwrap();
    within(arrived).await.unwrap();

    runtimes.stop("dl").await;
    assert!(
        old.engine().halt_and_wait().now_or_never().is_some(),
        "a job task of the stopped downloader still runs"
    );

    let new = runtimes.ensure(&config).await.unwrap();
    let _ = release.send(());
    within(settled.notified()).await;
    let item = wait_done(new.engine(), &id).await;
    assert_eq!(item.status, ItemStatus::Completed, "{:?}", item.message);
    assert_eq!(downloaded(folder.path(), "Off.On"), data);
}

/// A remove still waiting for its job's task when the downloader is switched off
/// then on: the stop waits for the remove, so the new downloader does not load
/// the removed job from its saved file and run it again.
#[tokio::test]
async fn a_remove_in_flight_when_switched_off_and_on_does_not_bring_the_job_back() {
    let data = mkv(ARTICLE * 8);
    let articles = post("rm-off-on", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles.clone()).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = UsenetRuntimes::new(folder.path().to_path_buf());
    let config = downloader("dl", vec![server(nntp.addr().port())]);
    let old = runtimes.ensure(&config).await.unwrap();

    let (arrived, _release) = nntp.hold_article(&articles[5].message_id);
    let id = old
        .engine()
        .add(&xml, "Removed", "kownip", false, Verify::Full)
        .unwrap();
    within(arrived).await.unwrap();

    // The remove takes the job out and waits for its task: polled once here, it
    // goes on as a task of its own once this test yields.
    let mut removing = {
        let engine = Arc::clone(old.engine());
        let id = id.clone();
        Box::pin(async move { engine.remove(&id, true).await })
    };
    assert!(futures_util::poll!(removing.as_mut()).is_pending());
    assert!(old.engine().items("kownip").is_empty());
    let removing = tokio::spawn(removing);

    runtimes.stop("dl").await;
    let new = runtimes.ensure(&config).await.unwrap();
    within(removing).await.unwrap().unwrap();

    assert!(
        new.engine().items("kownip").is_empty(),
        "the removed job runs again"
    );
    let saved = folder
        .path()
        .join(".jobs")
        .join(safe("dl"))
        .join(format!("{id}.json"));
    // Once the new downloader is stopped too, nothing that could save the job
    // is left running: the stop returns after its in-flight work has ended.
    runtimes.stop("dl").await;
    assert!(!saved.exists(), "the removed job was saved back");
}

/// An add still reading its NZB when the downloader is switched off and then
/// deleted: the stop waits for it, so the deleted downloader's folder gets no
/// job file after the delete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_add_in_flight_when_switched_off_and_deleted_leaves_no_job_file() {
    let data = mkv(ARTICLE * 2);
    let articles = post("add-off-del", "movie.mkv", &data, ARTICLE);
    let xml = nzb("movie.mkv", &articles, data.len());
    let nntp = LoopbackServer::start(articles).await.unwrap();
    let folder = tempfile::tempdir().unwrap();
    let runtimes = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let runtime = runtimes
        .ensure(&downloader("dl", vec![server(nntp.addr().port())]))
        .await
        .unwrap();
    let engine = Arc::clone(runtime.engine());
    drop(runtime);

    // The add reads its NZB, then waits before it saves the job.
    let (got_there, go_on) = engine.hold_next_add();
    let adding = {
        let handle = tokio::runtime::Handle::current();
        let engine = Arc::clone(&engine);
        std::thread::spawn(move || {
            let _entered = handle.enter();
            let _ = engine.add(&xml, "Held", "kownip", false, Verify::Header);
        })
    };
    tokio::task::spawn_blocking(move || got_there.recv().unwrap())
        .await
        .unwrap();

    // Switched off, then deleted, while the add is held: let it go on only once
    // both are done, or once the stop waits for it.
    let off_and_deleted = {
        let runtimes = Arc::clone(&runtimes);
        tokio::spawn(async move {
            runtimes.stop("dl").await;
            runtimes.remove("dl").await;
        })
    };
    within(async {
        while !off_and_deleted.is_finished() && !engine.halt_waits() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
    go_on.send(()).unwrap();
    within(off_and_deleted).await.unwrap();
    tokio::task::spawn_blocking(move || adding.join().unwrap())
        .await
        .unwrap();

    let jobs = folder.path().join(".jobs").join(safe("dl"));
    let left: Vec<_> = std::fs::read_dir(&jobs)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "the deleted downloader got {left:?}");
}
