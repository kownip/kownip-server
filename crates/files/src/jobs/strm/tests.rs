//! The `.strm` export: the folder pass, the settings check, the status and
//! the debounced timer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::*;
use moss_catalog::Store;
use moss_platform::db::dbtest::TestDb;
use moss_platform::paths::BoxFuture;
use moss_platform::timestamp::Timestamp;
use tokio_util::sync::CancellationToken;

/// Library roots from a list a test may change.
struct Roots(std::sync::Mutex<Vec<String>>);

impl LibraryRoots for Roots {
    fn root_paths(&self) -> BoxFuture<'_, Result<Vec<String>, String>> {
        let roots = self.0.lock().expect("roots").clone();
        Box::pin(async move { Ok(roots) })
    }
}

/// Libraries per user; every other user sees none.
struct Grants(HashMap<String, Vec<String>>);

#[async_trait::async_trait]
impl identity::Access for Grants {
    async fn libraries(&self, user_id: &str) -> Result<Vec<String>, identity::Error> {
        Ok(self.0.get(user_id).cloned().unwrap_or_default())
    }
}

/// Two users (`u-admin`, an admin, and `u-bob`, who may see only "Films"),
/// "Films" with a file on disk (`Heat.mkv`) and a stream marker
/// (`Alien.kownip-stream`), "Shows" with a file on disk (`Lost.mkv`), and
/// an export into a folder that does not exist yet.
struct Fixture {
    db: TestDb,
    keys: Keys,
    roots: Arc<Roots>,
    _films_root: tempfile::TempDir,
    _shows_root: tempfile::TempDir,
    data: tempfile::TempDir,
    out: tempfile::TempDir,
    films: String,
}

impl Fixture {
    async fn new() -> Fixture {
        let db = moss_platform::db::dbtest::open_test_db().await;
        for (id, username, admin) in [("u-admin", "admin", true), ("u-bob", "bob", false)] {
            db.db()
                .query(
                    "INSERT INTO users (id, username, display_name, is_admin, created_at, updated_at) \
                     VALUES (?, ?, ?, ?, 0, 0)",
                )
                .bind(id)
                .bind(username)
                .bind(username)
                .bind(admin)
                .execute(db.db())
                .await
                .expect("user");
        }
        let store = Arc::new(Store::new(db.db().clone()));
        let films_root = tempfile::tempdir().expect("root");
        let shows_root = tempfile::tempdir().expect("root");
        let films = add_library(&store, "Films", films_root.path()).await;
        let shows = add_library(&store, "Shows", shows_root.path()).await;
        add_file(&store, &films, films_root.path(), "Heat.mkv").await;
        add_file(&store, &films, films_root.path(), "Alien.kownip-stream").await;
        add_file(&store, &shows, shows_root.path(), "Lost.mkv").await;
        let roots = Arc::new(Roots(std::sync::Mutex::new(vec![
            films_root.path().to_string_lossy().into_owned(),
            shows_root.path().to_string_lossy().into_owned(),
        ])));
        Fixture {
            keys: Keys::new(db.db().clone()),
            db,

            roots,
            _films_root: films_root,
            _shows_root: shows_root,
            data: tempfile::tempdir().expect("data"),
            out: tempfile::tempdir().expect("out"),
            films,
        }
    }

    /// The export folder.
    fn dir(&self) -> PathBuf {
        self.out.path().join("strm")
    }

    async fn key(&self, user_id: &str) -> Credential {
        let (key, secret) = self
            .keys
            .create("jellyfin", user_id, Timestamp(1))
            .await
            .expect("key");
        Credential {
            id: key.id,
            key: crate::keys::MacKey::of(&secret),
        }
    }

    /// Settings that turn the export on for `key`.
    fn settings(&self, key: &Credential, files: Files) -> Settings {
        Settings {
            enabled: true,
            dir: self.dir().to_string_lossy().into_owned(),
            key: key.id.clone(),
            base_url: String::new(),
            public_url: "https://media.example".to_string(),
            files,
        }
    }

    fn export(&self, settings: Settings) -> Arc<Export> {
        let grants = Grants(HashMap::from([(
            "u-bob".to_string(),
            vec![self.films.clone()],
        )]));
        Arc::new(
            Export::new(
                self.db.db().clone(),
                Arc::clone(&self.roots) as Arc<dyn LibraryRoots>,
                self.data.path().to_string_lossy().into_owned(),
                settings,
            )
            .with_access(Arc::new(grants)),
        )
    }
}

async fn add_library(store: &Store, name: &str, root: &Path) -> String {
    let mut library = moss_catalog::Library {
        name: name.to_string(),
        kind: moss_catalog::KIND_MOVIES.to_string(),
        root_path: root.to_string_lossy().into_owned(),
        ..moss_catalog::Library::default()
    };
    store.create_library(&mut library).await.expect("library");
    library.id
}

/// A movie with one file `rel` in `library`; returns the file id.
async fn add_file(store: &Store, library: &str, root: &Path, rel: &str) -> String {
    std::fs::write(root.join(rel), rel.as_bytes()).expect("write");
    let mut movie = moss_catalog::Movie {
        library_id: library.to_string(),
        title: rel.to_string(),
        sort_title: rel.to_string(),
        ..moss_catalog::Movie::default()
    };
    store.create_movie(&mut movie).await.expect("movie");
    let mut file = moss_catalog::VideoFile {
        owner_kind: moss_catalog::OWNER_MOVIE.to_string(),
        owner_id: movie.id.clone(),
        library_id: library.to_string(),
        rel_path: rel.to_string(),
        size: rel.len() as i64,
        mtime: Timestamp(1_000),
        version: "v1".to_string(),
        ..moss_catalog::VideoFile::default()
    };
    store
        .save_video_file(&mut file, &mut [])
        .await
        .expect("file");
    file.id
}

// --- settings check -------------------------------------------------------

#[tokio::test]
async fn turning_it_on_needs_a_folder_a_key_and_a_base_url() {
    let f = Fixture::new().await;
    let key = f.key("u-admin").await;
    let export = f.export(Settings::default());
    let full = f.settings(&key, Files::All);

    let mut no_base = full.clone();
    no_base.public_url.clear();
    assert_eq!(export.check(&no_base).await.unwrap_err().0, BASE_URL_KEY);
    let mut own_base = no_base.clone();
    own_base.base_url = "http://10.0.0.2:8080".to_string();
    assert_eq!(export.check(&own_base).await, Ok(()));

    let mut no_dir = full.clone();
    no_dir.dir.clear();
    assert_eq!(export.check(&no_dir).await.unwrap_err().0, DIR_KEY);
    let mut no_key = full.clone();
    no_key.key.clear();
    assert_eq!(export.check(&no_key).await.unwrap_err().0, KEY_KEY);

    // Off, half-filled settings may be stored.
    let mut off = no_base;
    off.enabled = false;
    off.dir.clear();
    assert_eq!(export.check(&off).await, Ok(()));
}

// --- the timer ------------------------------------------------------------

// --- timed passes (question 29 (a)) ------------------------------------------

/// A scheduler with the export's kind, running until the token is cancelled.
fn running_scheduler(
    f: &Fixture,
    export: &Arc<Export>,
) -> (
    Arc<Scheduler>,
    CancellationToken,
    tokio::task::JoinHandle<()>,
) {
    let s = Arc::new(Scheduler::new(
        Arc::new(tasks::Store::new(f.db.db().clone())),
        tasks::Options::default(),
    ));
    register(&s, export).expect("register");
    let token = CancellationToken::new();
    let run = {
        let (s, token) = (Arc::clone(&s), token.clone());
        tokio::spawn(async move {
            s.run(token).await.expect("run");
        })
    };
    (s, token, run)
}

async fn jobs(s: &Scheduler) -> Vec<Job> {
    s.store().list_jobs(&[]).await.expect("jobs")
}

/// The first timed pass writes files and is kept; the next one changes
/// nothing and leaves no job.
#[tokio::test]
async fn a_timed_pass_that_changed_nothing_leaves_no_job() {
    let f = Fixture::new().await;
    let key = f.key("u-admin").await;
    let export = f.export(f.settings(&key, Files::All));
    let (s, token, run) = running_scheduler(&f, &export);
    for _ in 0..2 {
        let job = export.tick(&s).await.expect("a job");
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            s.until_job_done(&job.id),
        )
        .await
        .expect("the pass ends");
    }
    let kept = jobs(&s).await;
    assert_eq!(kept.len(), 1, "only the pass that wrote files: {kept:?}");
    token.cancel();
    run.await.expect("join");
}

/// "Run now" beside timer passes that end at once: each run answers with
/// its job, never an error. A stress check only: it did not reproduce the
/// contract gate's 500 on the old code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_now_answers_with_its_job_while_passes_end_at_once() {
    let f = Fixture::new().await;
    let key = f.key("u-admin").await;
    let export = f.export(f.settings(&key, Files::All));
    let (s, token, run) = running_scheduler(&f, &export);
    let runner = run_now(Arc::clone(&export), Arc::clone(&s));
    for _ in 0..60 {
        let ticked = {
            let (export, s) = (Arc::clone(&export), Arc::clone(&s));
            tokio::spawn(async move { export.tick(&s).await })
        };
        let runs: Vec<_> = (0..3)
            .map(|_| tokio::spawn(runner("u-admin".to_string())))
            .collect();
        for r in runs {
            let started = r.await.expect("join").expect("run now");
            assert_eq!(started.len(), 1);
        }
        let _ = ticked.await.expect("tick");
    }
    token.cancel();
    run.await.expect("join");
}

/// A job whose pass ended cannot be promoted ("tasks: job is not active",
/// the 500 the old start-then-promote runner gave), and "Run now" after
/// that pass answers with a new job at `requested`. This does not force the
/// race itself (the old runner passes it too): the window inside one
/// `start_job` is forced in the scheduler's timed tests
/// (`a_start_whose_active_job_ends_and_is_deleted_before_the_promote_creates_a_new_job`).
#[tokio::test]
async fn run_now_after_the_pass_ended_answers_with_a_job() {
    let f = Fixture::new().await;
    let key = f.key("u-admin").await;
    let export = f.export(f.settings(&key, Files::All));
    let (s, token, run) = running_scheduler(&f, &export);
    let (job, _) = export
        .request(&s, "u-admin", Priority::Background)
        .await
        .expect("start");
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        s.until_job_done(&job.id),
    )
    .await
    .expect("the pass ends");
    assert!(matches!(
        s.promote(&job.id, Priority::Requested).await,
        Err(tasks::Error::JobInactive)
    ));
    let started = run_now(Arc::clone(&export), Arc::clone(&s))("u-admin".to_string())
        .await
        .expect("run now");
    assert_eq!(started.len(), 1);
    let (again, promoted) = &started[0];
    assert!(!promoted);
    assert_ne!(again.id, job.id);
    assert_eq!(again.priority, Priority::Requested);
    token.cancel();
    run.await.expect("join");
}

/// A settings check that runs while the job claims the folder must not take
/// the job's own marker for another program's file.
#[test]
fn a_folder_the_export_is_claiming_is_claimable() {
    let base = tempfile::tempdir().expect("tempdir");
    for i in 0..500 {
        let dir = base.path().join(i.to_string());
        std::fs::create_dir(&dir).expect("folder");
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            let job = s.spawn(|| {
                start.wait();
                claim(&dir)
            });
            start.wait();
            while !job.is_finished() {
                check_claimable(&dir).expect("check during the claim");
            }
            job.join().expect("job").expect("claim");
        });
    }
}
