//! Each built-in Usenet client is a downloader of its own: an on-demand file
//! reads through its own client's downloader, and through another on-demand
//! client once its own is gone; the jobs kept per provider account before
//! move to the client of their grab.

use std::sync::Arc;

use tokio::io::AsyncReadExt as _;

use super::*;
use crate::clients::model::Mode;
use crate::grab::{state as grab_state, GrabRecord, GrabStore};
use crate::streams::EngineOpener;
use crate::testing::{account, keep_layout, passwords, usenet_client};
use moss_download::engine_usenet::StoredLayout;
use moss_download::usenet_testkit::{plain_layout, post, Article, LoopbackServer, ARTICLE};
use moss_platform::db::dbtest;
use moss_release::Protocol;
use moss_vodengine::storage::stream::{OnDemand, Opener as _};

/// A file of `articles` articles posted under `prefix`: its bytes, its
/// articles and its post list.
fn posted(prefix: &str, articles: usize) -> (Vec<u8>, Vec<Article>, StoredLayout) {
    let data: Vec<u8> = (0..(articles * ARTICLE) as u32)
        .map(|i| (i.wrapping_mul(31) % 251) as u8)
        .collect();
    let posted = post(prefix, "a.mkv", &data, ARTICLE);
    let layout = StoredLayout::from_json(&plain_layout(&posted, data.len(), ARTICLE)).unwrap();
    (data, posted, layout)
}

/// Adds on-demand Usenet client `id` with `priority` and one account
/// (`account_id`) on `nntp`.
async fn on_demand_client(
    store: &ClientStore,
    id: &str,
    priority: u8,
    account_id: &str,
    nntp: &LoopbackServer,
) {
    let settings = ClientSettings {
        name: format!("Usenet {id}"),
        priority,
        ..usenet_client(
            id,
            Mode::OnDemand,
            vec![account(account_id, "127.0.0.1", nntp.addr().port(), 2)],
        )
    };
    store
        .create_client(id, &settings, &passwords(&[]), Timestamp::now())
        .await
        .unwrap();
}

/// Reads `stream` whole through `opener`, as vod does.
async fn read(opener: &Arc<EngineOpener>, stream: &OnDemand) -> Vec<u8> {
    let (opener, stream) = (Arc::clone(opener), stream.clone());
    let (mut reader, _handle) = tokio::task::spawn_blocking(move || opener.open(&stream))
        .await
        .unwrap()
        .unwrap();
    let mut got = Vec::new();
    reader.read_to_end(&mut got).await.unwrap();
    got
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_on_demand_file_streams_through_its_own_clients_downloader_and_through_another_once_its_own_is_deleted(
) {
    let folder = tempfile::tempdir().unwrap();
    let usenet = Arc::new(UsenetRuntimes::new(folder.path().to_path_buf()));
    let (data_1, articles_1, layout_1) = posted("own1", 4);
    let (data_2, articles_2, layout_2) = posted("own2", 4);
    let both: Vec<Article> = articles_1.iter().chain(&articles_2).cloned().collect();
    let first = LoopbackServer::start(both.clone()).await.unwrap();
    let own = LoopbackServer::start(both).await.unwrap();

    let db = dbtest::open_test_db().await;
    let store = ClientStore::new(db.db().clone());
    // "first" comes first by priority; the files are "own"'s.
    on_demand_client(&store, "first", 1, "a-first", &first).await;
    on_demand_client(&store, "own", 2, "a-own", &own).await;
    sync(db.db(), &usenet).await.unwrap();
    let file_1 = keep_layout(
        db.db(),
        &usenet,
        "file-1",
        &layout_1,
        "a.mkv",
        None,
        Some("own"),
    )
    .await;
    let file_2 = keep_layout(
        db.db(),
        &usenet,
        "file-2",
        &layout_2,
        "a.mkv",
        None,
        Some("own"),
    )
    .await;

    let (runtime, client) = for_stream(db.db(), &usenet, Some("own")).await.unwrap();
    assert_eq!((runtime.id(), client.id.as_str()), ("own", "own"));
    let opener = Arc::new(
        EngineOpener::new(tokio::runtime::Handle::current(), Arc::clone(&usenet))
            .with_clients(store.clone()),
    );
    assert!(read(&opener, &file_1).await == data_1);
    assert!(own.body_commands() > 0);
    assert_eq!(first.body_commands(), 0, "the other client read nothing");

    // Its own client is deleted: the other on-demand client serves it.
    store.delete_client("own").await.unwrap();
    sync(db.db(), &usenet).await.unwrap();
    assert!(usenet.get("own").await.is_none());
    let (runtime, client) = for_stream(db.db(), &usenet, Some("own")).await.unwrap();
    assert_eq!((runtime.id(), client.id.as_str()), ("first", "first"));
    let read_by_own = own.body_commands();
    assert!(read(&opener, &file_2).await == data_2);
    assert!(first.body_commands() > 0);
    assert_eq!(own.body_commands(), read_by_own);
}

#[tokio::test]
async fn a_file_with_no_on_demand_client_left_has_no_downloader() {
    let folder = tempfile::tempdir().unwrap();
    let usenet = UsenetRuntimes::new(folder.path().to_path_buf());
    let db = dbtest::open_test_db().await;
    let store = ClientStore::new(db.db().clone());
    // A download-mode client does not serve stream files.
    store
        .create_client(
            "dl",
            &usenet_client(
                "Download",
                Mode::Download,
                vec![account("a-dl", "127.0.0.1", 119, 2)],
            ),
            &passwords(&[]),
            Timestamp::now(),
        )
        .await
        .unwrap();
    let found = for_stream(db.db(), &usenet, Some("dl")).await;
    assert!(
        matches!(found, Err(Unserved::NoDownloader)),
        "{:?}",
        found.map(|(_, c)| c.id)
    );
}

/// A saved job file under `.jobs/<dir>/<job>.json`.
fn write_job(folder: &std::path::Path, dir: &str, job: &str) {
    let dir = folder.join(".jobs").join(dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{job}.json")),
        format!("{{\"id\":\"{job}\"}}"),
    )
    .unwrap();
}

/// Every saved job file, as `<dir>/<file>` with its content, sorted.
fn jobs(folder: &std::path::Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for dir in std::fs::read_dir(folder.join(".jobs")).unwrap() {
        let dir = dir.unwrap();
        for file in std::fs::read_dir(dir.path()).unwrap() {
            let file = file.unwrap();
            out.push((
                format!(
                    "{}/{}",
                    dir.file_name().to_str().unwrap(),
                    file.file_name().to_str().unwrap()
                ),
                std::fs::read_to_string(file.path()).unwrap(),
            ));
        }
    }
    out.sort();
    out
}

fn grab(id: &str, client: &str, job: &str) -> GrabRecord {
    let now = Timestamp::now();
    GrabRecord {
        title_check: None,
        custom_formats: Vec::new(),
        languages: Vec::new(),
        id: id.into(),
        client_id: Some(client.into()),
        client_name: client.into(),
        client_item_id: job.into(),
        protocol: Protocol::Usenet,
        indexer_id: None,
        release_title: "Release".into(),
        guid: id.into(),
        info_hash: None,
        info_url: None,
        size: None,
        quality: None,
        target: None,
        state: grab_state::DOWNLOADING.into(),
        message: None,
        created_at: now,
        updated_at: now,
        request_id: None,
        category: None,
    }
}

#[tokio::test]
async fn moving_legacy_files_moves_each_saved_job_to_the_client_of_its_grab_once() {
    let folder = tempfile::tempdir().unwrap();
    let usenet = UsenetRuntimes::new(folder.path().to_path_buf());
    let db = dbtest::open_test_db().await;
    let store = ClientStore::new(db.db().clone());
    // Two download clients with an account on the same provider; "first"
    // comes first by priority.
    for (id, priority, account_id) in [("first", 1, "a1"), ("second", 2, "a2")] {
        let mut provider = account(account_id, "news.example", 563, 8);
        provider.username = "user".into();
        let settings = ClientSettings {
            name: id.into(),
            priority,
            ..usenet_client(id, Mode::Download, vec![provider])
        };
        store
            .create_client(id, &settings, &passwords(&[]), Timestamp::now())
            .await
            .unwrap();
    }
    // The jobs as the shared engine kept them, by provider account.
    let old = engine_usenet::safe("news.example:563:user");
    write_job(folder.path(), &old, "job-of-second");
    write_job(folder.path(), &old, "job-without-grab");
    GrabStore::new(db.db().clone())
        .insert(&grab("g1", "second", "job-of-second"))
        .await
        .unwrap();

    move_legacy_files(db.db(), &usenet).await.unwrap();
    let moved = vec![
        (
            "first/job-without-grab.json".to_string(),
            "{\"id\":\"job-without-grab\"}".to_string(),
        ),
        (
            "second/job-of-second.json".to_string(),
            "{\"id\":\"job-of-second\"}".to_string(),
        ),
    ];
    assert_eq!(jobs(folder.path()), moved);
    assert!(!folder.path().join(".jobs").join(&old).exists());

    // Again: nothing left to move, nothing moves.
    move_legacy_files(db.db(), &usenet).await.unwrap();
    assert_eq!(jobs(folder.path()), moved);
}
