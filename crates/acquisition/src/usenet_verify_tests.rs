//! A grab through the built-in Usenet engine, end to end through the
//! poller: `full` verify fails and blocklists a post with one segment gone
//! that the head and tail probes miss; `header` imports it, records its mode
//! and stores the PAR2 set.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

use super::blocklist::Blocklist;
use super::grab::{state, GrabRecord, GrabStore};
use super::import::{Importer, Libraries, LibraryRoot, Target};
use super::poll::Poller;
use super::streams::{EngineOpener, EngineStreams};
use super::usenet_release::UsenetReleases;
use crate::clients::model::{ClientSettings, Mode};
use crate::clients::store::Store;
use crate::downloaders;
use crate::naming::Store as NamingStore;
use crate::quality::Store as QualityStore;
use moss_download::usenet_testkit::{
    mkv, release, LoopbackServer, ARTICLE, UNSAMPLED, VIDEO_SEGMENTS,
};
use moss_download::{engine_usenet, ClientKind, Grab, GrabSource, ItemStatus, Verify};
use moss_platform::db::dbtest;
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;
use moss_vodengine::storage::stream::{OnDemand, Opener as _};

const TITLE: &str = "The.Movie.2021.1080p.WEB-DL.H.264-GRP";

struct Libs(String);

#[async_trait]
impl Libraries for Libs {
    async fn library_root(&self, _: &str) -> Result<Option<LibraryRoot>, String> {
        Ok(Some(LibraryRoot {
            root_path: self.0.clone(),
            kind: "movies".into(),
        }))
    }
}

/// An on-demand Usenet client with one account (`account`) on
/// `127.0.0.1:port` that checks grabs with `verify`.
fn client(account: &str, port: u16, verify: Verify) -> ClientSettings {
    ClientSettings {
        verify: Some(verify),
        ..crate::testing::usenet_client(
            "Usenet",
            Mode::OnDemand,
            vec![crate::testing::account(account, "127.0.0.1", port, 4)],
        )
    }
}

struct Run {
    grabs: GrabStore,
    blocklist: Blocklist,
    db: dbtest::TestDb,
    _library: tempfile::TempDir,
    job: String,
    _folder: tempfile::TempDir,
}

/// Grabs the test release (optionally missing some segment indices), through a
/// `usenet` client with `verify`, and polls until the grab is done.
async fn grab_and_poll_with(prefix: &str, verify: Option<Verify>, missing: &[usize]) -> Run {
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(engine_usenet::UsenetRuntimes::new(
        folder.path().to_path_buf(),
    ));

    let r = release(prefix);
    let nntp = LoopbackServer::start(r.served(missing)).await.unwrap();
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let stored = store
        .create_client(
            "u0",
            &client("a0", nntp.addr().port(), verify.unwrap_or_default()),
            &crate::testing::passwords(&[]),
            Timestamp::now(),
        )
        .await
        .unwrap();
    downloaders::sync(db.db(), &usenet).await.unwrap();
    let adapter = moss_download::build_with(
        ClientKind::BuiltinUsenet,
        stored.connection(),
        reqwest::Client::new(),
        Some(&usenet),
    );
    let job = adapter
        .add(&Grab {
            name: TITLE.into(),
            source: GrabSource::File {
                file_name: format!("{TITLE}.nzb"),
                bytes: r.nzb.clone(),
            },
            info_hash: None,
        })
        .await
        .unwrap();

    let now = Timestamp::now();
    let grabs = GrabStore::new(db.db().clone());
    grabs
        .insert(&GrabRecord {
            title_check: None,
            custom_formats: Vec::new(),
            languages: Vec::new(),
            id: "g1".into(),
            client_id: Some("u0".into()),
            client_name: "Usenet".into(),
            client_item_id: job.clone(),
            protocol: Protocol::Usenet,
            indexer_id: Some("i1".into()),
            release_title: TITLE.into(),
            guid: TITLE.into(),
            info_hash: None,
            info_url: None,
            size: None,
            quality: None,
            target: Some(
                serde_json::to_value(Target::Movie {
                    title_id: None,
                    library_id: "lm".into(),
                    title: "The Movie".into(),
                    year: Some(2021),
                    imdb_id: None,
                    tmdb_id: None,
                    folder: None,
                    tags: Vec::new(),
                    client_id: None,
                })
                .unwrap(),
            ),
            state: state::GRABBED.into(),
            message: None,
            created_at: now,
            updated_at: now,
            request_id: None,
            category: None,
        })
        .await
        .unwrap();

    // Wait for the engine's import and check.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let items = adapter.items().await.unwrap();
        let item = items
            .iter()
            .find(|i| i.id == job)
            .expect("the job is listed");
        if matches!(item.status, ItemStatus::Completed | ItemStatus::Failed) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the job did not finish"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let library = tempfile::tempdir().unwrap();
    library_row(db.db(), library.path()).await;
    let importer = Importer::new(
        Arc::new(Libs(library.path().to_str().unwrap().into())),
        NamingStore::new(db.db().clone()),
        QualityStore::new(db.db().clone()),
        None,
    )
    .with_streams(Arc::new(EngineStreams::new(
        Arc::clone(&usenet),
        db.db().clone(),
    )))
    .with_marks(db.db().clone());
    let blocklist = Blocklist::new(db.db().clone());
    let poller = Poller::new(
        grabs.clone(),
        store,
        blocklist.clone(),
        importer,
        crate::poll::PollWaker::default(),
    )
    .with_usenet(Arc::clone(&usenet));
    let report = poller.poll_once().await;
    assert!(report.client_errors.is_empty(), "{report:?}");
    drop(nntp);
    Run {
        grabs,
        blocklist,
        db,
        _library: library,
        job,
        _folder: folder,
    }
}

async fn grab_and_poll(prefix: &str, verify: Option<Verify>) -> Run {
    grab_and_poll_with(prefix, verify, &[UNSAMPLED]).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn header_verify_imports_the_post_and_stores_its_par2_set() {
    let run = grab_and_poll("ps", Some(Verify::Header)).await;
    let grab = run.grabs.get("g1").await.unwrap().unwrap();
    assert_eq!(grab.state, state::IMPORTED, "{:?}", grab.message);
    assert!(run.blocklist.list().await.unwrap().is_empty());

    let stored = UsenetReleases::new(run.db.db().clone())
        .get(&run.job)
        .await
        .unwrap()
        .expect("the PAR2 set is stored");
    assert_eq!(stored.grab_id.as_deref(), Some("g1"));
    assert_eq!(stored.release_title, TITLE);
    assert_eq!(stored.release.posted_at, Some(1_700_000_000_000));
    let names: Vec<&str> = stored
        .release
        .par2
        .iter()
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "The.Movie.2021.1080p.WEB-DL.H.264-GRP.par2",
            "The.Movie.2021.1080p.WEB-DL.H.264-GRP.vol00+02.PAR2"
        ]
    );
    let volume = &stored.release.par2[1];
    assert_eq!(volume.size, Some(40_000));
    let ids: Vec<&str> = volume.segments.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["psq-0@loopback", "psq-1@loopback", "psq-2@loopback"]);
    let sizes: Vec<Option<u32>> = volume.segments.iter().map(|s| s.size).collect();
    assert_eq!(
        sizes,
        [Some(16_384), Some(16_384), Some(40_000 - 2 * 16_384)]
    );

    // The stream names the job, so a catalog file finds the stored set.
    let OnDemand::Usenet { job, .. } = only_stream(run.db.db()).await else {
        panic!("a Usenet stream")
    };
    assert_eq!(job.as_deref(), Some(run.job.as_str()));
}

/// `full` finds the gap before the import: the grab fails and its release is
/// blocklisted. `header` (above) imports the same post.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_verify_fails_and_blocklists_a_post_with_a_gap() {
    let run = grab_and_poll("pf", Some(Verify::Full)).await;
    let grab = run.grabs.get("g1").await.unwrap().unwrap();
    assert_eq!(grab.state, state::FAILED, "{:?}", grab.message);
    assert!(!run.blocklist.list().await.unwrap().is_empty());
}

/// `header` records its mode, so the health seeding makes the file due at
/// once (only `full` counts as checked at import).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn header_verify_records_the_mode() {
    let run = grab_and_poll("ph", Some(Verify::Header)).await;
    let row = run
        .db
        .db()
        .query("SELECT verify FROM usenet_downloads WHERE download_id = ?")
        .bind(run.job.as_str())
        .fetch_optional(run.db.db())
        .await
        .unwrap()
        .expect("the download is stored");
    assert_eq!(
        row.get::<Option<String>>("verify").unwrap().as_deref(),
        Some("header")
    );
}

/// The library `lm` the grabs are for, at `root`.
async fn library_row(db: &moss_platform::db::Db, root: &std::path::Path) {
    db.query(
        "INSERT INTO libraries (id, name, kind, root_path, created_at) \
         VALUES ('lm', 'Movies', 'movies', ?, 0)",
    )
    .bind(root.to_str().unwrap())
    .execute(db)
    .await
    .unwrap();
}

/// The stream of the one stream mark the import left; nothing is written
/// to the library folder.
async fn only_stream(db: &moss_platform::db::Db) -> OnDemand {
    let rows = db
        .query("SELECT stream FROM import_marks WHERE stream IS NOT NULL")
        .fetch_all(db)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    serde_json::from_str(&rows[0].get::<String>("stream").unwrap()).unwrap()
}

async fn read_stream(
    usenet: &Arc<engine_usenet::UsenetRuntimes>,
    db: &moss_platform::db::Db,
    stream: OnDemand,
) -> Vec<u8> {
    use tokio::io::AsyncReadExt as _;
    let opener = EngineOpener::new(tokio::runtime::Handle::current(), Arc::clone(usenet))
        .with_clients(Store::new(db.clone()));
    let (mut reader, _handle) = tokio::task::spawn_blocking(move || opener.open(&stream))
        .await
        .unwrap()
        .unwrap();
    let mut got = Vec::new();
    reader.read_to_end(&mut got).await.unwrap();
    got
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn end_to_end_on_demand_grab_keeps_the_post_list_and_reads_byte_exact() {
    let r = release("e2e");
    let expected = mkv(VIDEO_SEGMENTS * ARTICLE);
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(engine_usenet::UsenetRuntimes::new(
        folder.path().to_path_buf(),
    ));
    let nntp = LoopbackServer::start(r.served(&[])).await.unwrap();
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let stored = store
        .create_client(
            "u0",
            &client("a0", nntp.addr().port(), Verify::Full),
            &crate::testing::passwords(&[]),
            Timestamp::now(),
        )
        .await
        .unwrap();
    downloaders::sync(db.db(), &usenet).await.unwrap();

    let adapter = moss_download::build_with(
        ClientKind::BuiltinUsenet,
        stored.connection(),
        reqwest::Client::new(),
        Some(&usenet),
    );
    let job = adapter
        .add(&Grab {
            name: TITLE.into(),
            source: GrabSource::File {
                file_name: format!("{TITLE}.nzb"),
                bytes: r.nzb.clone(),
            },
            info_hash: None,
        })
        .await
        .unwrap();
    let now = Timestamp::now();
    let grabs = GrabStore::new(db.db().clone());
    grabs
        .insert(&GrabRecord {
            title_check: None,
            custom_formats: Vec::new(),
            languages: Vec::new(),
            id: "g1".into(),
            client_id: Some("u0".into()),
            client_name: "Usenet".into(),
            client_item_id: job.clone(),
            protocol: Protocol::Usenet,
            indexer_id: Some("i1".into()),
            release_title: TITLE.into(),
            guid: TITLE.into(),
            info_hash: None,
            info_url: None,
            size: None,
            quality: None,
            target: Some(
                serde_json::to_value(Target::Movie {
                    title_id: None,
                    library_id: "lm".into(),
                    title: "The Movie".into(),
                    year: Some(2021),
                    imdb_id: None,
                    tmdb_id: None,
                    folder: None,
                    tags: Vec::new(),
                    client_id: None,
                })
                .unwrap(),
            ),
            state: state::GRABBED.into(),
            message: None,
            created_at: now,
            updated_at: now,
            request_id: None,
            category: None,
        })
        .await
        .unwrap();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let items = adapter.items().await.unwrap();
        let item = items.iter().find(|i| i.id == job).unwrap();
        if matches!(item.status, ItemStatus::Completed | ItemStatus::Failed) {
            assert_eq!(item.status, ItemStatus::Completed, "{:?}", item.message);
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let library = tempfile::tempdir().unwrap();
    library_row(db.db(), library.path()).await;
    let importer = Importer::new(
        Arc::new(Libs(library.path().to_str().unwrap().into())),
        NamingStore::new(db.db().clone()),
        QualityStore::new(db.db().clone()),
        None,
    )
    .with_streams(Arc::new(EngineStreams::new(
        Arc::clone(&usenet),
        db.db().clone(),
    )))
    .with_marks(db.db().clone());
    let blocklist = Blocklist::new(db.db().clone());
    let poller = Poller::new(
        grabs.clone(),
        store,
        blocklist,
        importer,
        crate::poll::PollWaker::default(),
    )
    .with_usenet(Arc::clone(&usenet));
    let report = poller.poll_once().await;
    assert!(report.client_errors.is_empty(), "{report:?}");
    let grab = grabs.get("g1").await.unwrap().unwrap();
    assert_eq!(grab.state, state::IMPORTED, "{:?}", grab.message);

    // Nothing is written to the library; the stream mark names the kept
    // post list, which has no provider in it.
    assert_eq!(std::fs::read_dir(library.path()).unwrap().count(), 0);
    let stream = only_stream(db.db()).await;
    let OnDemand::Usenet { file_id, .. } = &stream else {
        panic!("a Usenet stream")
    };
    let blob = usenet.layout_store().path(file_id).unwrap();
    let bytes = std::fs::read(&blob).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("127.0.0.1"));

    // The stream names the client that imported it.
    assert_eq!(stream.client(), Some("u0"));

    // Read the stream byte-exact through EngineOpener + the downloader.
    let got = read_stream(&usenet, db.db(), stream).await;
    assert!(got == expected, "stream read differs from posted bytes");
    assert!(usenet.take_misses().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_is_portable_across_client_replacement() {
    let r = release("swap");
    let expected = mkv(VIDEO_SEGMENTS * ARTICLE);
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(engine_usenet::UsenetRuntimes::new(
        folder.path().to_path_buf(),
    ));
    let nntp_a = LoopbackServer::start(r.served(&[])).await.unwrap();
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let secret = crate::testing::passwords(&[]);
    let stored_a = store
        .create_client(
            "ua",
            &client("aa", nntp_a.addr().port(), Verify::Full),
            &secret,
            Timestamp::now(),
        )
        .await
        .unwrap();
    downloaders::sync(db.db(), &usenet).await.unwrap();

    // Import via client A.
    let adapter = moss_download::build_with(
        ClientKind::BuiltinUsenet,
        stored_a.connection(),
        reqwest::Client::new(),
        Some(&usenet),
    );
    let job = adapter
        .add(&Grab {
            name: TITLE.into(),
            source: GrabSource::File {
                file_name: format!("{TITLE}.nzb"),
                bytes: r.nzb.clone(),
            },
            info_hash: None,
        })
        .await
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let items = adapter.items().await.unwrap();
        let item = items.iter().find(|i| i.id == job).unwrap();
        if matches!(item.status, ItemStatus::Completed | ItemStatus::Failed) {
            assert_eq!(item.status, ItemStatus::Completed, "{:?}", item.message);
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let files = usenet
        .get("ua")
        .await
        .expect("client A's downloader")
        .engine()
        .files(&job)
        .unwrap();
    let stream = crate::testing::keep_layout(
        db.db(),
        &usenet,
        "file-swap",
        &files[0].1,
        &files[0].0,
        Some(&job),
        Some("ua"),
    )
    .await;

    // Delete client A and shut down server A; add client B backed by server B.
    drop(nntp_a);
    store.delete_client("ua").await.unwrap();
    let nntp_b = LoopbackServer::start(r.served(&[])).await.unwrap();
    store
        .create_client(
            "ub",
            &client("ab", nntp_b.addr().port(), Verify::Full),
            &secret,
            Timestamp::now(),
        )
        .await
        .unwrap();
    downloaders::sync(db.db(), &usenet).await.unwrap();

    // Reading the SAME stream now goes to server B and returns the exact bytes.
    let got = read_stream(&usenet, db.db(), stream).await;
    assert!(got == expected, "swapped provider bytes match posted");
    assert!(usenet.take_misses().await.is_empty());
}
