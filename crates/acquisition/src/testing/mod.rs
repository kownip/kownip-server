//! Test fixtures for the tests in the crates above (moss's admin route
//! tests). Built for this crate's own tests and with the `testing` feature.

pub mod client_dependents;
pub mod usenet_health;

use crate::clients::model::{Account, AccountPasswords, ClientSettings, Mode};
use moss_download::engine_usenet::{LayoutHeader, StoredLayout, UsenetRuntimes};
use moss_platform::db::Db;
use moss_platform::secrets::Secret;
use moss_vodengine::storage::stream::OnDemand;

/// `len` bytes that start as a Matroska file written as a live stream (it
/// states no length), so the import takes them for a whole video.
pub fn video_bytes(len: usize) -> Vec<u8> {
    let mut out = vec![0x1a, 0x45, 0xdf, 0xa3, 0x80, 0x18, 0x53, 0x80, 0x67, 0xff];
    out.resize(len.max(out.len()), 7);
    out
}

/// Account `id` of a built-in Usenet client on `host:port` without TLS, user
/// name or password, opening `connections`; enabled and primary.
pub fn account(id: &str, host: &str, port: u16, connections: u32) -> Account {
    Account {
        id: id.to_string(),
        name: format!("Account {id}"),
        host: host.to_string(),
        port,
        use_tls: false,
        username: String::new(),
        connections,
        idle_connections: None,
        priority: 0,
        enabled: true,
    }
}

/// A built-in Usenet client `name` in `mode` over `accounts`, with the
/// defaults a client made through the API gets.
pub fn usenet_client(name: &str, mode: Mode, accounts: Vec<Account>) -> ClientSettings {
    let on_demand = mode == Mode::OnDemand;
    ClientSettings {
        name: name.to_string(),
        kind: "usenet".into(),
        host: String::new(),
        port: 0,
        use_tls: false,
        url_base: String::new(),
        username: String::new(),
        category: "kownip".into(),
        priority: 1,
        enabled: true,
        remove_completed: true,
        remove_failed: true,
        watch_folder: String::new(),
        completed_folder: String::new(),
        mode: Some(mode),
        accounts,
        seed_ratio: None,
        seed_minutes: None,
        speed_limit_bytes_per_second: None,
        active_jobs: None,
        verify: Some(moss_download::Verify::default()),
        repair: on_demand.then(moss_download::Repair::default),
        on_unhealthy: on_demand.then(moss_download::OnUnhealthy::default),
        paused: false,
        resume_at: None,
        on_import_failure: None,
        redownload_failed: None,
        tags: Vec::new(),
        path_mappings: Vec::new(),
    }
}

/// The secret of a built-in Usenet client whose accounts have `passwords`
/// (account id, password).
pub fn passwords(passwords: &[(&str, &str)]) -> Secret {
    let mut map = AccountPasswords::default();
    for (id, password) in passwords {
        map.set(id, password);
    }
    map.to_secret()
}

/// Makes catalog file `file_id` an on-demand Usenet file over `layout` (named
/// `name` in its post, of engine job `job`, served by client `client`), as an
/// import and its scan do: keeps the post list in `usenet` and records the
/// `stream_sources` row.
pub async fn usenet_stream(
    db: &Db,
    usenet: &UsenetRuntimes,
    file_id: &str,
    layout: &StoredLayout,
    name: &str,
    job: Option<&str>,
    client: Option<&str>,
) -> OnDemand {
    let stream = keep_layout(db, usenet, file_id, layout, name, job, client).await;
    moss_vodengine::storage::stream_sources::record(db, file_id, &stream, 1)
        .await
        .expect("record the stream");
    stream
}

/// Keeps `layout` in `usenet` as the post list of file `file_id`, as an import
/// does, without a catalog row; returns the file's stream, served by client
/// `client`.
pub async fn keep_layout(
    db: &Db,
    usenet: &UsenetRuntimes,
    file_id: &str,
    layout: &StoredLayout,
    name: &str,
    job: Option<&str>,
    client: Option<&str>,
) -> OnDemand {
    let header = LayoutHeader {
        database: crate::database_id::get(db).await.expect("database id"),
        file_id: file_id.to_string(),
        library_id: String::new(),
        library_root: String::new(),
        rel_path: String::new(),
        name: name.to_string(),
        size: layout.size(),
        job: job.map(str::to_string),
        layout_key: layout.key().to_string(),
        target: None,
    };
    usenet
        .store_layout(&header, layout)
        .expect("keep the post list");
    OnDemand::Usenet {
        file_id: file_id.to_string(),
        layout_key: layout.key().to_string(),
        size: layout.size(),
        name: name.to_string(),
        job: job.map(str::to_string),
        client: client.map(str::to_string),
    }
}
