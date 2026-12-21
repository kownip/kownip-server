//! Writes that change part of a stored client keep what a save wrote beside them.

use moss_platform::db::dbtest;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;

use super::downloader::Pause;
use super::model::{AccountPasswords, ClientSettings, Mode};
use super::store::Store;
use crate::testing::{account, usenet_client};

/// Client "u1" on account `id`, and the secret holding that account's password.
fn saved(id: &str) -> (ClientSettings, Secret) {
    let settings = usenet_client(
        "Usenet",
        Mode::Download,
        vec![account(id, "news.example", 563, 8)],
    );
    let mut passwords = AccountPasswords::default();
    passwords.set(id, &format!("password-{id}"));
    (settings, passwords.to_secret())
}

/// A pause written while a save lands must not put back the body the pause
/// read: the saved accounts stay, and each has the password the save sealed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pause_written_beside_a_save_keeps_the_saved_accounts_and_their_passwords() {
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let (settings, secret) = saved("a0");
    store
        .create_client("u1", &settings, &secret, Timestamp::now())
        .await
        .unwrap();

    for round in 1..=40 {
        let id = format!("a{round}");
        let (settings, secret) = saved(&id);
        let pause = if round % 2 == 0 {
            Pause::Held
        } else {
            Pause::Running
        };
        let pausing = {
            let store = store.clone();
            tokio::spawn(async move { store.set_pause("u1", pause).await })
        };
        let saving = {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .update_client("u1", &settings, Some(&secret), Timestamp::now())
                    .await
            })
        };
        pausing.await.unwrap().unwrap();
        saving.await.unwrap().unwrap();

        let stored = store.get_client("u1").await.unwrap();
        let ids: Vec<_> = stored
            .settings
            .accounts
            .iter()
            .map(|a| a.id.clone())
            .collect();
        assert_eq!(
            ids,
            std::slice::from_ref(&id),
            "round {round}: the saved accounts stay"
        );
        let servers = stored.settings.servers(&stored.secret);
        assert_eq!(
            servers[0].password,
            format!("password-{id}"),
            "round {round}: the account keeps its password"
        );
    }
}

/// A timed pause that ran out is cleared on the body as it is when written,
/// not on the one read before a save.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settling_a_pause_beside_a_save_keeps_the_saved_accounts() {
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let (settings, secret) = saved("a0");
    store
        .create_client("u1", &settings, &secret, Timestamp::now())
        .await
        .unwrap();

    for round in 1..=200 {
        store
            .set_pause("u1", Pause::Until(Timestamp(Timestamp::now().0 - 1)))
            .await
            .unwrap();
        let id = format!("a{round}");
        let (settings, secret) = saved(&id);
        let settling = {
            let store = store.clone();
            tokio::spawn(async move { store.settle_pause("u1", Timestamp::now()).await })
        };
        let saving = {
            let store = store.clone();
            tokio::spawn(async move {
                store
                    .update_client("u1", &settings, Some(&secret), Timestamp::now())
                    .await
            })
        };
        settling.await.unwrap().unwrap();
        saving.await.unwrap().unwrap();

        let stored = store.get_client("u1").await.unwrap();
        let ids: Vec<_> = stored
            .settings
            .accounts
            .iter()
            .map(|a| a.id.clone())
            .collect();
        assert_eq!(ids, [id], "round {round}: the saved accounts stay");
    }
}

/// A save made from a read before a pause (as a settings PUT reads the client,
/// then writes it) keeps the pause: only the pause routes write it.
#[tokio::test]
async fn a_pause_written_between_a_saves_read_and_its_write_survives() {
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let (settings, secret) = saved("a0");
    store
        .create_client("u1", &settings, &secret, Timestamp::now())
        .await
        .unwrap();

    let read = store.get_client("u1").await.unwrap();
    store.set_pause("u1", Pause::Held).await.unwrap();
    let mut edited = read.settings.clone();
    edited.category = "films".into();
    let stored = store
        .update_client("u1", &edited, None, Timestamp::now())
        .await
        .unwrap();

    assert!(stored.settings.paused, "the pause survives the save");
    assert_eq!(stored.settings.category, "films", "the save is written");

    let until = Timestamp(Timestamp::now().0 + 3_600);
    store.set_pause("u1", Pause::Until(until)).await.unwrap();
    let stored = store
        .update_client("u1", &read.settings, None, Timestamp::now())
        .await
        .unwrap();
    assert!(stored.settings.paused);
    assert_eq!(stored.settings.resume_at, Some(until.0));
}

/// A save that leaves the secret out keeps each account's password only on
/// the news server it was saved with: moving an account elsewhere is refused,
/// names the account's password, and changes nothing.
#[tokio::test]
async fn a_kept_account_password_stays_on_its_news_server() {
    let db = dbtest::open_test_db().await;
    let store = Store::new(db.db().clone());
    let (settings, secret) = saved("a0");
    store
        .create_client("u1", &settings, &secret, Timestamp::now())
        .await
        .unwrap();

    let mut moved = settings.clone();
    moved.accounts[0].host = "elsewhere.example".into();
    let refused = store
        .update_client("u1", &moved, None, Timestamp::now())
        .await;
    match refused {
        Err(super::store::Error::SecretRequired(e)) => {
            assert_eq!(e.field, "accounts.0.password")
        }
        other => panic!("{other:?}"),
    }
    let mut tls_off = settings.clone();
    tls_off.accounts[0].use_tls = !settings.accounts[0].use_tls;
    assert!(store
        .update_client("u1", &tls_off, None, Timestamp::now())
        .await
        .is_err());
    let stored = store.get_client("u1").await.unwrap();
    assert_eq!(stored.settings.accounts[0].host, "news.example");
    assert_eq!(stored.secret, secret);

    // The same server under another name of the client: kept.
    let mut renamed = settings.clone();
    renamed.name = "Renamed".into();
    let stored = store
        .update_client("u1", &renamed, None, Timestamp::now())
        .await
        .unwrap();
    assert_eq!(stored.secret, secret);
}
