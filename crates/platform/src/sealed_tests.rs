use super::*;
use crate::db::{dbtest, Db};
use crate::timestamp::Timestamp;

const KEY: &str = "nzb-api-key-0123456789";

async fn set_raw_secret(db: &Db, table: &str, id: &str, value: &str) {
    db.query(&format!("UPDATE {table} SET secret = ? WHERE id = ?"))
        .bind(value)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
}

/// A download client row as an older moss left it: the password plain.
async fn insert_plain_client(db: &Db, id: &str, secret: &str) {
    let now = Timestamp::now().0;
    db.query(
        "INSERT INTO download_clients (id, name_key, body, secret, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(id)
    .bind(id)
    .bind("{}")
    .bind(secret)
    .bind(now)
    .bind(now)
    .execute(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn the_start_stops_only_when_no_sealed_secret_opens() {
    let db = dbtest::open_test_db().await;
    let dir = tempfile::tempdir().unwrap();
    insert_plain_client(&db, "c1", "client-password").await;
    install(&db, dir.path()).await.unwrap();
    // The only sealed value is damaged: nothing opens.
    set_raw_secret(&db, "download_clients", "c1", "sealed:v1:AAAA").await;
    let err = install(&db, dir.path()).await.unwrap_err();
    assert!(err.contains("no stored secret opens"), "{err}");
}

#[test]
fn a_bad_key_file_is_a_clear_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = key_path(dir.path());
    for bad in ["not a key\n", "abcd\n", "", "\n"] {
        std::fs::write(&path, bad).unwrap();
        assert!(
            matches!(read_key(&path), Err(SealError::KeyDamaged { .. })),
            "{bad:?}"
        );
    }
    std::fs::remove_file(&path).unwrap();
    assert!(read_key(&path).unwrap().is_none());
    let made = create_key(&path).unwrap();
    let read = read_key(&path).unwrap().unwrap();
    let sealed = made.seal("indexers/x", &Secret::new(KEY));
    assert_eq!(read.open("indexers/x", &sealed).unwrap().reveal(), KEY);
    assert!(create_key(&path).is_err(), "never over an existing key");
    assert_eq!(
        read_key(&path)
            .unwrap()
            .unwrap()
            .open("indexers/x", &sealed)
            .unwrap()
            .reveal(),
        KEY,
        "the existing key is kept"
    );
}

#[test]
fn creating_the_key_is_all_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = key_path(dir.path());
    // A temporary file a crash left behind does not get in the way.
    std::fs::write(dir.path().join(".secret.key.0011223344556677.tmp"), "").unwrap();
    create_key(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.len(), 65, "64 hex digits and a newline");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let names: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp") && n != ".secret.key.0011223344556677.tmp")
        .collect();
    assert!(names.is_empty(), "no temporary file is left: {names:?}");
    // An existing (here: empty, as an older moss could leave after a
    // crash) key file is never replaced.
    std::fs::write(&path, "").unwrap();
    assert!(create_key(&path).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
}

#[tokio::test]
async fn a_damaged_key_file_gives_advice_the_user_can_follow() {
    let db = dbtest::open_test_db().await;
    let dir = tempfile::tempdir().unwrap();
    let path = key_path(dir.path());

    // Nothing sealed yet: deleting the file is safe, and the advice says so.
    std::fs::write(&path, "").unwrap();
    let err = install(&db, dir.path()).await.unwrap_err();
    assert!(err.contains("is damaged (empty)"), "{err}");
    assert!(
        err.contains("delete the file and start kownip again"),
        "{err}"
    );
    std::fs::remove_file(&path).unwrap();

    // With sealed secrets the lost key is needed: restore it.
    insert_plain_client(&db, "c1", "client-password").await;
    install(&db, dir.path()).await.unwrap();
    std::fs::write(&path, "zz\n").unwrap();
    let err = install(&db, dir.path()).await.unwrap_err();
    assert!(err.contains("is damaged (not hex)"), "{err}");
    assert!(err.contains("restore the key file from a backup"), "{err}");
}
