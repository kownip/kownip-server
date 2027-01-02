//! moss's poller and importer against the mock SABnzbd
//! (`kownip_mocks::sabnzbd`), one test per outcome a download can have:
//! what a person sees of the grab, and what reaches the library.
//!
//! The mock runs on a manual clock, so a download of minutes is one
//! `advance` and every step is exact. (Paused tokio time would not be: tokio
//! moves it on by itself while the runtime waits for the database's thread,
//! up to the pool's idle timers.)

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use kownip_mocks::http::{ok, FakeHttp, Seen};
use kownip_mocks::sabnzbd::{
    Clock, Config, CorruptKind, Failure, MediaSource, MockSabnzbd, Outcome, Stall, URL_BASE,
};
use moss_download::{ClientKind, Grab, GrabSource};
use moss_platform::db::dbtest;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;

use crate::activity::Activity;
use crate::blocklist::Blocklist;
use crate::clients::model::ClientSettings;
use crate::clients::store::Store as ClientStore;
use crate::grab::{state, GrabRecord, GrabStore, TitleCheck};
use crate::import::{Importer, Libraries, LibraryRoot, Target};
use crate::naming::Store as NamingStore;
use crate::poll::{GrabEvents, PollWaker, Poller};
use crate::quality::Store as QualityStore;

const MIB: u64 = 1024 * 1024;
const RELEASE: &str = "The.Movie.2021.1080p.WEB-DL.H.264-GRP";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/media/two-audio.mp4")
}

struct Films(PathBuf);

#[async_trait]
impl Libraries for Films {
    async fn library_root(&self, id: &str) -> Result<Option<LibraryRoot>, String> {
        Ok((id == "lm").then(|| LibraryRoot {
            root_path: self.0.to_str().unwrap().into(),
            kind: "movies".into(),
        }))
    }
}

/// What the poller told about each grab.
#[derive(Default)]
struct Told(Mutex<Vec<String>>);

#[async_trait]
impl GrabEvents for Told {
    async fn imported(&self, grab_id: &str) {
        self.0.lock().unwrap().push(format!("imported {grab_id}"));
    }
    async fn failed(&self, grab_id: &str, reason: &str, research: bool, transient: bool) {
        self.0.lock().unwrap().push(format!(
            "failed {grab_id}: {reason} (search again: {research}, transient: {transient})"
        ));
    }
    async fn import_failed(&self, grab_id: &str, reason: &str) {
        self.0
            .lock()
            .unwrap()
            .push(format!("import failed {grab_id}: {reason}"));
    }
}

struct T {
    mock: MockSabnzbd,
    nzbs: FakeHttp,
    _db: dbtest::TestDb,
    clients: ClientStore,
    grabs: GrabStore,
    blocklist: Blocklist,
    told: Arc<Told>,
    poller: Poller,
    films: tempfile::TempDir,
    _downloads: tempfile::TempDir,
}

fn settings(port: u16) -> ClientSettings {
    ClientSettings {
        name: "Mock SABnzbd".into(),
        kind: "sabnzbd".into(),
        host: "127.0.0.1".into(),
        port,
        use_tls: false,
        url_base: URL_BASE.into(),
        username: String::new(),
        category: "kownip".into(),
        priority: 1,
        enabled: true,
        remove_completed: true,
        remove_failed: true,
        watch_folder: String::new(),
        completed_folder: String::new(),
        mode: None,
        accounts: Vec::new(),
        speed_limit_bytes_per_second: None,
        active_jobs: None,
        verify: None,
        repair: None,
        on_unhealthy: None,
        paused: false,
        resume_at: None,
        seed_ratio: None,
        seed_minutes: None,
        on_import_failure: None,
        redownload_failed: None,
        tags: Vec::new(),
        path_mappings: Vec::new(),
    }
}

fn target() -> Target {
    Target::Movie {
        title_id: None,
        library_id: "lm".into(),
        title: "The Movie".into(),
        year: Some(2021),
        imdb_id: Some("tt0133093".into()),
        tmdb_id: Some(603),
        folder: None,
        tags: Vec::new(),
        client_id: None,
    }
}

impl T {
    async fn start() -> T {
        let downloads = tempfile::tempdir().unwrap();
        let films = tempfile::tempdir().unwrap();
        let mut config = Config::new(
            downloads.path().join("complete"),
            MediaSource::new(fixture()),
        );
        config.clock = Clock::manual();
        let mock = MockSabnzbd::start(config).await;
        // `/<release>.nzb?size=<MiB>`: an NZB of that size.
        let nzbs = FakeHttp::start(|seen: &Seen| {
            let mib: u64 = seen.q("size").parse().unwrap_or(1);
            ok(format!(
                r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
                <file subject="s"><segments><segment bytes="{}" number="1">a@b</segment></segments></file></nzb>"#,
                mib * MIB
            ))
        })
        .await;
        let db = dbtest::open_test_db().await;
        let clients = ClientStore::new(db.db().clone());
        clients
            .create_client(
                "c_sab",
                &settings(mock.port),
                &Secret::new(&mock.api_key),
                Timestamp::now(),
            )
            .await
            .unwrap();
        let grabs = GrabStore::new(db.db().clone());
        let blocklist = Blocklist::new(db.db().clone());
        let importer = Importer::new(
            Arc::new(Films(films.path().to_path_buf())),
            NamingStore::new(db.db().clone()),
            QualityStore::new(db.db().clone()),
            None,
        );
        let told = Arc::new(Told::default());
        let poller = Poller::new(
            grabs.clone(),
            clients.clone(),
            blocklist.clone(),
            importer,
            PollWaker::default(),
        )
        .with_events(Arc::clone(&told) as Arc<dyn GrabEvents>);
        T {
            mock,
            nzbs,
            _db: db,
            clients,
            grabs,
            blocklist,
            told,
            poller,
            films,
            _downloads: downloads,
        }
    }

    fn advance(&self, secs: u64) {
        self.mock.handle.clock().advance(Duration::from_secs(secs));
    }

    /// Sends `RELEASE` (`size_mib` MiB) to the mock as moss's grab does
    /// (the adapter's `addurl`) and records the grab; the grab's id.
    async fn grab(&self, outcome: Outcome, size_mib: u64) -> String {
        self.mock.handle.next_download(outcome).await;
        let stored = self.clients.get_client("c_sab").await.unwrap();
        let adapter = moss_download::build(
            ClientKind::Sabnzbd,
            stored.connection(),
            moss_download::http_client(),
        );
        let url = format!("{}/{RELEASE}.nzb?size={size_mib}", self.nzbs.url());
        let nzo_id = adapter
            .add(&Grab {
                name: RELEASE.into(),
                source: GrabSource::Url(url.clone()),
                info_hash: None,
            })
            .await
            .unwrap();
        let now = Timestamp::now();
        let record = GrabRecord {
            title_check: None,
            custom_formats: Vec::new(),
            languages: Vec::new(),
            id: "g1".into(),
            client_id: Some("c_sab".into()),
            client_name: "Mock SABnzbd".into(),
            client_item_id: nzo_id,
            protocol: Protocol::Usenet,
            indexer_id: Some("i1".into()),
            release_title: RELEASE.into(),
            guid: url,
            info_hash: None,
            info_url: None,
            size: Some(size_mib * MIB),
            quality: None,
            target: Some(serde_json::to_value(target()).unwrap()),
            state: state::GRABBED.into(),
            message: None,
            created_at: now,
            updated_at: now,
            request_id: None,
            category: Some("kownip".into()),
        };
        self.grabs.insert(&record).await.unwrap();
        record.id
    }

    async fn stored(&self) -> GrabRecord {
        self.grabs.get("g1").await.unwrap().unwrap()
    }

    /// What the download queue shows of the grab now: the client's status
    /// and message.
    async fn live(&self) -> (Option<String>, Option<String>) {
        let grab = self.stored().await;
        let activity = Activity::ask(&self.clients, &moss_download::http_client(), None, [&grab])
            .await
            .unwrap();
        let look = activity.look(&grab);
        assert_eq!(look.client_error, None);
        let live = look.live.map(|l| serde_json::to_value(l).unwrap());
        (
            live.as_ref()
                .and_then(|l| l["status"].as_str().map(str::to_string)),
            live.and_then(|l| l["message"].as_str().map(str::to_string)),
        )
    }

    fn library(&self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![self.films.path().to_path_buf()];
        while let Some(dir) = stack.pop() {
            for e in std::fs::read_dir(&dir).unwrap().flatten() {
                if e.path().is_dir() {
                    stack.push(e.path());
                } else {
                    let rel = e.path().strip_prefix(self.films.path()).unwrap().to_owned();
                    out.push((
                        rel.to_str().unwrap().to_string(),
                        std::fs::read(e.path()).unwrap(),
                    ));
                }
            }
        }
        out
    }

    fn told(&self) -> Vec<String> {
        self.told.0.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn an_ok_download_is_imported_into_the_library() {
    let t = T::start().await;
    let id = t.grab(Outcome::Ok, 3000).await;
    let report = t.poller.poll_once().await;
    assert!(report.client_errors.is_empty(), "{report:?}");
    assert_eq!(t.stored().await.state, state::DOWNLOADING);
    t.advance(30);
    assert_eq!(t.live().await.0.as_deref(), Some("downloading"));

    // 3000 MiB at 50 MiB/s, then checking and unpacking.
    t.advance(35);
    let report = t.poller.poll_once().await;
    assert_eq!(report.imported, 1, "{report:?}");
    let stored = t.stored().await;
    assert_eq!(stored.state, state::IMPORTED);
    assert_eq!(stored.message.as_deref(), Some("1 file"));
    let library = t.library();
    assert_eq!(library.len(), 1, "{library:?}");
    assert!(
        library[0].0.starts_with("The Movie (2021)/") && library[0].0.ends_with(".mp4"),
        "{library:?}"
    );
    assert_eq!(library[0].1, std::fs::read(fixture()).unwrap());
    assert_eq!(t.told(), [format!("imported {id}")]);
    // `remove_completed`: gone from SABnzbd's history.
    assert!(t.mock.handle.jobs().await.is_empty());
}

#[tokio::test]
async fn a_stalled_download_shows_stalled_and_goes_on_when_data_comes() {
    let t = T::start().await;
    t.grab(
        Outcome::Stall(Stall {
            at: 0.5,
            lasts: Some(Duration::from_secs(1800)),
        }),
        3000,
    )
    .await;
    t.advance(40);
    t.poller.poll_once().await;
    let stored = t.stored().await;
    assert_eq!(stored.state, state::DOWNLOADING);
    assert_eq!(
        stored.message.as_deref(),
        Some("stalled: SABnzbd gets no data for it")
    );
    assert_eq!(
        t.live().await,
        (
            Some("warning".into()),
            Some("stalled: SABnzbd gets no data for it".into())
        )
    );

    // Half an hour later the data comes again.
    t.advance(1800);
    t.poller.poll_once().await;
    let stored = t.stored().await;
    assert_eq!(stored.state, state::DOWNLOADING);
    assert_eq!(stored.message, None);
    assert_eq!(t.live().await, (Some("downloading".into()), None));
    t.advance(60);
    assert_eq!(t.poller.poll_once().await.imported, 1);
    assert_eq!(t.stored().await.state, state::IMPORTED);
}

#[tokio::test]
async fn a_failed_download_is_failed_blocklisted_and_searched_again() {
    let t = T::start().await;
    let id = t.grab(Outcome::Fail(Failure::Password), 500).await;
    t.advance(60);
    let report = t.poller.poll_once().await;
    assert_eq!(report.failed, 1, "{report:?}");
    let reason = "Unpacking failed, archive requires a password";
    let stored = t.stored().await;
    assert_eq!(stored.state, state::FAILED);
    assert_eq!(stored.message.as_deref(), Some(reason));
    let blocked = t.blocklist.list().await.unwrap();
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].release_title, RELEASE);
    assert_eq!(blocked[0].reason, reason);
    // The requests listen for this and search again (the blocklist keeps
    // the same release out).
    assert_eq!(
        t.told(),
        [format!(
            "failed {id}: {reason} (search again: true, transient: false)"
        )]
    );
    // `remove_failed`: gone from SABnzbd's history.
    assert!(t.mock.handle.jobs().await.is_empty());
    assert!(t.library().is_empty());
}

/// A download SABnzbd completes but whose files are no film for the title:
/// the import refuses it with the reason, and the grab waits for an
/// administrator (the client's default for a failed import).
async fn refused(kind: CorruptKind) -> String {
    let t = T::start().await;
    let id = t.grab(Outcome::Corrupt(kind), 500).await;
    t.advance(60);
    let report = t.poller.poll_once().await;
    assert_eq!(report.imported, 0, "{kind:?}: {report:?}");
    let stored = t.stored().await;
    assert_eq!(stored.state, state::IMPORT_FAILED, "{kind:?}");
    assert!(t.library().is_empty(), "{kind:?}: {:?}", t.library());
    let reason = stored.message.unwrap();
    assert_eq!(t.told(), [format!("import failed {id}: {reason}")]);
    reason
}

#[tokio::test]
async fn a_sample_only_download_is_refused_at_import() {
    let reason = refused(CorruptKind::SampleOnly).await;
    assert!(
        reason.starts_with("import: no video file for the title in ")
            && reason.ends_with(&format!("/kownip/{RELEASE}")),
        "{reason}"
    );
}

#[tokio::test]
async fn a_download_with_a_wrong_extension_is_refused_at_import() {
    let reason = refused(CorruptKind::WrongExtension).await;
    assert!(
        reason.starts_with("import: no video file for the title in "),
        "{reason}"
    );
}

/// A download SABnzbd completes but whose file is broken fails as one that
/// SABnzbd failed: blocklisted, searched again, gone from the client.
async fn broken(kind: CorruptKind, why: &str) {
    let t = T::start().await;
    let id = t.grab(Outcome::Corrupt(kind), 500).await;
    t.advance(60);
    t.poller.poll_once().await;
    let stored = t.stored().await;
    assert_eq!(stored.state, state::FAILED, "{kind:?}");
    assert!(t.library().is_empty(), "{kind:?}: {:?}", t.library());
    let reason = stored.message.unwrap();
    assert!(
        reason.starts_with(&format!("the download is broken: {RELEASE}.")),
        "{reason}"
    );
    assert!(reason.ends_with(why), "{reason}");
    assert_eq!(
        t.told(),
        [format!(
            "failed {id}: {reason} (search again: true, transient: false)"
        )]
    );
    assert_eq!(t.blocklist.list().await.unwrap().len(), 1);
    assert!(t.mock.handle.jobs().await.is_empty());
}

#[tokio::test]
async fn a_truncated_download_fails() {
    broken(CorruptKind::Truncated, "is cut off").await;
}

#[tokio::test]
async fn a_garbage_download_fails() {
    broken(CorruptKind::Garbage, "holds no video").await;
}

#[tokio::test]
async fn a_download_of_another_film_waits_until_an_administrator_trusts_it() {
    let t = T::start().await;
    let id = t
        .grab(Outcome::Corrupt(CorruptKind::DifferentTitle), 500)
        .await;
    t.advance(60);
    t.poller.poll_once().await;
    let stored = t.stored().await;
    assert_eq!(stored.state, state::IMPORT_FAILED);
    assert_eq!(stored.title_check, Some(TitleCheck::OtherTitle));
    assert!(t.library().is_empty(), "{:?}", t.library());
    let reason = stored.message.unwrap();
    assert!(reason.contains("is that of another film: "), "{reason}");
    assert_eq!(t.told(), [format!("import failed {id}: {reason}")]);

    t.grabs
        .set_title_check(&id, Some(TitleCheck::Trusted))
        .await
        .unwrap();
    t.grabs
        .put_state(&id, state::COMPLETED, None, Timestamp::now())
        .await
        .unwrap();
    assert_eq!(t.poller.poll_once().await.imported, 1);
    assert_eq!(t.library().len(), 1);
}
