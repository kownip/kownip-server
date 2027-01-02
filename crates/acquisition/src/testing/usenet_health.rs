//! The fixture of the Usenet health tests: a monitored film with one Usenet
//! stream file, its grab and its `usenet_downloads` row, a fake NNTP server,
//! and the checker. The admin routes over it are tested in moss
//! (admin/titles/health_tests.rs).

use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::blocklist::Blocklist;
use crate::clients::model::{ClientSettings, Mode};
use crate::clients::store::Store as ClientStore;
use crate::grab::{state as grab_state, GrabRecord, GrabStore};
use crate::usenet_health::*;
use moss_catalog::{Library, Movie, VideoFile, KIND_MOVIES, OWNER_MOVIE};
use moss_download::engine_usenet::{StoredLayout, UsenetRuntime, UsenetRuntimes};
use moss_download::usenet_testkit::{plain_layout, release, LoopbackServer, Release, ARTICLE};
use moss_download::OnUnhealthy;
use moss_platform::db::dbtest;
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;

pub const TITLE: &str = "The.Movie.2021.1080p.WEB-DL.H.264-GRP";
pub const JOB_ID: &str = "job1";
pub const POSTED: i64 = 1_700_000_000_000;
pub const MIN: i64 = 60_000;
pub const DAY: i64 = 24 * 60 * MIN;
/// The on-demand Usenet client that serves the file.
pub const CLIENT_ID: &str = "u0";

/// Records the searches after a `research` removal.
#[derive(Default)]
pub struct Searches(pub Mutex<Vec<Owner>>);

#[async_trait::async_trait]
impl Research for Searches {
    async fn search(&self, owner: &Owner) {
        self.0.lock().unwrap().push(owner.clone());
    }
}

pub struct Env {
    pub db: dbtest::TestDb,
    pub catalog: Arc<moss_catalog::Store>,
    pub health: Arc<UsenetHealth>,
    pub searches: Arc<Searches>,
    /// Every downloader.
    pub usenet: Arc<UsenetRuntimes>,
    /// The downloader of client [`CLIENT_ID`], running.
    pub downloader: Arc<UsenetRuntime>,
    pub release: Release,
    pub layout: StoredLayout,
    pub library: Library,
    pub movie: Movie,
    pub file_id: String,
    pub root: tempfile::TempDir,
    pub _folder: tempfile::TempDir,
}

pub struct Setup<'a> {
    pub prefix: &'a str,
    /// Video segments the server does not serve.
    pub missing: &'a [usize],
    pub action: OnUnhealthy,
    /// `usenet_downloads.verify` of the import.
    pub verify: Option<&'a str>,
    /// The port the client uses; `None`: the fake server's.
    pub port: Option<u16>,
    pub connections: u32,
}

impl<'a> Setup<'a> {
    pub fn new(prefix: &'a str) -> Setup<'a> {
        Setup {
            prefix,
            missing: &[],
            action: OnUnhealthy::Research,
            verify: None,
            port: None,
            connections: 4,
        }
    }
}

/// The on-demand Usenet client with one account on `127.0.0.1:port`.
pub fn client(port: u16, connections: u32) -> ClientSettings {
    super::usenet_client(
        "Usenet",
        Mode::OnDemand,
        vec![super::account("a0", "127.0.0.1", port, connections)],
    )
}

/// The video of `r` as a post list.
pub fn layout_of(r: &Release) -> StoredLayout {
    StoredLayout::from_json(&plain_layout(&r.files[0].articles, r.files[0].len, ARTICLE))
        .expect("layout")
}

/// A monitored film with one Usenet stream file, its grab and its
/// `usenet_downloads` row, a fake server, and the checker.
pub async fn env(setup: Setup<'_>) -> Env {
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let r = release(setup.prefix);
    let nntp = LoopbackServer::start(r.served(setup.missing))
        .await
        .unwrap();
    let nntp: &'static LoopbackServer = Box::leak(Box::new(nntp));
    let port = setup.port.unwrap_or(nntp.addr().port());

    let db = dbtest::open_test_db().await;
    let settings = ClientSettings {
        on_unhealthy: Some(setup.action),
        ..client(port, setup.connections)
    };
    ClientStore::new(db.db().clone())
        .create_client(
            CLIENT_ID,
            &settings,
            &super::passwords(&[]),
            Timestamp::now(),
        )
        .await
        .unwrap();
    crate::downloaders::sync(db.db(), &usenet).await.unwrap();
    let downloader = usenet
        .get(CLIENT_ID)
        .await
        .expect("the client's downloader");

    let catalog = Arc::new(moss_catalog::Store::new(db.db().clone()));
    let root = tempfile::tempdir().unwrap();
    let mut library = Library {
        name: "Films".into(),
        kind: KIND_MOVIES.into(),
        root_path: root.path().to_str().unwrap().into(),
        ..Library::default()
    };
    catalog.create_library(&mut library).await.unwrap();
    let mut movie = Movie {
        library_id: library.id.clone(),
        title: "The Movie".into(),
        sort_title: "The Movie".into(),
        year: 2021,
        ..Movie::default()
    };
    catalog.create_movie(&mut movie).await.unwrap();
    db.db()
        .query("UPDATE movies SET monitored = TRUE WHERE id = ?")
        .bind(movie.id.as_str())
        .execute(db.db())
        .await
        .unwrap();

    let layout = layout_of(&r);
    let rel = format!("The Movie (2021)/{TITLE}.mkv");
    let mut file = VideoFile {
        owner_kind: OWNER_MOVIE.into(),
        owner_id: movie.id.clone(),
        library_id: library.id.clone(),
        rel_path: rel,
        size: 100,
        mtime: Timestamp(1_000),
        version: "v1".into(),
        ..VideoFile::default()
    };
    catalog.save_video_file(&mut file, &mut []).await.unwrap();
    super::usenet_stream(
        db.db(),
        &usenet,
        &file.id,
        &layout,
        &r.files[0].name,
        Some(JOB_ID),
        Some(CLIENT_ID),
    )
    .await;

    let now = Timestamp::now();
    GrabStore::new(db.db().clone())
        .insert(&GrabRecord {
            title_check: None,
            custom_formats: Vec::new(),
            languages: Vec::new(),
            id: "g1".into(),
            client_id: Some(CLIENT_ID.into()),
            client_name: "Usenet".into(),
            client_item_id: JOB_ID.into(),
            protocol: Protocol::Usenet,
            indexer_id: Some("i1".into()),
            release_title: TITLE.into(),
            guid: TITLE.into(),
            info_hash: None,
            info_url: None,
            size: None,
            quality: None,
            target: None,
            state: grab_state::IMPORTED.into(),
            message: None,
            created_at: now,
            updated_at: now,
            request_id: None,
            category: None,
        })
        .await
        .unwrap();
    db.db()
        .query(
            "INSERT INTO usenet_downloads (download_id, grab_id, release_title, posted_at, \
             created_at, verify) VALUES (?, 'g1', ?, ?, ?, ?)",
        )
        .bind(JOB_ID)
        .bind(TITLE)
        .bind(POSTED)
        .bind(now.0)
        .bind(setup.verify)
        .execute(db.db())
        .await
        .unwrap();

    let searches = Arc::new(Searches::default());
    let health = Arc::new(
        UsenetHealth::new(
            db.db().clone(),
            Arc::clone(&catalog),
            None,
            &moss_platform::background::Background::new(),
            Arc::clone(&usenet),
        )
        .with_research(Arc::clone(&searches) as Arc<dyn Research>),
    );
    Env {
        db,
        catalog,
        health,
        searches,
        usenet,
        downloader,
        release: r,
        layout,
        library,
        movie,
        file_id: file.id,
        root,
        _folder: folder,
    }
}

#[derive(Debug)]
pub struct Row {
    pub state: String,
    pub misses: i64,
    pub missing_count: i64,
    pub last_check_at: Option<i64>,
    pub next_check_at: i64,
    pub posted_at: Option<i64>,
    pub last_error: Option<String>,
}

impl Env {
    pub async fn row(&self) -> Option<Row> {
        let r = self
            .db
            .db()
            .query(
                "SELECT state, misses, missing_count, last_check_at, next_check_at, posted_at, \
                 last_error FROM usenet_health WHERE file_id = ?",
            )
            .bind(self.file_id.as_str())
            .fetch_optional(self.db.db())
            .await
            .unwrap()?;
        Some(Row {
            state: r.get("state").unwrap(),
            misses: r.get("misses").unwrap(),
            missing_count: r.get("missing_count").unwrap(),
            last_check_at: r.get("last_check_at").unwrap(),
            next_check_at: r.get("next_check_at").unwrap(),
            posted_at: r.get("posted_at").unwrap(),
            last_error: r.get("last_error").unwrap(),
        })
    }

    pub async fn set(&self, sql: &str) {
        self.db
            .db()
            .query(&format!("UPDATE usenet_health SET {sql} WHERE file_id = ?"))
            .bind(self.file_id.as_str())
            .execute(self.db.db())
            .await
            .unwrap();
    }

    /// The `health_check_failed` events, as their `data`.
    pub async fn events(&self) -> Vec<Value> {
        self.db
            .db()
            .query("SELECT data FROM title_history WHERE event = ?")
            .bind(moss_catalog::history::event::HEALTH_CHECK_FAILED)
            .fetch_all(self.db.db())
            .await
            .unwrap()
            .iter()
            .map(|r| serde_json::from_str(&r.get::<String>("data").unwrap()).unwrap())
            .collect()
    }

    pub async fn removed(&self) -> bool {
        let r = self
            .db
            .db()
            .query("SELECT removed_at FROM video_files WHERE id = ?")
            .bind(self.file_id.as_str())
            .fetch_one(self.db.db())
            .await
            .unwrap();
        r.get::<Option<i64>>("removed_at").unwrap().unwrap_or(0) > 0
    }

    pub async fn blocked(&self) -> Vec<crate::blocklist::BlockEntry> {
        Blocklist::new(self.db.db().clone()).list().await.unwrap()
    }
}

pub fn now() -> i64 {
    Timestamp::now().0
}
