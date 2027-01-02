//! The dependents of a download client. The
//! admin routes over them (the `dependents` rules of a delete and a change,
//! the redownload job, syncing the downloaders and stopping unused engines)
//! are tested in moss-admin (`acquisition/client_dependents_tests.rs`).

use super::grab::{state as grab_state, GrabRecord, GrabStore};
use super::stream_sources::{self, Dependents, Source};
use crate::testing::client_dependents::*;
use moss_catalog::{OWNER_EPISODE, OWNER_MOVIE};
use moss_platform::timestamp::Timestamp;
use moss_release::Protocol;

#[tokio::test]
async fn deleting_one_of_two_usenet_clients_with_different_providers_counts_zero() {
    let env = env().await;
    let a = settings("A", "usenet", "news.example", "ua");
    let b = settings("B", "usenet", "other.example", "ub");
    let clients = vec![env.client("a", &a).await, env.client("b", &b).await];
    env.file(OWNER_MOVIE, "m1", "m1-1", Some(usenet_stream("1.mkv")))
        .await;
    env.file(OWNER_EPISODE, "e1", "e1", Some(usenet_stream("2.mkv")))
        .await;
    GrabStore::new(env.db.db().clone())
        .insert(&grab("g1", "a", Protocol::Usenet, grab_state::DOWNLOADING))
        .await
        .unwrap();

    // Even with different providers and an open grab on A, B keeps the Usenet source alive.
    let gone = stream_sources::gone_on_delete(&clients, "a");
    assert_eq!(gone, None);
    let counts = stream_sources::dependents(env.db.db(), "a", gone.as_ref())
        .await
        .unwrap();
    assert_eq!(counts, Dependents::default());
}

#[tokio::test]
async fn deleting_the_last_usenet_client_counts_every_usenet_file() {
    let env = env().await;
    let b = settings("B", "usenet", "other.example", "ub");
    let mut disabled = settings("C", "usenet", "disabled.example", "uc");
    disabled.enabled = false;
    let sab = settings("S", "sabnzbd", "sab.lan", "");
    let clients = vec![
        env.client("b", &b).await,
        env.client("c", &disabled).await,
        env.client("s", &sab).await,
    ];
    env.file(OWNER_MOVIE, "m1", "m1-1", Some(usenet_stream("1.mkv")))
        .await;
    env.file(OWNER_MOVIE, "m1", "m1-2", Some(usenet_stream("2.mkv")))
        .await;
    env.file(OWNER_EPISODE, "e1", "e1", Some(usenet_stream("3.mkv")))
        .await;
    env.file(OWNER_EPISODE, "e2", "e2", Some(usenet_stream("4.mkv")))
        .await;
    env.file(OWNER_MOVIE, "m2", "m2", Some(usenet_stream("5.mkv")))
        .await;
    // Torrent files do not count toward Usenet dependents.
    env.file(OWNER_MOVIE, "m3", "m3", Some(torrent_stream("6.mkv")))
        .await;
    GrabStore::new(env.db.db().clone())
        .insert(&grab("g1", "b", Protocol::Usenet, grab_state::DOWNLOADING))
        .await
        .unwrap();
    GrabStore::new(env.db.db().clone())
        .insert(&grab("g2", "b", Protocol::Usenet, grab_state::IMPORTED))
        .await
        .unwrap();

    // Deleting the disabled Usenet client C or non-built-in client S takes nothing.
    assert_eq!(stream_sources::gone_on_delete(&clients, "c"), None);
    assert_eq!(stream_sources::gone_on_delete(&clients, "s"), None);
    assert_eq!(
        stream_sources::dependents(env.db.db(), "s", None)
            .await
            .unwrap(),
        Dependents::default()
    );

    // Deleting B (the sole enabled Usenet client) removes the Usenet source even though C exists.
    let gone = stream_sources::gone_on_delete(&clients, "b");
    assert_eq!(gone, Some(Source::Usenet));
    let counts = stream_sources::dependents(env.db.db(), "b", gone.as_ref())
        .await
        .unwrap();
    assert_eq!(
        counts,
        Dependents {
            files: 5,
            episodes: 2,
            movies: 2,
            open_grabs: 1,
        }
    );
}

#[tokio::test]
async fn changing_the_only_usenet_client_provider_counts_zero_and_kind_or_disable_counts_all() {
    let env = env().await;
    let a = settings("A", "usenet", "news.example", "ua");
    let clients = vec![env.client("a", &a).await];
    env.file(OWNER_MOVIE, "m1", "m1-1", Some(usenet_stream("1.mkv")))
        .await;
    GrabStore::new(env.db.db().clone())
        .insert(&grab("g1", "a", Protocol::Usenet, grab_state::DOWNLOADING))
        .await
        .unwrap();

    // Changing the account (host, port, username, tls, connections) keeps the Usenet source.
    let mut moved = clients[0].clone();
    let account = &mut moved.settings.accounts[0];
    account.host = "other.example".into();
    account.port = 119;
    account.username = "ub".into();
    account.use_tls = true;
    account.connections = 20;
    let gone = stream_sources::gone_on_update(&clients, "a", &moved);
    assert_eq!(gone, None);
    assert_eq!(
        stream_sources::dependents(env.db.db(), "a", gone.as_ref())
            .await
            .unwrap(),
        Dependents::default()
    );

    // Changing kind away from `usenet` removes the Usenet source.
    let mut other_kind = clients[0].clone();
    other_kind.settings.kind = "sabnzbd".into();
    let gone = stream_sources::gone_on_update(&clients, "a", &other_kind);
    assert_eq!(gone, Some(Source::Usenet));
    assert_eq!(
        stream_sources::dependents(env.db.db(), "a", gone.as_ref())
            .await
            .unwrap(),
        Dependents {
            files: 1,
            episodes: 0,
            movies: 1,
            open_grabs: 1,
        }
    );

    // Disabling the sole enabled Usenet client removes the Usenet source.
    let mut disabled = clients[0].clone();
    disabled.settings.enabled = false;
    assert_eq!(
        stream_sources::gone_on_update(&clients, "a", &disabled),
        Some(Source::Usenet)
    );

    // So does switching off its only account: a client with no enabled
    // account serves nothing.
    let mut no_account = clients[0].clone();
    no_account.settings.accounts[0].enabled = false;
    assert_eq!(
        stream_sources::gone_on_update(&clients, "a", &no_account),
        Some(Source::Usenet)
    );
}

#[tokio::test]
async fn torrent_client_dependents_rule_stays_unchanged() {
    let env = env().await;
    let t1 = settings("T1", "torrent", "", "");
    let mut t2 = settings("T2", "torrent", "", "");
    t2.enabled = false;
    let both = vec![env.client("t1", &t1).await, env.client("t2", &t2).await];
    let only_t1 = vec![both[0].clone()];
    env.file(OWNER_MOVIE, "m1", "m1-t1", Some(torrent_stream("1.mkv")))
        .await;
    env.file(OWNER_EPISODE, "e1", "e1-t1", Some(torrent_stream("2.mkv")))
        .await;
    env.file(OWNER_MOVIE, "m2", "m2-u1", Some(usenet_stream("3.mkv")))
        .await;
    GrabStore::new(env.db.db().clone())
        .insert(&grab(
            "g1",
            "t1",
            Protocol::Torrent,
            grab_state::DOWNLOADING,
        ))
        .await
        .unwrap();

    // Another built-in torrent client keeps the torrent source (regardless of enabled).
    assert_eq!(stream_sources::gone_on_delete(&both, "t1"), None);

    // Deleting the sole built-in torrent client counts only live torrent files and open grabs.
    let gone = stream_sources::gone_on_delete(&only_t1, "t1");
    assert_eq!(gone, Some(Source::Torrent));
    assert_eq!(
        stream_sources::dependents(env.db.db(), "t1", gone.as_ref())
            .await
            .unwrap(),
        Dependents {
            files: 2,
            episodes: 1,
            movies: 1,
            open_grabs: 1,
        }
    );

    // Changing kind away from `torrent` takes the torrent source; disabling does not.
    let mut qbit = only_t1[0].clone();
    qbit.settings.kind = "qbittorrent".into();
    assert_eq!(
        stream_sources::gone_on_update(&only_t1, "t1", &qbit),
        Some(Source::Torrent)
    );
    let mut disabled = only_t1[0].clone();
    disabled.settings.enabled = false;
    assert_eq!(
        stream_sources::gone_on_update(&only_t1, "t1", &disabled),
        None
    );
}

fn grab(id: &str, client: &str, protocol: Protocol, state: &str) -> GrabRecord {
    GrabRecord {
        title_check: None,
        custom_formats: Vec::new(),
        languages: Vec::new(),
        id: id.into(),
        client_id: Some(client.into()),
        client_name: "A".into(),
        client_item_id: id.into(),
        protocol,
        indexer_id: None,
        release_title: "Release".into(),
        guid: id.into(),
        info_hash: None,
        info_url: None,
        size: None,
        quality: None,
        target: None,
        state: state.into(),
        message: None,
        created_at: Timestamp(NOW),
        updated_at: Timestamp(NOW),
        request_id: None,
        category: None,
    }
}
