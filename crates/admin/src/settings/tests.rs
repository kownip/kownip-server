//! The Go tests of `internal/admin/settings`, ported.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::handler::Handler as _;
use http::{Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::value::RawValue;
use serde_json::{json, Value};

use super::http::Handler;
use super::service::{Applier, Options, Service, Stored};
use super::store::Store;
use super::workdir::WORK_DIR_KEY;
use super::Error;
use moss_config::{Config, Registry};
use moss_platform::api::{self, Failure};
use moss_platform::config::BoxFuture;
use moss_platform::config::{Resolved, SettingValue, Settings};
use moss_platform::db::dbtest;
use moss_platform::identity;
use moss_platform::paths::LibraryRoots;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::HOUR;

// --- fixtures ---------------------------------------------------------

#[derive(Default)]
struct FakeStoreState {
    values: HashMap<String, String>,
    all_error: Option<String>,
    apply_error: bool,
    applied: usize,
}

#[derive(Clone, Default)]
struct FakeStore {
    state: Arc<Mutex<FakeStoreState>>,
}

impl FakeStore {
    fn new(values: Option<HashMap<String, String>>) -> FakeStore {
        let store = FakeStore::default();
        store.state.lock().unwrap().values = values.unwrap_or_default();
        store
    }

    fn values(&self) -> HashMap<String, String> {
        self.state.lock().unwrap().values.clone()
    }

    fn applied(&self) -> usize {
        self.state.lock().unwrap().applied
    }

    fn fail_all(&self) {
        self.state.lock().unwrap().all_error = Some("boom".to_string());
    }
}

impl Stored for FakeStore {
    fn all(&self) -> BoxFuture<'_, Result<BTreeMap<String, String>, Error>> {
        Box::pin(async move {
            let state = self.state.lock().unwrap();
            if let Some(error) = &state.all_error {
                return Err(Error::new(error.clone()));
            }
            Ok(state.values.clone().into_iter().collect())
        })
    }

    fn apply(
        &self,
        set: BTreeMap<String, String>,
        remove: Vec<String>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            if state.apply_error {
                return Err(Error::new("boom"));
            }
            state.applied += 1;
            for (key, value) in set {
                state.values.insert(key, value);
            }
            for key in remove {
                state.values.remove(&key);
            }
            Ok(())
        })
    }
}

/// Records what the service applied.
#[derive(Default)]
struct FakeApplier {
    /// Each call's changed settings, with the values in effect.
    calls: Mutex<Vec<Vec<(String, SettingValue)>>>,
    secrets: Mutex<Vec<(String, String)>>,
}

impl FakeApplier {
    fn calls(&self) -> Vec<Vec<(String, SettingValue)>> {
        self.calls.lock().unwrap().clone()
    }

    /// Every applied setting, with the last value.
    fn applied(&self) -> HashMap<String, SettingValue> {
        self.calls().into_iter().flatten().collect()
    }
}

impl Applier for FakeApplier {
    fn apply(&self, resolved: &[Resolved], changed: &[&str]) {
        let value = |key: &str| resolved_value(resolved, key).value;
        let call = changed.iter().map(|key| (key.to_string(), value(key)));
        self.calls.lock().unwrap().push(call.collect());
    }

    fn set_secret(&self, key: &str, secret: &Secret) {
        self.secrets
            .lock()
            .unwrap()
            .push((key.to_string(), secret.reveal().to_string()));
    }
}

/// The settings list over `cfg`.
fn list(cfg: Config) -> Arc<dyn Settings> {
    Arc::new(Registry::new(cfg))
}

fn test_config() -> Config {
    Config {
        http_addr: "127.0.0.1:8080".into(),
        data_dir: "data".into(),
        db_driver: "sqlite".into(),
        db_dsn: "data/moss.db".into(),
        log_level: "info".into(),
        playback_link_ttl: 6 * HOUR,
        ..Config::default()
    }
}

fn raw(value: Value) -> Box<RawValue> {
    RawValue::from_string(serde_json::to_string(&value).unwrap()).unwrap()
}

fn patch(pairs: &[(&str, Value)]) -> BTreeMap<String, Box<RawValue>> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), raw(value.clone())))
        .collect()
}

fn service(
    cfg: Config,
    store: Arc<FakeStore>,
    applier: Arc<FakeApplier>,
    opts: Options,
) -> Arc<Service> {
    Arc::new(Service::new(list(cfg), store, Some(applier), opts))
}

fn want_api_error(failure: Failure, status: StatusCode, code: &str) -> api::Error {
    match failure {
        Failure::Api(error) => {
            assert_eq!(
                (error.status, error.code.as_str()),
                (status, code),
                "error = {} {}",
                error.status,
                error.code
            );
            error
        }
        Failure::Internal(error) => panic!("error = {error}, want an API error"),
    }
}

fn details(error: &api::Error) -> HashMap<String, Value> {
    let Some(details) = &error.details else {
        return HashMap::new();
    };
    match serde_json::from_str::<Value>(details.get()) {
        Ok(Value::Object(map)) => map.into_iter().collect(),
        _ => HashMap::new(),
    }
}

fn resolved_value(resolved: &[Resolved], key: &str) -> Resolved {
    resolved
        .iter()
        .find(|r| r.key() == key)
        .unwrap_or_else(|| panic!("{key} missing from result"))
        .clone()
}

// --- the store contract -----------------------------------------------

#[tokio::test]
async fn store_contract() {
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());

    assert!(store.all().await.unwrap().is_empty(), "new store");

    store
        .apply(
            &[
                (
                    "KOWNIP_TRANSCODE_MAX_CONVERSIONS".to_string(),
                    "3".to_string(),
                ),
                ("KOWNIP_SERVER_LOG_LEVEL".to_string(), "debug".to_string()),
            ]
            .into_iter()
            .collect(),
            &[],
        )
        .await
        .unwrap();
    let all = store.all().await.unwrap();
    assert_eq!(all["KOWNIP_TRANSCODE_MAX_CONVERSIONS"], "3");
    assert_eq!(all["KOWNIP_SERVER_LOG_LEVEL"], "debug");

    // Upsert overwrites, and a removal in the same call lands too.
    store
        .apply(
            &[(
                "KOWNIP_TRANSCODE_MAX_CONVERSIONS".to_string(),
                "5".to_string(),
            )]
            .into_iter()
            .collect(),
            &["KOWNIP_SERVER_LOG_LEVEL".to_string()],
        )
        .await
        .unwrap();
    let all = store.all().await.unwrap();
    assert_eq!(all["KOWNIP_TRANSCODE_MAX_CONVERSIONS"], "5");
    assert!(
        !all.contains_key("KOWNIP_SERVER_LOG_LEVEL"),
        "log level still stored"
    );
}

// --- the service ------------------------------------------------------

/// The message of a refused value is for the person who typed it: it names no
/// environment variable, for any setting.
#[tokio::test]
async fn a_refused_value_is_explained_without_the_settings_key() {
    let svc = service(
        test_config(),
        Arc::default(),
        Arc::default(),
        Options::default(),
    );
    for setting in moss_config::settings().into_iter().filter(|s| s.writable) {
        for value in [json!("\u{1} no"), json!(-7), json!(true)] {
            let sent = patch(&[(setting.key.as_str(), value.clone())]);
            let Err(Failure::Api(error)) = svc.patch("root", sent).await else {
                continue;
            };
            let message = error.message.clone();
            assert!(
                !message.contains("KOWNIP_"),
                "{} {value}: {message}",
                setting.key
            );
            assert!(message.ends_with('.'), "{} {value}: {message}", setting.key);
        }
    }
    let sent = patch(&[(
        "KOWNIP_SERVER_PUBLIC_URL",
        json!("https://films.example.com:99999"),
    )]);
    let error = want_api_error(
        svc.patch("root", sent).await.unwrap_err(),
        StatusCode::BAD_REQUEST,
        "invalid_value",
    );
    assert_eq!(
        error.message,
        "This is not a valid address: the port number is wrong."
    );
    assert_eq!(details(&error)["key"], json!("KOWNIP_SERVER_PUBLIC_URL"));
}

#[tokio::test]
async fn patch_rejects_unknown_and_read_only_keys() {
    for key in ["KOWNIP_BOGUS", "KOWNIP_SERVER_HTTP_ADDR"] {
        let store = Arc::new(FakeStore::new(None));
        let applier = Arc::new(FakeApplier::default());
        let svc = service(
            test_config(),
            Arc::clone(&store),
            Arc::clone(&applier),
            Options::default(),
        );
        let error = want_api_error(
            svc.patch("root", patch(&[(key, json!("x"))]))
                .await
                .unwrap_err(),
            StatusCode::BAD_REQUEST,
            "invalid_setting",
        );
        assert_eq!(details(&error)["key"], json!(key), "details = {error:?}");
        assert_eq!(store.applied(), 0, "a rejected patch changed something");
        assert!(applier.applied().is_empty());
    }
}

#[tokio::test]
async fn patch_refuses_the_dotted_registry_name() {
    let store = Arc::new(FakeStore::new(None));
    let applier = Arc::new(FakeApplier::default());
    let svc = service(
        test_config(),
        Arc::clone(&store),
        Arc::clone(&applier),
        Options::default(),
    );
    // A writable setting, a read-only one and an unknown one: the dotted form
    // of a registered name is refused the same way, however it would end.
    for dotted in [
        "admin.settings.server.log_level",
        "admin.settings.server.http_addr",
    ] {
        let error = want_api_error(
            svc.patch("root", patch(&[(dotted, json!("debug"))]))
                .await
                .unwrap_err(),
            StatusCode::BAD_REQUEST,
            "dotted_setting_name",
        );
        let details = details(&error);
        assert_eq!(details["key"], json!(dotted));
        assert!(details["use"].as_str().unwrap().starts_with("KOWNIP_"));
    }
    assert_eq!(store.applied(), 0, "a rejected patch changed something");
    assert!(applier.applied().is_empty());
}

// --- the work dir -----------------------------------------------------

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: std::path::PathBuf,
}

impl TempDir {
    fn new() -> TempDir {
        let base = std::env::temp_dir().join(format!(
            "moss-settings-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        // The form a stored work dir takes on macOS, where the temp dir sits
        // behind a symlink.
        let path = std::fs::canonicalize(&base).unwrap();
        TempDir { path }
    }

    fn path(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    fn join(&self, name: &str) -> String {
        self.path.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &str) {
    std::fs::write(path, b"x").unwrap();
}

struct FakeLibraries {
    roots: Vec<String>,
}

impl LibraryRoots for FakeLibraries {
    fn root_paths(&self) -> moss_platform::paths::BoxFuture<'_, Result<Vec<String>, String>> {
        let roots = self.roots.clone();
        Box::pin(async move { Ok(roots) })
    }
}

/// A service whose process runs with `running` as its work dir and whose
/// libraries are `roots`.
fn work_dir_service(running: &str, roots: Vec<String>) -> (Arc<Service>, Arc<FakeStore>) {
    let mut cfg = test_config();
    cfg.transcode_work_dir = running.to_string();
    let store = Arc::new(FakeStore::new(None));
    let opts = Options {
        running_work_dir: running.to_string(),
        libraries: Some(Arc::new(FakeLibraries { roots })),
        ..Options::default()
    };
    (
        service(
            cfg,
            Arc::clone(&store),
            Arc::new(FakeApplier::default()),
            opts,
        ),
        store,
    )
}

fn new_test_handler() -> (Arc<Handler>, Arc<FakeStore>, Arc<FakeApplier>) {
    let cfg = test_config();
    let store = Arc::new(FakeStore::new(None));
    let applier = Arc::new(FakeApplier::default());
    let svc = service(
        cfg,
        Arc::clone(&store),
        Arc::clone(&applier),
        Options::default(),
    );
    (Arc::new(Handler::new(svc)), store, applier)
}

fn request(method: Method, uri: &str, body: Option<&str>) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(http::header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.unwrap_or_default().to_string()))
        .unwrap()
}

async fn get_config(handler: &Arc<Handler>) -> axum::response::Response {
    let request = request(Method::GET, "/api/v1/admin/config", None);
    super::http::get.call(request, Arc::clone(handler)).await
}

async fn patch_config(handler: &Arc<Handler>, body: &str) -> axum::response::Response {
    let mut request = request(Method::PATCH, "/api/v1/admin/config", Some(body));
    identity::with_user(request.extensions_mut(), identity::User::default());
    super::http::patch.call(request, Arc::clone(handler)).await
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

async fn config_items(response: axum::response::Response) -> Vec<Value> {
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_json(response).await;
    body["items"].as_array().unwrap().clone()
}

fn find_setting(items: &[Value], key: &str) -> Option<Value> {
    items.iter().find(|item| item["key"] == json!(key)).cloned()
}

#[tokio::test]
async fn work_dir_is_writable_in_list() {
    let (handler, _, _) = new_test_handler();
    let items = config_items(get_config(&handler).await).await;
    let item = find_setting(&items, WORK_DIR_KEY).expect("work dir missing");
    assert_eq!(item["writable"], json!(true));
}

#[tokio::test]
async fn work_dir_patch_rejects_bad_paths() {
    // (name, setup returns (path, roots), reason substring)
    type Setup = fn(&TempDir) -> (String, Vec<String>);
    let relative: Setup = |_base| ("transcode".to_string(), Vec::new());
    let empty: Setup = |_base| (String::new(), Vec::new());
    let parent_is_file: Setup = |base| {
        let file = base.join("file");
        write_file(&file);
        (format!("{file}/cache"), Vec::new())
    };
    let existing_file: Setup = |base| {
        let file = base.join("file");
        write_file(&file);
        (file, Vec::new())
    };
    let non_empty: Setup = |base| {
        let dir = base.join("full");
        std::fs::create_dir(&dir).unwrap();
        write_file(&format!("{dir}/keep.ts"));
        (dir, Vec::new())
    };
    let inside_library: Setup = |base| {
        let library = base.join("library");
        (format!("{library}/cache"), vec![library])
    };
    let library_itself: Setup = |base| {
        let library = base.join("library");
        (library.clone(), vec![library])
    };
    let inside_via_symlink: Setup = |base| {
        let library = base.join("library");
        std::fs::create_dir(&library).unwrap();
        let alias = base.join("alias");
        std::os::unix::fs::symlink(&library, &alias).unwrap();
        (format!("{alias}/cache"), vec![library])
    };
    let contains_library: Setup = |base| (base.path(), vec![base.join("library")]);
    let differing_spelling: Setup = |base| {
        let library = base.join("library");
        (
            format!("{}/library/../library/cache", base.path()),
            vec![format!("{library}/")],
        )
    };

    let cases: &[(&str, Setup, &str)] = &[
        ("relative path", relative, "absolute path"),
        ("empty path", empty, "absolute path"),
        (
            "parent is a file",
            parent_is_file,
            "cannot resolve the path",
        ),
        ("existing file", existing_file, "not a directory"),
        ("non-empty directory", non_empty, "not empty"),
        (
            "inside a library root",
            inside_library,
            "inside a library root",
        ),
        (
            "the library root itself",
            library_itself,
            "inside a library root",
        ),
        (
            "inside a library root reached through a symlink",
            inside_via_symlink,
            "inside a library root",
        ),
        (
            "contains a library root",
            contains_library,
            "contain a library root",
        ),
        (
            "library root whose spelling differs",
            differing_spelling,
            "inside a library root",
        ),
    ];
    for (name, setup, reason) in cases {
        let base = TempDir::new();
        let (path, roots) = setup(&base);
        let (svc, store) = work_dir_service(&base.join("running"), roots);
        let error = want_api_error(
            svc.patch("root", patch(&[(WORK_DIR_KEY, json!(path))]))
                .await
                .unwrap_err(),
            StatusCode::BAD_REQUEST,
            "invalid_value",
        );
        let details = details(&error);
        assert!(
            details["reason"]
                .as_str()
                .unwrap_or_default()
                .contains(reason),
            "{name}: reason = {:?}",
            details["reason"]
        );
        assert_eq!(details["key"], json!(WORK_DIR_KEY), "{name}");
        assert!(
            !store.values().contains_key(WORK_DIR_KEY),
            "{name}: a rejected path was stored"
        );
    }

    // Permission-based cases: a read-only directory can be written by root, so
    // they are skipped there, as Go's `os.Geteuid() == 0` skips them.
    for (name, nested) in [
        ("missing under a read-only directory", true),
        ("unwritable directory", false),
    ] {
        let base = TempDir::new();
        let locked = base.join("locked");
        std::fs::create_dir(&locked).unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
        if std::fs::write(format!("{locked}/probe"), b"x").is_ok() {
            let _ = std::fs::remove_file(format!("{locked}/probe"));
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
            eprintln!("skip {name}: root ignores directory permissions");
            continue;
        }
        let path = if nested {
            format!("{locked}/cache")
        } else {
            locked.clone()
        };
        let (svc, _) = work_dir_service(&base.join("running"), Vec::new());
        let error = want_api_error(
            svc.patch("root", patch(&[(WORK_DIR_KEY, json!(path))]))
                .await
                .unwrap_err(),
            StatusCode::BAD_REQUEST,
            "invalid_value",
        );
        let want = if nested {
            "cannot create the directory"
        } else {
            "not writable"
        };
        assert!(
            details(&error)["reason"]
                .as_str()
                .unwrap_or_default()
                .contains(want),
            "{name}: reason = {:?}",
            details(&error)["reason"]
        );
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
}

// --- HTTP -------------------------------------------------------------

#[tokio::test]
async fn get_config_lists_every_setting() {
    let (handler, _, _) = new_test_handler();
    let items = config_items(get_config(&handler).await).await;
    assert_eq!(items.len(), 112, "got {} settings", items.len());
    for key in [
        "KOWNIP_EXPORT_NFS_ENABLED",
        "KOWNIP_EXPORT_NFS_PORT",
        "KOWNIP_EXPORT_MOUNT_KEY",
        "KOWNIP_EXPORT_MOUNT_PATH",
        "KOWNIP_EXPORT_JELLYFIN_ENABLED",
        "KOWNIP_EXPORT_JELLYFIN_PORT",
        "KOWNIP_EXPORT_SABNZBD_ENABLED",
        "KOWNIP_EXPORT_SABNZBD_CATEGORIES",
    ] {
        let item = find_setting(&items, key).unwrap_or_else(|| panic!("{key} missing"));
        assert_eq!(item["writable"], json!(true), "{key}");
        assert_eq!(item["restart_required"], json!(false), "{key}");
        assert_eq!(item["page"], json!("export"), "{key}");
    }
    let nfs_port = find_setting(&items, "KOWNIP_EXPORT_NFS_PORT").unwrap();
    assert_eq!(nfs_port["value"], json!(11111));
    assert_eq!(nfs_port["type"], json!("integer"));
    let jellyfin_port = find_setting(&items, "KOWNIP_EXPORT_JELLYFIN_PORT").unwrap();
    assert_eq!(jellyfin_port["value"], json!(8096));
    for key in [
        "KOWNIP_JOBS_WORKERS",
        "KOWNIP_JOBS_DISK_SLOTS",
        "KOWNIP_JOBS_CPU_SLOTS",
        "KOWNIP_JOBS_TMDB_SLOTS",
        "KOWNIP_JOBS_AGE_AFTER",
        "KOWNIP_JOBS_KEEP",
        "KOWNIP_JOBS_MAX_AGE",
        "KOWNIP_JOBS_LOG_MAX_AGE",
        "KOWNIP_METADATA_STILLS",
        "KOWNIP_METADATA_STILLS_MAX_SIZE",
        "KOWNIP_METADATA_STILLS_MAX_AGE",
        "KOWNIP_METADATA_EPISODES_WITHOUT_FILES",
        "KOWNIP_METADATA_TMDB_RATE",
        "KOWNIP_METADATA_TMDB_BURST",
        "KOWNIP_METADATA_TMDB_TASK_SHARE",
    ] {
        let item = find_setting(&items, key).unwrap_or_else(|| panic!("{key} missing"));
        assert_eq!(item["writable"], json!(true), "{key}");
        assert_eq!(item["restart_required"], json!(false), "{key}");
        assert!(
            item["page"] == json!("jobs") || item["page"] == json!("metadata"),
            "{key}"
        );
    }

    let conversions = find_setting(&items, "KOWNIP_TRANSCODE_MAX_CONVERSIONS").unwrap();
    assert_eq!(conversions["value"], json!(0));
    assert_eq!(conversions["source"], json!("default"));
    assert_eq!(conversions["writable"], json!(true));
    assert_eq!(conversions["restart_required"], json!(false));
    assert_eq!(conversions["minimum"], json!(-1));
    assert!(conversions.get("automatic").is_none(), "nobody set it");
    assert_eq!(conversions["type"], json!("integer"));

    let log_level = find_setting(&items, "KOWNIP_SERVER_LOG_LEVEL").unwrap();
    assert_eq!(log_level["options"].as_array().unwrap().len(), 4);

    // An empty path is a real value, not an omitted one.
    let ffmpeg = find_setting(&items, "KOWNIP_TRANSCODE_FFMPEG_PATH").unwrap();
    assert_eq!(ffmpeg["value"], json!(""), "ffmpeg path");

    // A secret reports only whether it is set.
    let tmdb = find_setting(&items, "KOWNIP_METADATA_TMDB_API_KEY").unwrap();
    assert!(tmdb.get("value").is_none());
    assert_eq!(tmdb["set"], json!(false));
    assert_eq!(tmdb["writable"], json!(true));
    let tvdb = find_setting(&items, "KOWNIP_METADATA_TVDB_API_KEY").unwrap();
    assert!(tvdb.get("value").is_none());
    assert_eq!(tvdb["writable"], json!(true));

    // The wire types re the registry's declarations.
    let ttl = find_setting(&items, "KOWNIP_PLAYBACK_LINK_TTL").unwrap();
    assert_eq!(ttl["type"], json!("duration"));
    let play = find_setting(&items, "KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_MODE").unwrap();
    assert_eq!(play["type"], json!("enum"));
    let workers = find_setting(&items, "KOWNIP_JOBS_WORKERS").unwrap();
    assert_eq!(workers["default"], json!(0));
    assert_eq!(workers["type"], json!("integer"));
}

#[tokio::test]
async fn get_config_reports_what_automatic_comes_to() {
    let (handler, _, _) = new_test_handler();
    let handler = Arc::into_inner(handler).expect("one owner");
    let handler = Arc::new(handler.with_automatic("KOWNIP_TRANSCODE_MAX_CONVERSIONS", 2));
    let items = config_items(get_config(&handler).await).await;
    let conversions = find_setting(&items, "KOWNIP_TRANSCODE_MAX_CONVERSIONS").unwrap();
    assert_eq!(conversions["automatic"], json!(2));
    let workers = find_setting(&items, "KOWNIP_JOBS_WORKERS").unwrap();
    assert!(workers.get("automatic").is_none());
}

#[tokio::test]
async fn get_config_reports_the_last_untrusted_forwarder() {
    use moss_platform::http::client_addr::{TrustedProxies, DEFAULT_TRUSTED_PROXIES};
    let (handler, _, _) = new_test_handler();
    let proxies = Arc::new(TrustedProxies::from_text(DEFAULT_TRUSTED_PROXIES));
    let handler = Arc::into_inner(handler).expect("one owner");
    let handler = Arc::new(handler.with_proxies(Arc::clone(&proxies)));
    let body = body_json(get_config(&handler).await).await;
    assert!(body.get("untrusted_proxy").is_none(), "{body}");

    let mut headers = http::HeaderMap::new();
    headers.insert("x-forwarded-for", "198.51.100.1".parse().unwrap());
    proxies.resolve("10.0.3.100".parse().unwrap(), &headers);
    let body = body_json(get_config(&handler).await).await;
    assert_eq!(body["untrusted_proxy"], json!("10.0.3.100"));
}

/// A handler whose restart hook counts its calls.
fn restart_handler() -> (Handler, Arc<std::sync::atomic::AtomicUsize>) {
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (handler, _, _) = new_test_handler();
    let handler = Arc::into_inner(handler)
        .expect("one owner")
        .with_restart(Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
    (handler, calls)
}

fn restart_request(admin: bool) -> Request<Body> {
    let mut request = request(Method::POST, "/api/v1/admin/server/restart", None);
    moss_platform::identity::with_user(
        request.extensions_mut(),
        moss_platform::identity::User {
            id: "u1".to_string(),
            username: "someone".to_string(),
            display_name: "Someone".to_string(),
            is_admin: admin,
        },
    );
    request
}

#[tokio::test]
async fn get_config_says_whether_the_server_can_restart() {
    let (handler, _, _) = new_test_handler();
    let body = body_json(get_config(&handler).await).await;
    assert_eq!(body["can_restart"], json!(false), "{body}");

    let (handler, _) = restart_handler();
    let body = body_json(get_config(&Arc::new(handler)).await).await;
    assert_eq!(body["can_restart"], json!(true), "{body}");
}

#[tokio::test]
async fn restart_starts_one_restart_for_an_admin() {
    use tower::ServiceExt as _;
    let (handler, calls) = restart_handler();
    let mut mux = moss_platform::api::Mux::new();
    handler.routes(&mut mux);
    let response = mux.router().oneshot(restart_request(true)).await.unwrap();
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn restart_refuses_a_non_admin() {
    use tower::ServiceExt as _;
    let (handler, calls) = restart_handler();
    let mut mux = moss_platform::api::Mux::new();
    handler.routes(&mut mux);
    let response = mux.router().oneshot(restart_request(false)).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn restart_route_is_absent_when_the_process_cannot_restart() {
    use tower::ServiceExt as _;
    let (handler, _, _) = new_test_handler();
    let mut mux = moss_platform::api::Mux::new();
    Arc::into_inner(handler)
        .expect("one owner")
        .routes(&mut mux);
    let response = mux.router().oneshot(restart_request(true)).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn patch_config_refuses_a_non_admin() {
    use tower::ServiceExt as _;
    let (handler, store, applier) = new_test_handler();
    let mut mux = moss_platform::api::Mux::new();
    Arc::into_inner(handler)
        .expect("one owner")
        .routes(&mut mux);
    let mut request = request(
        Method::PATCH,
        "/api/v1/admin/config",
        Some(r#"{"KOWNIP_TRANSCODE_MAX_CONVERSIONS":3}"#),
    );
    moss_platform::identity::with_user(
        request.extensions_mut(),
        moss_platform::identity::User {
            id: "u1".to_string(),
            username: "viewer".to_string(),
            display_name: "Viewer".to_string(),
            is_admin: false,
        },
    );
    let response = mux.router().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = body_json(response).await;
    assert_eq!(body["error"]["code"], json!("forbidden"));
    assert_eq!(store.applied(), 0);
    assert!(applier.applied().is_empty());
}

#[tokio::test]
async fn patch_config_applies() {
    let (handler, store, applier) = new_test_handler();
    let response = patch_config(
        &handler,
        r#"{"KOWNIP_TRANSCODE_MAX_CONVERSIONS":4,"KOWNIP_SERVER_LOG_LEVEL":null}"#,
    )
    .await;
    let items = config_items(response).await;
    let got = find_setting(&items, "KOWNIP_TRANSCODE_MAX_CONVERSIONS").unwrap();
    assert_eq!(got["value"], json!(4));
    assert_eq!(got["source"], json!("file"));
    assert_eq!(store.values()["KOWNIP_TRANSCODE_MAX_CONVERSIONS"], "4");
    assert_eq!(
        applier.applied()["KOWNIP_TRANSCODE_MAX_CONVERSIONS"],
        SettingValue::Integer(4)
    );
}

/// Security: on a session that did not sign in recently, every guarded setting
/// is refused under both its names, a reset too, and the others are not.
#[tokio::test]
async fn guarded_settings_need_a_recent_sign_in() {
    let mut refused = 0;
    for s in list(test_config()).all() {
        for name in [&s.key, &s.name] {
            for value in ["null", "\"x\""] {
                let (handler, store, applier) = new_test_handler();
                let response = patch_config(&handler, &format!(r#"{{"{name}":{value}}}"#)).await;
                let forbidden = response.status() == StatusCode::FORBIDDEN;
                assert_eq!(forbidden, s.recent_sign_in, "{name}: {value}");
                if forbidden {
                    refused += 1;
                    let body = body_json(response).await;
                    assert_eq!(body["error"]["code"], json!("recent_sign_in_required"));
                    assert_eq!(store.applied(), 0, "{name}");
                    assert!(applier.calls().is_empty(), "{name}");
                }
            }
        }
    }
    assert_eq!(refused, 11 * 4);
}

#[tokio::test]
async fn patch_config_rejects_invalid_json() {
    let (handler, _, _) = new_test_handler();
    let response = patch_config(&handler, r#"{"KOWNIP_TRANSCODE_MAX_CONVERSIONS":"#).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn list_reports_a_store_failure_as_internal() {
    let store = Arc::new(FakeStore::new(None));
    store.fail_all();
    let svc = Arc::new(Service::new(
        list(test_config()),
        Arc::clone(&store) as Arc<dyn Stored>,
        None,
        Options::default(),
    ));
    let handler = Arc::new(Handler::new(svc));
    let response = get_config(&handler).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

// --- writable secrets -------------------------------------------------

const SECRET: &str = "tmdb-secret-0123456789abcdef";

#[tokio::test]
async fn a_patched_secret_is_stored_and_never_returned() {
    let (handler, store, _) = new_test_handler();
    let response = patch_config(
        &handler,
        &format!(r#"{{"KOWNIP_METADATA_TMDB_API_KEY":"  {SECRET}  "}}"#),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(!text.contains(SECRET), "the patch response carries the key");
    let items: Value = serde_json::from_str(&text).unwrap();
    let item = find_setting(
        items["items"].as_array().unwrap(),
        "KOWNIP_METADATA_TMDB_API_KEY",
    )
    .unwrap();
    assert_eq!(item["set"], json!(true));
    assert_eq!(item["source"], json!("stored"));
    assert!(item.get("value").is_none());
    assert_eq!(
        store.values()["KOWNIP_METADATA_TMDB_API_KEY"],
        SECRET,
        "trimmed"
    );

    let response = get_config(&handler).await;
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    assert!(
        !String::from_utf8(bytes.to_vec()).unwrap().contains(SECRET),
        "the list carries the key"
    );
}

#[test]
fn a_stored_secret_reaches_the_startup_config() {
    let stored: HashMap<String, String> = [
        (
            "KOWNIP_METADATA_TMDB_API_KEY".to_string(),
            SECRET.to_string(),
        ),
        (
            "KOWNIP_METADATA_TVDB_API_KEY".to_string(),
            "tvdb-key".to_string(),
        ),
    ]
    .into();
    let cfg = moss_config::apply_stored(&Config::default(), &stored).unwrap();
    assert_eq!(cfg.tmdb_api_key.reveal(), SECRET);
    assert_eq!(cfg.tvdb_api_key.reveal(), "tvdb-key");
}

#[tokio::test]
async fn the_metrics_token_is_a_write_only_secret() {
    let store = Arc::new(FakeStore::new(None));
    let applier = Arc::new(FakeApplier::default());
    let svc = service(
        test_config(),
        store,
        Arc::clone(&applier),
        Options::default(),
    );

    let resolved = svc
        .patch(
            "root",
            patch(&[("KOWNIP_METRICS_TOKEN", json!("scrape-token"))]),
        )
        .await
        .unwrap();
    let row = resolved
        .iter()
        .find(|r| r.key() == "KOWNIP_METRICS_TOKEN")
        .expect("metrics token row");
    assert!(row.set);
    assert_eq!(row.value.text(), "");
    svc.patch("root", patch(&[("KOWNIP_METRICS_TOKEN", Value::Null)]))
        .await
        .unwrap();
    assert_eq!(
        *applier.secrets.lock().unwrap(),
        [
            (
                "KOWNIP_METRICS_TOKEN".to_string(),
                "scrape-token".to_string()
            ),
            ("KOWNIP_METRICS_TOKEN".to_string(), String::new()),
        ]
    );
}

// --- KOWNIP_MEDIA_DIR ---------------------------------------------------
