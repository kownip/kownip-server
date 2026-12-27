//! When acquisition runs: off by default, kept on for an install that used it
//! before there was a switch, and only what it adds is missing when off.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use moss_acquisition::clients::model::{ClientSettings, IndexerSettings};
use moss_acquisition::clients::store::Store as ClientStore;
use moss_admin::settings::service::SERVER;
use moss_platform::config::Source;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use serde_json::json;
use serde_json::value::RawValue;

use super::acquisition::ENABLED;
use super::tests::{fake_engine, test_config};
use super::{App, Deps};

/// One data directory, started again and again.
struct Install(tempfile::TempDir);

impl Install {
    fn new() -> Install {
        Install(tempfile::tempdir().expect("temp dir"))
    }

    /// Starts the app. `choice` is what the environment says.
    async fn start(&self, choice: Option<bool>) -> Arc<App> {
        let mut cfg = test_config(self.0.path());
        cfg.acquisition_enabled = choice;
        let deps = Deps {
            engine: Some(fake_engine()),
            ..Deps::default()
        };
        App::new(cfg, deps)
            .await
            .unwrap_or_else(|e| panic!("app: {e}"))
    }

    /// An install of an older kownip, with no switch and this in its database.
    async fn with(add: impl AsyncFnOnce(ClientStore)) -> Install {
        let install = Install::new();
        let app = install.start(Some(true)).await;
        add(ClientStore::new(app.db.clone())).await;
        app.close().await.expect("close");
        install
    }

    /// Whether acquisition runs when the app starts with `choice`.
    async fn runs(&self, choice: Option<bool>) -> bool {
        let app = self.start(choice).await;
        let on = app.acquisition.is_some();
        app.close().await.expect("close");
        on
    }

    fn settings_file(&self) -> String {
        std::fs::read_to_string(self.0.path().join("settings.toml")).unwrap_or_default()
    }
}

async fn add_client(store: ClientStore) {
    let settings: ClientSettings = serde_json::from_value(json!({
        "name": "SAB", "kind": "sabnzbd", "host": "127.0.0.1", "port": 1, "use_tls": false,
        "url_base": "", "username": "", "category": "kownip", "priority": 1, "enabled": true,
        "remove_completed": true, "remove_failed": true,
    }))
    .expect("client");
    store
        .create_client("c1", &settings, &Secret::new("key"), Timestamp::now())
        .await
        .expect("create client");
}

async fn add_indexer(store: ClientStore) {
    let settings: IndexerSettings = serde_json::from_value(json!({
        "name": "Feed", "kind": "newznab", "base_url": "http://127.0.0.1:1", "api_path": "/api",
        "categories": [], "extra_query": "", "priority": 1, "enable_automatic_search": true,
        "enable_interactive_search": true, "minimum_seeders": 1,
    }))
    .expect("indexer");
    store
        .create_indexer("i1", &settings, &Secret::new("key"), None, Timestamp::now())
        .await
        .expect("create indexer");
}

/// The setting as the settings API has it: its value, where that comes from
/// and whether it waits for a restart.
async fn setting(app: &App) -> (String, Source, bool) {
    let all = app.settings.get().await.expect("settings");
    let it = all.iter().find(|r| r.key() == ENABLED).expect("setting");
    (it.value.text().to_string(), it.source, it.restart_required)
}

async fn set(app: &App, key: &str, value: &str) {
    let value = RawValue::from_string(json!(value).to_string()).expect("raw");
    app.settings
        .patch(SERVER, BTreeMap::from([(key.to_string(), value)]))
        .await
        .unwrap_or_else(|e| panic!("patch {key}: {e}"));
}

#[tokio::test]
async fn a_new_install_is_off_and_the_environment_turns_it_on() {
    let install = Install::new();
    assert!(!install.runs(None).await);
    assert!(!install.runs(None).await, "and stays off");
    assert!(!install.runs(Some(false)).await);
    assert!(install.runs(Some(true)).await);
    assert_eq!(install.settings_file(), "", "no choice was stored");
}

#[tokio::test]
async fn an_upgrade_keeps_acquisition_for_an_install_that_uses_it() {
    for install in [
        Install::with(add_client).await,
        Install::with(add_indexer).await,
    ] {
        let app = install.start(None).await;
        assert!(app.acquisition.is_some());
        assert_eq!(setting(&app).await, ("true".into(), Source::File, false));
        let file = install.settings_file();
        assert!(file.contains("[acquisition]\nenabled = \"true\""), "{file}");

        // Off in the settings is a choice, and the next start keeps it.
        set(&app, ENABLED, "false").await;
        assert_eq!(setting(&app).await, ("false".into(), Source::File, true));
        app.close().await.expect("close");
        let app = install.start(None).await;
        assert!(app.acquisition.is_none());
        assert_eq!(setting(&app).await, ("false".into(), Source::File, false));
        let kept = ClientStore::new(app.db.clone());
        assert!(kept.in_use().await.expect("read"), "nothing is deleted");
        app.close().await.expect("close");
    }
}

#[tokio::test]
async fn an_upgrade_respects_an_explicit_off() {
    let install = Install::with(add_client).await;
    assert!(!install.runs(Some(false)).await);
    assert_eq!(install.settings_file(), "");
}

/// The server starts for an admin to fix the row, as it did before the switch.
#[tokio::test]
async fn an_upgrade_counts_a_client_that_does_not_read() {
    let install = Install::with(async |store: ClientStore| {
        add_client(store.clone()).await;
        store
            .db()
            .execute("UPDATE download_clients SET body = '{}'")
            .await
            .expect("break the row");
    })
    .await;
    assert!(install.runs(None).await);
}

/// A lane without a kind of work would have no name on the Activity page.
#[tokio::test]
async fn every_registered_lane_has_a_kind_of_work() {
    let install = Install::new();
    let app = install.start(Some(true)).await;
    assert_eq!(
        app.tasks.unnamed_lanes(),
        Vec::<String>::new(),
        "add the lanes to LANE_WORK in crates/jobs/src/tasks/lanes.rs"
    );
    app.close().await.expect("close");
}

/// Off, the timers are the ones of a media server and no acquisition job can
/// start.
#[tokio::test]
async fn off_starts_no_acquisition_timers_or_jobs() {
    use moss_acquisition::requests::{JOB_KIND, KIND_RUN};
    use moss_jobs::tasks::{JobSpec, NewTask, Priority};

    let install = Install::new();
    let ids = |app: &App| -> BTreeSet<String> {
        app.schedules.snapshot().into_iter().map(|s| s.id).collect()
    };
    let app = install.start(Some(true)).await;
    let on = ids(&app);
    assert_eq!(
        app.export_strm.settings().files,
        moss_files::jobs::strm::Files::OnDemand
    );
    app.close().await.expect("close");
    let app = install.start(None).await;
    let off = ids(&app);
    let gone: Vec<&str> = on.difference(&off).map(String::as_str).collect();
    assert_eq!(
        gone,
        [
            "downloads.held",
            "downloads.refresh",
            "requests.sweep",
            "usenet.health",
            "usenet.layouts",
            "wanted.cutoff",
            "wanted.missing",
            "wanted.rss",
        ]
    );
    assert!(off.is_subset(&on), "{off:?}");

    let spec = JobSpec {
        kind: JOB_KIND.to_string(),
        key: "r1".to_string(),
        subject: None,
        priority: Priority::Requested,
        created_by: String::new(),
        params: None,
    };
    let started = app
        .tasks
        .start_job(&spec, vec![NewTask::new(KIND_RUN, "r1")])
        .await;
    assert!(started.is_err(), "a request search started");

    // No file is on demand, so the .strm export holds all of them, whatever
    // its setting says.
    let files = || app.export_strm.settings().files;
    assert_eq!(files(), moss_files::jobs::strm::Files::All);
    set(&app, "KOWNIP_EXPORT_STRM_FILES", "on_demand").await;
    assert_eq!(files(), moss_files::jobs::strm::Files::All);

    // Its other setting is saved for when it is on.
    set(&app, "KOWNIP_ACQUISITION_REQUIRE_APPROVAL", "false").await;
    app.close().await.expect("close");
}
