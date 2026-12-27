//! The Go tests of `internal/app`, ported. The contract tests that need the
//! real vod engine are in `contract_tests.rs` and skip without
//! `KOWNIP_TEST_CORPUS`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::json;
use serde_json::value::RawValue;
use tokio_util::sync::CancellationToken;

use kownip_mocks::vod as stub;
use moss_admin::settings::service::SERVER;
use moss_config::Config;
use moss_jobs::tasks::JobState;
use moss_platform::config;
use moss_platform::logging::Memory;
use moss_platform::secrets::Secret;

use super::*;

/// Collects the app's log lines so a test can read them, as Go's
/// `syncBuffer` did.
#[derive(Default)]
pub struct TestLog(Mutex<String>);

impl TestLog {
    /// Everything logged so far.
    pub fn captured(&self) -> String {
        self.0.lock().expect("log lock").clone()
    }
}

impl Log for TestLog {
    fn info(&self, message: &str, fields: &[(&str, String)]) {
        let mut out = self.0.lock().expect("log lock");
        out.push_str(&line(message, fields));
        out.push('\n');
    }
    fn warn(&self, message: &str, fields: &[(&str, String)]) {
        self.info(message, fields);
    }
    fn error(&self, message: &str, fields: &[(&str, String)]) {
        self.info(message, fields);
    }
}

/// A valid configuration over `dir`, as the Go tests built one by hand: no
/// ffmpeg, so transcoding stays off.
pub fn test_config(dir: &std::path::Path) -> Config {
    Config {
        http_addr: "127.0.0.1:8080".to_string(),
        data_dir: dir.to_string_lossy().into_owned(),
        db_driver: "sqlite".to_string(),
        db_dsn: dir.join("moss.db").to_string_lossy().into_owned(),
        log_level: "info".to_string(),
        session_idle: moss_config::DEFAULT_SESSION_IDLE,
        session_drop: moss_config::DEFAULT_SESSION_DROP,
        auth_session_ttl: config::DEFAULT_AUTH_SESSION_TTL,
        auth_session_max_age: config::DEFAULT_AUTH_SESSION_MAX_AGE,
        playback_link_ttl: moss_config::DEFAULT_PLAYBACK_LINK_TTL,
        library_scan_schedule: "manual".to_string(),
        metadata_language: "en-US".to_string(),
        metadata_country: "US".to_string(),
        search_alias_languages: "en".to_string(),
        search_alias_countries: "US".to_string(),
        acquisition_enabled: Some(true),
        acquisition_rss_interval_minutes: moss_config::DEFAULT_RSS_INTERVAL_MINUTES,
        save_titles: true,
        ..Config::default()
    }
}

/// The fake engine: it probes every id successfully, as Go's `fakeEngine`
/// did, and answers the rest from the stub.
pub fn fake_engine() -> Arc<dyn moss_vodengine::Engine> {
    Arc::new(ProbeAnything::new(|id| moss_vodengine::MediaInfo {
        id: moss_vodengine::Id::new(id),
        container: "matroska".to_string(),
        duration_ms: 60_000,
        ..moss_vodengine::MediaInfo::default()
    }))
}

/// Probes any id; the scan needs no fixture to finish. The stub serves the
/// manifests of what was probed.
pub struct ProbeAnything {
    stub: stub::Engine,
    info: fn(&str) -> moss_vodengine::MediaInfo,
    /// A probe waits while a test holds this, and then fails when it is true.
    pub broken: tokio::sync::Mutex<bool>,
    /// What [`moss_vodengine::Engine::capabilities`] says about transcoding.
    pub transcode: Option<moss_vodengine::TranscodeCapabilities>,
}

impl ProbeAnything {
    /// An engine that finds `info(id)` in every file.
    pub fn new(info: fn(&str) -> moss_vodengine::MediaInfo) -> ProbeAnything {
        ProbeAnything {
            stub: stub::new(BTreeMap::new()).build(),
            info,
            broken: tokio::sync::Mutex::new(false),
            transcode: None,
        }
    }
}

#[async_trait::async_trait]
impl moss_vodengine::Engine for ProbeAnything {
    async fn serve(&self, request: moss_vodengine::VodRequest) -> moss_vodengine::VodResponse {
        self.stub.serve(request).await
    }

    async fn probe(
        &self,
        id: &str,
        _cancel: &CancellationToken,
    ) -> moss_vodengine::Result<moss_vodengine::MediaInfo> {
        if *self.broken.lock().await {
            return Err(moss_vodengine::Error::new("the file is broken"));
        }
        let info = (self.info)(id);
        self.stub.add(id, info.clone());
        Ok(info)
    }

    async fn capabilities(&self) -> moss_vodengine::Capabilities {
        moss_vodengine::Capabilities {
            transcode: self.transcode.clone(),
            ..self.stub.capabilities().await
        }
    }

    async fn can_serve(
        &self,
        info: &moss_vodengine::MediaInfo,
        target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<moss_vodengine::Verdict> {
        self.stub.can_serve(info, target).await
    }

    async fn location(
        &self,
        id: &str,
        target: &moss_vodengine::Target,
    ) -> moss_vodengine::Result<String> {
        self.stub.location(id, target).await
    }

    async fn with_engine(
        &self,
        task: moss_vodengine::EngineTask,
    ) -> moss_vodengine::Result<moss_vodengine::TaskOutput> {
        // Everything but the probe is the stub's, and the stub answers inline.
        self.stub.with_engine(task).await
    }

    async fn invalidate(&self, id: &str) {
        self.stub.invalidate(id).await
    }

    async fn release(&self, id: &str) {
        self.stub.release(id).await
    }

    async fn set_hardware(
        &self,
        settings: &moss_vodengine::HWSettings,
    ) -> moss_vodengine::Result<()> {
        self.stub.set_hardware(settings).await
    }

    async fn close(&self) -> moss_vodengine::Result<()> {
        self.stub.close().await
    }
}

/// A running app and what its tests read from it.
pub struct Env {
    /// Keeps the temp directory (and so the database) alive with the app.
    _base: tempfile::TempDir,
    pub app: Arc<App>,
}

/// Builds an app over a temp directory with the fake engine, as Go's
/// `newEnv` did.
pub async fn new_env(key: Secret) -> Env {
    new_env_with(key, |_cfg| {}).await
}

/// [`new_env`] with a hook to change the configuration first.
pub async fn new_env_with(key: Secret, mutate: impl FnOnce(&mut Config)) -> Env {
    let base = tempfile::tempdir().expect("temp dir");
    let data_dir = base.path().join("data");
    let root = base.path().join("library");
    std::fs::create_dir_all(&root).expect("library dir");
    let mut cfg = test_config(&data_dir);
    cfg.tmdb_api_key = key;
    mutate(&mut cfg);
    let logs = Arc::new(TestLog::default());
    let engine = fake_engine();
    let app = App::new(
        cfg,
        Deps {
            engine: Some(Arc::clone(&engine)),
            log: Some(Arc::clone(&logs) as Arc<dyn Log>),
            ..Deps::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("app: {e}"));
    let _ = &logs;
    Env { _base: base, app }
}

// --- New and Close -----------------------------------------------------

// --- library delete ----------------------------------------------------

// --- metrics -----------------------------------------------------------

// --- live settings -----------------------------------------------------

/// `TestNewStartsMetadataAndReindexOnTheScheduler`.
#[tokio::test]
async fn new_starts_metadata_and_reindex_on_the_scheduler() {
    let env = new_env(Secret::default()).await;
    let (job, promoted) = env.app.reindex.start("").await.expect("reindex");
    assert!(!promoted, "a fresh reindex was promoted");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let job = env.app.tasks.store().get_job(&job.id).await.expect("job");
        if job.state == JobState::Completed {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "reindex job is {}",
            job.state.as_str()
        );
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

// --- live settings plumbing --------------------------------------------

/// A patch reaches each applier group: the log level, the link TTL, the
/// server name, the search policy and the hardware settings. Each is read on
/// the next use, so no restart is needed.
#[tokio::test]
async fn a_patch_applies_to_each_applier_group() {
    let handle = Arc::new(Memory::new());
    let base = tempfile::tempdir().expect("temp dir");
    let data_dir = base.path().join("data");
    let mut cfg = test_config(&data_dir);
    cfg.server_name = "Before".to_string();
    let app = App::new(
        cfg,
        Deps {
            engine: Some(fake_engine()),
            log_handle: Some(Arc::clone(&handle) as Arc<dyn logging::Handle>),
            ..Deps::default()
        },
    )
    .await
    .expect("new");
    assert_eq!(app.server_name(), "Before");

    let mut patch: BTreeMap<String, Box<RawValue>> = BTreeMap::new();
    for (key, value) in [
        ("KOWNIP_SERVER_LOG_LEVEL", json!("debug")),
        ("KOWNIP_PLAYBACK_LINK_TTL", json!("2h")),
        ("KOWNIP_SERVER_NAME", json!("After")),
        ("KOWNIP_SEARCH_ONLINE_FOR_USERS", json!("false")),
        ("KOWNIP_SEARCH_ONLINE_PER_MINUTE", json!(3)),
        ("KOWNIP_LIBRARIES_DEFAULT_SCAN_SCHEDULE", json!("1h")),
        ("KOWNIP_METADATA_SWEEP_SCHEDULE", json!("0 4 * * *")),
        ("KOWNIP_JOBS_PRUNE_SCHEDULE", json!("6h")),
    ] {
        patch.insert(
            key.to_string(),
            RawValue::from_string(value.to_string()).expect("raw"),
        );
    }
    app.settings.patch(SERVER, patch).await.expect("patch");

    assert_eq!(handle.level(), Some(Level::Debug));
    assert_eq!(
        app.playback_link_ttl(),
        Duration(2 * moss_platform::timestamp::HOUR.0)
    );
    assert_eq!(app.server_name(), "After");
    assert_eq!(app.library_scan_schedule_default(), "1h0m0s");
    // The timers take the new schedules.
    let timers = app.schedules.snapshot();
    let text = |id: &str| {
        timers
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.schedule.clone())
    };
    assert_eq!(text("metadata.sweep").as_deref(), Some("0 4 * * *"));
    assert_eq!(text("tasks.prune").as_deref(), Some("6h0m0s"));
    assert_eq!(app.online_policy().per_minute, 3);
    assert!(!app.online_policy().users_allowed);
    app.close().await.expect("close");
}

/// Each schedule that names a setting follows that setting at once, and the
/// row shows the new interval and the next run (item "change a schedule"). A
/// listed schedule is real work on a timer: the NFS export, the library mount
/// and the Jellyfin listener are services, not schedules.
#[tokio::test]
async fn each_named_schedule_setting_changes_its_timer_at_once() {
    let base = tempfile::tempdir().expect("temp dir");
    let data_dir = base.path().join("data");
    let app = App::new(
        test_config(&data_dir),
        Deps {
            engine: Some(fake_engine()),
            ..Deps::default()
        },
    )
    .await
    .expect("new");

    let before = app.schedules.snapshot();
    for t in &before {
        assert!(
            !t.id.starts_with("export.nfs") && t.id != "export.mount" && t.id != "export.jellyfin",
            "{} is a service, not a schedule",
            t.id
        );
        if t.scope == "server" && t.id != "export.strm" {
            assert_ne!(t.schedule, "manual", "{} has no timer", t.id);
        }
    }
    let named: Vec<(String, String)> = before
        .iter()
        .filter_map(|t| t.setting.clone().map(|key| (t.id.clone(), key)))
        .collect();
    // The snapshot is listed only when the database has snapshots.
    for id in [
        "metadata.changes",
        "metadata.sweep",
        "tasks.prune",
        moss_acquisition::wanted::RSS_SCHEDULE,
    ] {
        assert!(
            named.iter().any(|(named_id, _)| named_id == id),
            "{id} names no setting"
        );
    }

    let mut patch: BTreeMap<String, Box<RawValue>> = BTreeMap::new();
    for (_, key) in &named {
        // The RSS sync is set in minutes.
        let value = if key == moss_acquisition::wanted::RSS_SETTING {
            json!(7 * 60)
        } else {
            json!("7h0m0s")
        };
        patch.insert(
            key.clone(),
            RawValue::from_string(value.to_string()).expect("raw"),
        );
    }
    app.settings.patch(SERVER, patch).await.expect("patch");

    let after = app.schedules.snapshot();
    for (id, key) in &named {
        let row = after.iter().find(|t| &t.id == id).expect("row");
        assert_eq!(row.schedule, "7h0m0s", "{id} did not follow {key}");
        assert_eq!(row.cadence_s, Some(7 * 3600), "{id} cadence");
        assert!(row.next_run.is_some(), "{id} shows no next run");
    }
    app.close().await.expect("close");
}

/// With acquisition off, nothing that serves only acquisition is listed or
/// runs, and the other upkeep goes on.
#[tokio::test]
async fn acquisition_off_lists_no_schedule_of_it() {
    for on in [true, false] {
        let base = tempfile::tempdir().expect("temp dir");
        let mut cfg = test_config(&base.path().join("data"));
        cfg.acquisition_enabled = Some(on);
        let deps = Deps {
            engine: Some(fake_engine()),
            ..Deps::default()
        };
        let app = App::new(cfg, deps).await.expect("new");
        let ids: Vec<String> = app.schedules.snapshot().into_iter().map(|t| t.id).collect();
        for id in ["usenet.layouts", moss_acquisition::wanted::RSS_SCHEDULE] {
            assert_eq!(ids.iter().any(|t| t == id), on, "{id}: {ids:?}");
        }
        assert!(ids.iter().any(|t| t == "metadata.sweep"), "{ids:?}");
        app.close().await.expect("close");
    }
}

/// The snapshot schedule is never `manual`: the setting refuses it.
#[tokio::test]
async fn the_snapshot_schedule_refuses_manual() {
    let base = tempfile::tempdir().expect("temp dir");
    let data_dir = base.path().join("data");
    let app = App::new(
        test_config(&data_dir),
        Deps {
            engine: Some(fake_engine()),
            ..Deps::default()
        },
    )
    .await
    .expect("new");
    let mut patch: BTreeMap<String, Box<RawValue>> = BTreeMap::new();
    patch.insert(
        "KOWNIP_JOBS_SNAPSHOT_SCHEDULE".to_string(),
        RawValue::from_string(json!("manual").to_string()).expect("raw"),
    );
    assert!(app.settings.patch(SERVER, patch).await.is_err());
    if let Some(row) = app
        .schedules
        .snapshot()
        .into_iter()
        .find(|t| t.id == "db.backup")
    {
        assert_eq!(row.schedule, "24h0m0s");
    }
    app.close().await.expect("close");
}

// --- work dir ----------------------------------------------------------

fn work_dir_config(data_dir: &std::path::Path) -> Config {
    let mut cfg = test_config(data_dir);
    cfg.transcode_work_dir = data_dir.join("transcode").to_string_lossy().into_owned();
    cfg
}

async fn new_work_dir_app(cfg: Config, log: Arc<dyn Log>) -> Arc<App> {
    App::new(
        cfg,
        Deps {
            engine: Some(fake_engine()),
            log: Some(log),
            ..Deps::default()
        },
    )
    .await
    .expect("new")
}

async fn patch_work_dir(app: &Arc<App>, work: &str) {
    let mut patch: BTreeMap<String, Box<RawValue>> = BTreeMap::new();
    patch.insert(
        "KOWNIP_TRANSCODE_WORK_DIR".to_string(),
        RawValue::from_string(json!(work).to_string()).expect("raw"),
    );
    app.settings
        .patch(SERVER, patch)
        .await
        .expect("patch work dir");
}

/// `TestStoredWorkDirWithVodMarkerIsAdopted`.
#[tokio::test]
async fn stored_work_dir_with_vod_marker_is_adopted() {
    let base = tempfile::tempdir().expect("temp dir");
    let data_dir = base.path().join("data");
    let cfg = work_dir_config(&data_dir);
    let work = base.path().join("segments");

    let first = new_work_dir_app(cfg.clone(), Arc::new(TestLog::default())).await;
    patch_work_dir(&first, &work.to_string_lossy()).await;
    let resolved = std::fs::canonicalize(&work).expect("resolve");
    std::fs::write(work.join(".vod-transcode"), b"x").expect("marker");
    std::fs::write(work.join("segment"), b"x").expect("segment");
    first.close().await.expect("close");

    let logs = Arc::new(TestLog::default());
    let second = new_work_dir_app(cfg, Arc::clone(&logs) as Arc<dyn Log>).await;
    assert_eq!(
        second.config.transcode_work_dir,
        resolved.to_string_lossy(),
        "the marked directory was not adopted"
    );
    assert!(
        !logs.captured().contains("KOWNIP_TRANSCODE_WORK_DIR"),
        "a marked directory was reported: {}",
        logs.captured()
    );
    second.close().await.expect("close");
}

/// The snapshot files in a data directory's backups folder.
fn snapshot_names(data_dir: &std::path::Path) -> Vec<String> {
    match std::fs::read_dir(data_dir.join(db::backup::DIR)) {
        Ok(entries) => entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn sqlite_file_config(data_dir: &std::path::Path) -> Config {
    Config {
        data_dir: data_dir.to_string_lossy().into_owned(),
        db_driver: "sqlite".to_string(),
        db_dsn: data_dir.join("moss.db").to_string_lossy().into_owned(),
        ..Config::default()
    }
}

#[tokio::test]
async fn pending_migrations_on_an_old_database_write_a_snapshot_first() {
    let data = tempfile::tempdir().unwrap();
    let cfg = sqlite_file_config(data.path());
    let database = db::open(&cfg.db_driver, &cfg.db_dsn).await.unwrap();
    // A database one migration behind a build that has one more.
    database.migrate().await.unwrap();
    let mut migrations = db::MIGRATIONS.to_vec();
    migrations.push(("0002_test_marker", "CREATE TABLE test_marker (id INTEGER)"));

    migrate_with_snapshot(&cfg, &database, &migrations)
        .await
        .unwrap();
    database
        .execute("SELECT COUNT(*) FROM test_marker")
        .await
        .expect("the new migration ran");
    database.close().await;

    let names = snapshot_names(data.path());
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].ends_with("-pre-migrate.db"), "{names:?}");
}
