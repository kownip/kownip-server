//! Values the server makes once and keeps for its whole life, such as the id
//! it reports to other apps. They are not settings: nobody changes them.

use crate::db::{Db, Error};
use crate::secrets::Secret;
use crate::timestamp::Timestamp;

/// The id the server reports to other apps: 32 lower-case hex characters.
pub const SERVER_ID: &str = "server_id";

/// The value stored under `key`. When there is none, `make` gives one and it is
/// stored. Two callers at the same time get the same value.
pub async fn get_or_insert(
    db: &Db,
    key: &str,
    make: impl FnOnce() -> String,
) -> Result<String, Error> {
    db.query(
        "INSERT INTO server_values (key, value, created_at) VALUES (?, ?, ?) \
         ON CONFLICT (key) DO NOTHING",
    )
    .bind(key.to_string())
    .bind(make())
    .bind(Timestamp::now().0)
    .execute(db)
    .await?;
    let row = db
        .query("SELECT value FROM server_values WHERE key = ?")
        .bind(key.to_string())
        .fetch_one(db)
        .await?;
    row.get("value")
}

/// The server id ([`SERVER_ID`]), made on the first call.
pub async fn server_id(db: &Db) -> Result<String, Error> {
    get_or_insert(db, SERVER_ID, || crate::random::hex(16)).await
}

/// The secret stored under `key`: 32 random bytes as hex, made on the first
/// call and kept, sealed when the server seals its secrets. One that cannot be
/// opened (`secret.key` was replaced) is made anew, with a warning that says
/// what that ends (`ends`).
pub async fn secret(db: &Db, key: &str, ends: &str) -> Result<Secret, Error> {
    let sealing = db.sealing_key();
    let make = || {
        let secret = Secret::new(crate::random::hex(32));
        match &sealing {
            Some(sealing) => sealing.seal(key, &secret),
            None => secret.reveal().to_string(),
        }
    };
    let stored = get_or_insert(db, key, make).await?;
    let Some(sealing) = &sealing else {
        return Ok(Secret::new(stored));
    };
    match sealing.open(key, &stored) {
        Ok(secret) => Ok(secret),
        Err(error) => {
            tracing::warn!(%error, "{key}: a new key is made; {ends}");
            db.query("DELETE FROM server_values WHERE key = ?")
                .bind(key.to_string())
                .execute(db)
                .await?;
            let stored = get_or_insert(db, key, make).await?;
            sealing
                .open(key, &stored)
                .map_err(|e| Error::Column(format!("server_values.{key}: {e}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::dbtest;

    #[tokio::test]
    async fn the_server_id_is_made_once() {
        let test_db = dbtest::open_test_db().await;
        let db = test_db.db();
        let first = server_id(db).await.expect("first");
        assert_eq!(first.len(), 32);
        assert!(first
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert_eq!(server_id(db).await.expect("second"), first);
        assert_eq!(
            get_or_insert(db, SERVER_ID, || "other".to_string())
                .await
                .expect("third"),
            first
        );
    }
}
