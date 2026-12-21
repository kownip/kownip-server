//! PAR2 repair against the fake NNTP server with a generated PAR2 set:
//! a repair and its byte-exact read (also after a restart), too few
//! blocks, a gone or unreachable PAR2 download, `repair` off, the request
//! bound, the stream pause, and patch removal with the file.

use std::sync::Arc;
use std::time::Duration as StdDuration;

use md5::{Digest as _, Md5};

use super::*;
use crate::clients::model::{ClientSettings, Mode};
use crate::clients::store::Store as ClientStore;
use crate::usenet_health::{state, UsenetHealth};
use crate::usenet_release::UsenetReleases;
use moss_catalog::history::event;
use moss_catalog::{Library, Movie, VideoFile, KIND_MOVIES, OWNER_MOVIE};
use moss_download::engine_usenet::{
    self, DataFile, Par2Segment, UsenetRelease, UsenetRuntime, UsenetRuntimes,
};
use moss_download::usenet_testkit::{
    counting_proxy, nzb_bytes, plain_layout, posted, Article, LoopbackServer, Posted, ARTICLE,
};
use moss_download::{OnUnhealthy, Repair as RepairSetting};
use moss_platform::db::dbtest;

const TITLE: &str = "The.Movie.2021.1080p.WEB-DL.H.264-GRP";
/// Slices of 1.5 articles, so slices and articles straddle.
const SLICE: usize = 24_576;
const VIDEO_ARTICLES: usize = 40;
const LEN: usize = VIDEO_ARTICLES * ARTICLE - 1000;
/// Articles 5 and 17 lie in slices 3 and 11.
const GONE: &[usize] = &[5, 17];

/// Repair tests share the stream signals and the one-at-a-time lock.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// ---- a PAR2 encoder ----

struct Gf {
    exp: Vec<u16>,
    log: Vec<u16>,
}

impl Gf {
    fn new() -> Gf {
        let mut exp = vec![0u16; 65_535];
        let mut log = vec![0u16; 65_536];
        let mut v = 1u32;
        for (i, e) in exp.iter_mut().enumerate() {
            *e = v as u16;
            log[v as usize] = i as u16;
            v <<= 1;
            if v & 0x1_0000 != 0 {
                v ^= 0x1_100b;
            }
        }
        Gf { exp, log }
    }

    fn mul(&self, a: u16, b: u16) -> u16 {
        if a == 0 || b == 0 {
            return 0;
        }
        self.exp[(self.log[a as usize] as usize + self.log[b as usize] as usize) % 65_535]
    }

    fn pow(&self, a: u16, e: u32) -> u16 {
        if e == 0 {
            return 1;
        }
        self.exp[(self.log[a as usize] as u64 * e as u64 % 65_535) as usize]
    }

    /// The input constants of the first `n` slices.
    fn constants(&self, n: usize) -> Vec<u16> {
        (1..65_535usize)
            .filter(|n| n % 3 != 0 && n % 5 != 0 && n % 17 != 0 && n % 257 != 0)
            .take(n)
            .map(|n| self.exp[n])
            .collect()
    }
}

fn md5(data: &[u8]) -> [u8; 16] {
    let d = Md5::digest(data);
    let mut out = [0u8; 16];
    out.copy_from_slice(&d);
    out
}

fn packet(set: &[u8; 16], kind: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let mut tail = Vec::with_capacity(32 + body.len());
    tail.extend_from_slice(set);
    tail.extend_from_slice(kind);
    tail.extend_from_slice(body);
    let mut p = b"PAR2\0PKT".to_vec();
    p.extend_from_slice(&((32 + tail.len()) as u64).to_le_bytes());
    p.extend_from_slice(&md5(&tail));
    p.extend_from_slice(&tail);
    p
}

/// The index file and one volume per entry of `blocks` (named
/// `<name>.volNN+MM.par2`), protecting `data` named `name`.
fn par2_files(name: &str, data: &[u8], blocks: &[u32]) -> Vec<(String, Vec<u8>)> {
    let hash_16k = moss_par2::hash_16k(data);
    let mut id_in = hash_16k.to_vec();
    id_in.extend_from_slice(&(data.len() as u64).to_le_bytes());
    id_in.extend_from_slice(name.as_bytes());
    let file_id = md5(&id_in);
    let mut main = (SLICE as u64).to_le_bytes().to_vec();
    main.extend_from_slice(&1u32.to_le_bytes());
    main.extend_from_slice(&file_id);
    let set = md5(&main);
    let mut desc = file_id.to_vec();
    desc.extend_from_slice(&md5(data));
    desc.extend_from_slice(&hash_16k);
    desc.extend_from_slice(&(data.len() as u64).to_le_bytes());
    desc.extend_from_slice(name.as_bytes());
    while !desc.len().is_multiple_of(4) {
        desc.push(0);
    }
    let mut ifsc = file_id.to_vec();
    for chunk in data.chunks(SLICE) {
        let c = moss_par2::Slice::checksum(SLICE as u64, chunk).unwrap();
        ifsc.extend_from_slice(&c.md5);
        ifsc.extend_from_slice(&c.crc32.to_le_bytes());
    }
    let mut meta = packet(&set, b"PAR 2.0\0Main\0\0\0\0", &main);
    meta.extend(packet(&set, b"PAR 2.0\0FileDesc", &desc));
    meta.extend(packet(&set, b"PAR 2.0\0IFSC\0\0\0\0", &ifsc));

    let gf = Gf::new();
    let slices: Vec<Vec<u8>> = data
        .chunks(SLICE)
        .map(|c| {
            let mut s = c.to_vec();
            s.resize(SLICE, 0);
            s
        })
        .collect();
    let constants = gf.constants(slices.len());
    let mut out = vec![(format!("{name}.par2"), meta.clone())];
    let mut exponent = 0u32;
    for &count in blocks {
        let mut vol = meta.clone();
        let first = exponent;
        for _ in 0..count {
            let mut words = vec![0u16; SLICE / 2];
            for (s, c) in slices.iter().zip(&constants) {
                let f = gf.pow(*c, exponent);
                for (w, pair) in words.iter_mut().zip(s.as_chunks::<2>().0) {
                    *w ^= gf.mul(f, u16::from_le_bytes([pair[0], pair[1]]));
                }
            }
            let mut body = exponent.to_le_bytes().to_vec();
            for w in words {
                body.extend_from_slice(&w.to_le_bytes());
            }
            vol.extend(packet(&set, b"PAR 2.0\0RecvSlic", &body));
            exponent += 1;
        }
        out.push((format!("{name}.vol{first:02}+{count:02}.par2"), vol));
    }
    out
}

// ---- fixture ----

struct Env {
    db: dbtest::TestDb,
    health: UsenetHealth,
    usenet: Arc<UsenetRuntimes>,
    /// The downloader of the file's client.
    downloader: Arc<UsenetRuntime>,
    job: String,
    file_id: String,
    client_id: String,
    settings: ClientSettings,
    _root: tempfile::TempDir,
    _folder: tempfile::TempDir,
}

struct Setup<'a> {
    job: &'a str,
    blocks: &'a [u32],
    /// Video articles the server does not serve.
    missing: &'a [usize],
    /// PAR2 files (index 1.. in post order) whose articles are all gone.
    gone_par2: &'a [usize],
    repair: RepairSetting,
    /// The port the client uses; `None`: the fake server's.
    port: Option<u16>,
    connections: u32,
    /// Puts a request-counting proxy in front of the server.
    count: bool,
}

impl<'a> Setup<'a> {
    fn new(job: &'a str) -> Setup<'a> {
        Setup {
            job,
            blocks: &[1, 2],
            missing: GONE,
            gone_par2: &[],
            repair: RepairSetting::On,
            port: None,
            connections: 4,
            count: false,
        }
    }
}

/// An on-demand Usenet client with one account (`account`) on
/// `127.0.0.1:port`.
fn client(account: &str, port: u16, connections: u32) -> ClientSettings {
    crate::testing::usenet_client(
        "Usenet",
        Mode::OnDemand,
        vec![crate::testing::account(
            account,
            "127.0.0.1",
            port,
            connections,
        )],
    )
}

fn segments(p: &Posted) -> Vec<Par2Segment> {
    p.articles
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let payload = ARTICLE.min(p.len - i * ARTICLE);
            Par2Segment {
                id: a.message_id.clone(),
                bytes: nzb_bytes(payload) as u32,
                size: Some(payload as u32),
            }
        })
        .collect()
}

fn layout_of(video: &Posted) -> moss_download::engine_usenet::StoredLayout {
    moss_download::engine_usenet::StoredLayout::from_json(&plain_layout(
        &video.articles,
        video.len,
        ARTICLE,
    ))
    .unwrap()
}

/// A film with one Usenet stream file whose release kept a PAR2 set, a
/// fake server that lacks `missing`, and the checker. The file's row
/// already has one miss, so the next check is the second.
async fn env(setup: Setup<'_>) -> Env {
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let job = setup.job;
    let data: Vec<u8> = (0..LEN as u64)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let name = format!("{TITLE}.mkv");
    let mut files = vec![posted(&format!("{job}v"), &name, &data, 1_700_000_100)];
    for (i, (n, bytes)) in par2_files(&name, &data, setup.blocks)
        .into_iter()
        .enumerate()
    {
        files.push(posted(&format!("{job}p{i}"), &n, &bytes, 1_700_000_000));
    }
    let mut served: Vec<Article> = Vec::new();
    for (fi, f) in files.iter().enumerate() {
        for (i, a) in f.articles.iter().enumerate() {
            if (fi == 0 && setup.missing.contains(&i)) || setup.gone_par2.contains(&fi) {
                continue;
            }
            served.push(a.clone());
        }
    }
    let nntp = LoopbackServer::start(served).await.unwrap();
    let nntp: &'static LoopbackServer = Box::leak(Box::new(nntp));
    let mut port = setup.port.unwrap_or(nntp.addr().port());
    if setup.count {
        let proxy = counting_proxy(nntp.addr(), StdDuration::from_millis(2)).await;
        port = proxy.addr.port();
    }

    let db = dbtest::open_test_db().await;
    let settings = ClientSettings {
        on_unhealthy: Some(OnUnhealthy::Remove),
        repair: Some(setup.repair),
        ..client("a0", port, setup.connections)
    };
    let stored = ClientStore::new(db.db().clone())
        .create_client(
            "u0",
            &settings,
            &crate::testing::passwords(&[]),
            Timestamp::now(),
        )
        .await
        .unwrap();
    crate::downloaders::sync(db.db(), &usenet).await.unwrap();
    let downloader = usenet.get("u0").await.expect("the client's downloader");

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

    let layout = layout_of(&files[0]);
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
    crate::testing::usenet_stream(
        db.db(),
        &usenet,
        &file.id,
        &layout,
        &name,
        Some(job),
        Some("u0"),
    )
    .await;

    let release = UsenetRelease {
        posted_at: Some(1_700_000_000_000),
        par2: files[1..]
            .iter()
            .map(|p| Par2Volume {
                name: p.name.clone(),
                size: Some(p.len as u64),
                segments: segments(p),
            })
            .collect(),
        files: vec![DataFile {
            name: name.clone(),
            segments: segments(&files[0]),
        }],
        ..UsenetRelease::default()
    };
    UsenetReleases::new(db.db().clone())
        .save(job, None, TITLE, &release, Timestamp::now())
        .await
        .unwrap();

    let health = UsenetHealth::new(
        db.db().clone(),
        Arc::clone(&catalog),
        None,
        &moss_platform::background::Background::new(),
        Arc::clone(&usenet),
    );
    health.seed(Timestamp::now().0).await.unwrap();
    db.db()
        .query("UPDATE usenet_health SET state = 'suspect', misses = 1 WHERE file_id = ?")
        .bind(file.id.as_str())
        .execute(db.db())
        .await
        .unwrap();
    Env {
        db,
        health,
        usenet,
        downloader,
        job: job.into(),
        file_id: file.id,
        client_id: stored.id,
        settings,
        _root: root,
        _folder: folder,
    }
}

impl Env {
    async fn state(&self) -> Option<String> {
        self.db
            .db()
            .query("SELECT state FROM usenet_health WHERE file_id = ?")
            .bind(self.file_id.as_str())
            .fetch_optional(self.db.db())
            .await
            .unwrap()
            .map(|r| r.get("state").unwrap())
    }

    async fn events(&self, kind: &str) -> Vec<serde_json::Value> {
        self.db
            .db()
            .query("SELECT data FROM title_history WHERE event = ?")
            .bind(kind)
            .fetch_all(self.db.db())
            .await
            .unwrap()
            .iter()
            .map(|r| serde_json::from_str(&r.get::<String>("data").unwrap()).unwrap())
            .collect()
    }

    async fn removed(&self) -> bool {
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

    fn patch_dir(&self) -> std::path::PathBuf {
        self.usenet
            .patches_dir()
            .join(engine_usenet::safe(&self.job))
    }
}

// ---- repair ----

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unreachable_provider_keeps_the_repair_for_later() {
    let _serial = SERIAL.lock().await;
    let e = env(Setup::new("rp4")).await;
    // Hold the repair, then point the client at a closed port.
    let held = e.health.repairs().run.lock().await;
    let h = e.health.check(&e.file_id).await.unwrap().unwrap();
    assert_eq!(h.state, state::REPAIRING);
    let mut moved = e.settings.clone();
    moved.accounts[0].port = kownip_mocks::http::closed_port().await;
    ClientStore::new(e.db.db().clone())
        .update_client(&e.client_id, &moved, None, Timestamp::now())
        .await
        .unwrap();
    // As a save does: the downloader takes the new account through the sync.
    crate::downloaders::sync(e.db.db(), &e.usenet)
        .await
        .unwrap();
    drop(held);
    tokio::time::timeout(
        StdDuration::from_secs(120),
        e.health.repairs().wait(&e.file_id),
    )
    .await
    .expect("the repair ends");
    assert_eq!(e.state().await.as_deref(), Some(state::REPAIRING));
    let row =
        e.db.db()
            .query("SELECT last_error, next_check_at FROM usenet_health WHERE file_id = ?")
            .bind(e.file_id.as_str())
            .fetch_one(e.db.db())
            .await
            .unwrap();
    let error: Option<String> = row.get("last_error").unwrap();
    let error = error.expect("an error");
    assert!(!error.contains("127.0.0.1"), "{error}");
    let next: i64 = row.get("next_check_at").unwrap();
    assert!(next > Timestamp::now().0 + 25 * 60_000, "due again later");
    assert!(!e.removed().await);
    assert!(e.events(event::HEALTH_CHECK_FAILED).await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_repair_waits_while_a_stream_is_open() {
    let _serial = SERIAL.lock().await;
    let e = env(Setup::new("rp7")).await;
    let open = e.downloader.activity();
    let h = e.health.check(&e.file_id).await.unwrap().unwrap();
    assert_eq!(h.state, state::REPAIRING);
    tokio::time::sleep(StdDuration::from_millis(1500)).await;
    assert!(e.health.repairs().pending(&e.file_id));
    assert_eq!(e.state().await.as_deref(), Some(state::REPAIRING));
    assert!(!e.patch_dir().exists());
    drop(open);
    tokio::time::timeout(
        StdDuration::from_secs(120),
        e.health.repairs().wait(&e.file_id),
    )
    .await
    .expect("the repair ends");
    assert_eq!(e.state().await.as_deref(), Some(state::REPAIRED));
}

/// Adds a second on-demand client with an account of its own and starts
/// its downloader.
async fn second_downloader(e: &Env) -> Arc<UsenetRuntime> {
    let nntp = LoopbackServer::start(Vec::new()).await.unwrap();
    let nntp: &'static LoopbackServer = Box::leak(Box::new(nntp));
    let settings = ClientSettings {
        name: "Usenet B".into(),
        ..client("a1", nntp.addr().port(), 2)
    };
    ClientStore::new(e.db.db().clone())
        .create_client(
            "u1",
            &settings,
            &crate::testing::passwords(&[]),
            Timestamp::now(),
        )
        .await
        .unwrap();
    crate::downloaders::sync(e.db.db(), &e.usenet)
        .await
        .unwrap();
    e.usenet.get("u1").await.expect("the second downloader")
}

/// A repair waits only for its own downloader: a stream open on another
/// client's downloader does not hold it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_on_another_downloader_does_not_hold_the_repair() {
    let _serial = SERIAL.lock().await;
    let e = env(Setup::new("rp7b")).await;
    let other = second_downloader(&e).await;
    let open = other.activity();
    assert!(other.busy());
    let h = e.health.check(&e.file_id).await.unwrap().unwrap();
    assert_eq!(h.state, state::REPAIRING);
    tokio::time::timeout(
        StdDuration::from_secs(120),
        e.health.repairs().wait(&e.file_id),
    )
    .await
    .expect("the repair ends while the other stream is open");
    assert_eq!(e.state().await.as_deref(), Some(state::REPAIRED));
    assert!(e.patch_dir().exists());
    drop(open);
}
