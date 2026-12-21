//! Stored indexers and download clients.
//!
//! Indexers and clients share one layout: a JSON `body` of settings, a
//! unique lower-case `name_key`, and a `secret` column the API never shows.
//! The secret is sealed at rest (`platform::sealed`) with the key the
//! database handle carries.

use serde::de::DeserializeOwned;
use serde::Serialize;
use thiserror::Error;

use super::downloader::Pause;
use super::model::{AccountPasswords, ClientSettings, IndexerSettings};
use moss_download::indexer::Caps;
use moss_platform::db::{self, Db, Row};
use moss_platform::sealed::{self, SealError, SealingKey};
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;

/// A store error.
#[derive(Debug, Error)]
pub enum Error {
    /// No such row.
    #[error("acquisition: not found")]
    NotFound,
    /// Another row has that name.
    #[error("acquisition: name taken")]
    Taken,
    /// A library of another kind than the one asked for.
    #[error("acquisition: library of another kind")]
    WrongKind,
    /// The database failed.
    #[error(transparent)]
    Db(#[from] db::Error),
    /// A stored secret could not be sealed or opened.
    #[error("acquisition: {0}")]
    Sealed(#[from] moss_platform::sealed::SealError),
    /// A save left the secret out, but the row moves to another address than
    /// the one the stored secret was saved with (`secrets::kept`).
    #[error("acquisition: {0}")]
    SecretRequired(#[from] moss_platform::secrets::SecretRequired),
    /// A stored body is not valid JSON for its type.
    #[error("acquisition: stored row {id}: {message}")]
    Corrupt {
        /// The row id.
        id: String,
        /// What was wrong.
        message: String,
    },
}

/// The `acquisition_defaults` column of the default library of `kind`.
fn default_library_column(kind: &str) -> Result<&'static str, Error> {
    match kind {
        "movies" => Ok("movies_library_id"),
        "shows" => Ok("shows_library_id"),
        _ => Err(Error::WrongKind),
    }
}

/// The download clients' names now, by id. A grab keeps the name its client
/// had when the grab was made; a route that shows the grab shows the
/// client's name now (a rename shows at once), and the kept name only once
/// the client is deleted.
#[derive(Debug, Default, Clone)]
pub struct ClientNames(std::collections::HashMap<String, String>);

impl ClientNames {
    /// The name to show for a grab of `client_id` that kept `kept`.
    pub fn of<'a>(&'a self, client_id: Option<&str>, kept: &'a str) -> &'a str {
        client_id
            .and_then(|id| self.0.get(id))
            .map_or(kept, String::as_str)
    }
}

/// A stored row with its settings, secret and times.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored<T> {
    /// The id.
    pub id: String,
    /// The settings.
    pub settings: T,
    /// The API key or password; empty when it could not be read.
    pub secret: Secret,
    /// The stored secret does not open with the key (damaged, or copied
    /// from another row): it must be entered again. The rest of the row
    /// reads as usual.
    pub secret_unreadable: bool,
    /// When it was created.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
}

/// An indexer with its last caps answer.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredIndexer {
    /// The row.
    pub row: Stored<IndexerSettings>,
    /// The last caps answer, if one was read.
    pub caps: Option<Caps>,
    /// Whether the base URL was on the local network when last saved or
    /// tested; `None` when that could not be decided (treated as public).
    pub base_local: Option<bool>,
}

/// The two tables with the shared layout.
#[derive(Clone, Copy)]
enum Table {
    Indexers,
    Clients,
}

impl Table {
    fn name(self) -> &'static str {
        match self {
            Table::Indexers => "indexers",
            Table::Clients => "download_clients",
        }
    }

    /// The columns past the shared layout that a read selects.
    fn extra_columns(self) -> &'static str {
        match self {
            Table::Indexers => ", caps, base_local",
            Table::Clients => "",
        }
    }
}

/// Keeps indexers and download clients.
#[derive(Clone)]
pub struct Store {
    db: Db,
}

fn is_unique_violation(err: &db::Error) -> bool {
    let message = err.to_string().to_lowercase();
    message.contains("unique") || message.contains("duplicate key")
}

fn name_key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn scan<T: DeserializeOwned>(
    row: &Row,
    table: Table,
    key: Option<&SealingKey>,
) -> Result<Stored<T>, Error> {
    let id: String = row.get("id")?;
    let body: String = row.get("body")?;
    let settings = serde_json::from_str(&body).map_err(|e| Error::Corrupt {
        id: id.clone(),
        message: e.to_string(),
    })?;
    let stored: String = row.get("secret")?;
    let label = sealed::row_label(table.name(), &id);
    let (secret, secret_unreadable) = match key {
        Some(key) => match key.open(&label, &stored) {
            Ok(secret) => (secret, false),
            // One row that does not open must not hide the others: it
            // shows as needing its secret again (`sealed::install` already
            // stopped the start when none opens).
            Err(SealError::WrongKey { .. }) => {
                tracing::warn!(row = %label, "secrets: the stored secret does not open");
                (Secret::default(), true)
            }
            Err(e) => return Err(e.into()),
        },
        None if sealed::is_sealed(&stored) => return Err(SealError::NoKey.into()),
        // A plain value from before sealing reads as it is.
        None => (Secret::new(stored), false),
    };
    Ok(Stored {
        id,
        settings,
        secret,
        secret_unreadable,
        created_at: Timestamp(row.get("created_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
    })
}

fn scan_indexer(row: &Row, key: Option<&SealingKey>) -> Result<StoredIndexer, Error> {
    let stored = scan(row, Table::Indexers, key)?;
    let caps: Option<String> = row.get("caps")?;
    // Caps that no longer read (an older layout) count as never read.
    let caps = caps.and_then(|c| serde_json::from_str(&c).ok());
    Ok(StoredIndexer {
        row: stored,
        caps,
        base_local: row.get("base_local")?,
    })
}

impl Store {
    /// A store over `db`.
    pub fn new(db: Db) -> Store {
        Store { db }
    }

    /// The database, for stores that sit beside this one.
    pub fn db(&self) -> Db {
        self.db.clone()
    }

    /// `secret` sealed for the row `id` of `table`.
    fn seal(&self, table: Table, id: &str, secret: &Secret) -> Result<String, Error> {
        let key = self.db.sealing_key().ok_or(SealError::NoKey)?;
        Ok(key.seal(&sealed::row_label(table.name(), id), secret))
    }

    async fn rows(&self, table: Table) -> Result<Vec<Row>, Error> {
        let sql = format!(
            "SELECT id, body, secret, created_at, updated_at{} FROM {} ORDER BY name_key, id",
            table.extra_columns(),
            table.name()
        );
        Ok(self.db.query(&sql).fetch_all(&self.db).await?)
    }

    async fn row(&self, table: Table, id: &str) -> Result<Row, Error> {
        let sql = format!(
            "SELECT id, body, secret, created_at, updated_at{} FROM {} WHERE id = ?",
            table.extra_columns(),
            table.name()
        );
        self.db
            .query(&sql)
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)
    }

    async fn insert<T: Serialize>(
        &self,
        table: Table,
        id: &str,
        name: &str,
        settings: &T,
        secret: &Secret,
        now: Timestamp,
    ) -> Result<(), Error> {
        let body = serde_json::to_string(settings).expect("settings are JSON");
        let secret = self.seal(table, id, secret)?;
        let sql = format!(
            "INSERT INTO {} (id, name_key, body, secret, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
            table.name()
        );
        let result = self
            .db
            .query(&sql)
            .bind(id)
            .bind(name_key(name))
            .bind(body)
            .bind(secret)
            .bind(now.0)
            .bind(now.0)
            .execute(&self.db)
            .await;
        match result {
            Err(e) if is_unique_violation(&e) => Err(Error::Taken),
            Err(e) => Err(Error::Db(e)),
            Ok(_) => Ok(()),
        }
    }

    /// Replaces the settings; the secret too when `secret` is `Some`.
    #[allow(clippy::too_many_arguments)]
    async fn update<T: Serialize>(
        &self,
        table: Table,
        id: &str,
        name: &str,
        settings: &T,
        secret: Option<&Secret>,
        clear_caps: bool,
        over: Option<&str>,
        now: Timestamp,
    ) -> Result<bool, Error> {
        let body = serde_json::to_string(settings).expect("settings are JSON");
        let caps = if clear_caps { ", caps = NULL" } else { "" };
        let only = if over.is_some() { " AND body = ?" } else { "" };
        let result = match secret {
            Some(secret) => {
                let secret = self.seal(table, id, secret)?;
                let sql = format!(
                    "UPDATE {} SET name_key = ?, body = ?, secret = ?, updated_at = ?{caps} WHERE id = ?{only}",
                    table.name()
                );
                let query = self
                    .db
                    .query(&sql)
                    .bind(name_key(name))
                    .bind(body)
                    .bind(secret)
                    .bind(now.0)
                    .bind(id);
                match over {
                    Some(read) => query.bind(read),
                    None => query,
                }
                .execute(&self.db)
                .await
            }
            None => {
                let sql = format!(
                    "UPDATE {} SET name_key = ?, body = ?, updated_at = ?{caps} WHERE id = ?{only}",
                    table.name()
                );
                let query = self
                    .db
                    .query(&sql)
                    .bind(name_key(name))
                    .bind(body)
                    .bind(now.0)
                    .bind(id);
                match over {
                    Some(read) => query.bind(read),
                    None => query,
                }
                .execute(&self.db)
                .await
            }
        };
        match result {
            Err(e) if is_unique_violation(&e) => Err(Error::Taken),
            Err(e) => Err(Error::Db(e)),
            Ok(0) if over.is_none() => Err(Error::NotFound),
            Ok(n) => Ok(n > 0),
        }
    }

    async fn delete(&self, table: Table, id: &str) -> Result<(), Error> {
        let sql = format!("DELETE FROM {} WHERE id = ?", table.name());
        match self.db.query(&sql).bind(id).execute(&self.db).await? {
            0 => Err(Error::NotFound),
            _ => Ok(()),
        }
    }

    // --- indexers -----------------------------------------------------

    /// Every indexer, ordered by name.
    pub async fn list_indexers(&self) -> Result<Vec<StoredIndexer>, Error> {
        let rows = self.rows(Table::Indexers).await?;
        let key = self.db.sealing_key();
        rows.iter()
            .map(|r| scan_indexer(r, key.as_deref()))
            .collect()
    }

    /// One indexer.
    pub async fn get_indexer(&self, id: &str) -> Result<StoredIndexer, Error> {
        let key = self.db.sealing_key();
        scan_indexer(&self.row(Table::Indexers, id).await?, key.as_deref())
    }

    /// Adds an indexer.
    pub async fn create_indexer(
        &self,
        id: &str,
        settings: &IndexerSettings,
        secret: &Secret,
        base_local: Option<bool>,
        now: Timestamp,
    ) -> Result<StoredIndexer, Error> {
        self.insert(Table::Indexers, id, &settings.name, settings, secret, now)
            .await?;
        self.set_base_local(id, base_local).await?;
        self.get_indexer(id).await
    }

    /// Replaces an indexer's settings, and its key when `secret` is `Some`.
    /// With `secret` `None` the stored key stays only while the indexer stays
    /// on the address the key was saved with, else [`Error::SecretRequired`]
    /// (`secrets::kept`). The body is written only over the body that was
    /// checked, so a save that lands between cannot pair the kept key with
    /// another address; the row is then read and checked again. A change of
    /// base URL, API path or key drops the stored caps: they may belong to
    /// another server. `base_local` is decided anew on every save.
    pub async fn update_indexer(
        &self,
        id: &str,
        settings: &IndexerSettings,
        secret: Option<&Secret>,
        base_local: Option<bool>,
        now: Timestamp,
    ) -> Result<StoredIndexer, Error> {
        let key = self.db.sealing_key();
        loop {
            let row = self.row(Table::Indexers, id).await?;
            let read: String = row.get("body")?;
            let old = scan_indexer(&row, key.as_deref())?;
            if secret.is_none() {
                old.row.kept_secret(settings)?;
            }
            let moved = old.row.settings.base_url != settings.base_url
                || old.row.settings.api_path != settings.api_path
                || old.row.settings.kind != settings.kind
                || secret.is_some_and(|s| *s != old.row.secret);
            let written = self
                .update(
                    Table::Indexers,
                    id,
                    &settings.name,
                    settings,
                    secret,
                    moved,
                    Some(&read),
                    now,
                )
                .await?;
            if written {
                break;
            }
        }
        self.set_base_local(id, base_local).await?;
        self.get_indexer(id).await
    }

    /// Stores the caps an indexer answered.
    pub async fn set_caps(&self, id: &str, caps: &Caps) -> Result<(), Error> {
        let caps = serde_json::to_string(caps).expect("caps are JSON");
        self.db
            .query("UPDATE indexers SET caps = ? WHERE id = ?")
            .bind(caps)
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Stores whether an indexer's base URL is on the local network.
    pub async fn set_base_local(&self, id: &str, local: Option<bool>) -> Result<(), Error> {
        self.db
            .query("UPDATE indexers SET base_local = ? WHERE id = ?")
            .bind(local)
            .bind(id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Decides, for each indexer not decided yet, whether its base URL is
    /// on the local network (an indexer saved by an older moss, or whose
    /// name did not resolve when saved). Run at start. A name that still
    /// does not resolve stays undecided, and so is treated as public.
    pub async fn settle_base_local(
        &self,
        http: &moss_download::indexer::Outbound,
    ) -> Result<(), Error> {
        let rows = self
            .db
            .query("SELECT id, body FROM indexers WHERE base_local IS NULL")
            .fetch_all(&self.db)
            .await?;
        for row in rows {
            let id: String = row.get("id")?;
            let body: String = row.get("body")?;
            let Ok(settings) = serde_json::from_str::<IndexerSettings>(&body) else {
                continue;
            };
            let local = http.base_is_local(&settings.base_url).await;
            if local.is_some() {
                self.set_base_local(&id, local).await?;
            }
        }
        Ok(())
    }

    /// Removes an indexer.
    pub async fn delete_indexer(&self, id: &str) -> Result<(), Error> {
        self.delete(Table::Indexers, id).await
    }

    // --- download clients ---------------------------------------------

    /// Every download client, ordered by name.
    pub async fn list_clients(&self) -> Result<Vec<Stored<ClientSettings>>, Error> {
        let rows = self.rows(Table::Clients).await?;
        let key = self.db.sealing_key();
        rows.iter()
            .map(|r| scan(r, Table::Clients, key.as_deref()))
            .collect()
    }

    /// The download clients' names now, by id.
    pub async fn client_names(&self) -> Result<ClientNames, Error> {
        let key = self.db.sealing_key();
        let mut names = std::collections::HashMap::new();
        for r in self.rows(Table::Clients).await? {
            let stored: Stored<ClientSettings> = scan(&r, Table::Clients, key.as_deref())?;
            names.insert(stored.id, stored.settings.name);
        }
        Ok(ClientNames(names))
    }

    /// Whether an indexer or a download client is saved, readable or not.
    pub async fn in_use(&self) -> Result<bool, Error> {
        Ok(!self.rows(Table::Indexers).await?.is_empty()
            || !self.rows(Table::Clients).await?.is_empty())
    }

    /// One download client.
    pub async fn get_client(&self, id: &str) -> Result<Stored<ClientSettings>, Error> {
        let key = self.db.sealing_key();
        scan(
            &self.row(Table::Clients, id).await?,
            Table::Clients,
            key.as_deref(),
        )
    }

    /// Adds a download client.
    pub async fn create_client(
        &self,
        id: &str,
        settings: &ClientSettings,
        secret: &Secret,
        now: Timestamp,
    ) -> Result<Stored<ClientSettings>, Error> {
        self.insert(Table::Clients, id, &settings.name, settings, secret, now)
            .await?;
        self.get_client(id).await
    }

    /// Replaces a client's settings, and its secret when `secret` is `Some`.
    /// With `secret` `None` the stored secret stays only while the client
    /// stays on the address it was saved with, else [`Error::SecretRequired`]
    /// (`secrets::kept`). The pause is not the save's to write (the pause
    /// routes write it): the stored one stays, as it is when the row is
    /// written. The body is written only over the body that was read (for
    /// the pause and the secret's address); when a save or a pause landed
    /// between, the row is read and checked again.
    pub async fn update_client(
        &self,
        id: &str,
        settings: &ClientSettings,
        secret: Option<&Secret>,
        now: Timestamp,
    ) -> Result<Stored<ClientSettings>, Error> {
        let key = self.db.sealing_key();
        let mut settings = settings.clone();
        loop {
            let row = self.row(Table::Clients, id).await?;
            let read: String = row.get("body")?;
            let stored: Stored<ClientSettings> = scan(&row, Table::Clients, key.as_deref())?;
            if secret.is_none() {
                stored.kept_secret(&settings)?;
            }
            let stored = stored.settings;
            settings.paused = stored.paused;
            settings.resume_at = stored.resume_at;
            let written = self
                .update(
                    Table::Clients,
                    id,
                    &settings.name,
                    &settings,
                    secret,
                    false,
                    Some(&read),
                    now,
                )
                .await?;
            if written {
                return self.get_client(id).await;
            }
        }
    }

    /// Removes a download client.
    pub async fn delete_client(&self, id: &str) -> Result<(), Error> {
        self.delete(Table::Clients, id).await
    }

    /// Stores the pause of client `id` in its body; nothing else changes.
    pub async fn set_pause(&self, id: &str, pause: Pause) -> Result<Stored<ClientSettings>, Error> {
        self.change_client(id, |s| {
            s.paused = pause.paused();
            s.resume_at = pause.resume_at().map(|at| at.0);
            true
        })
        .await
    }

    /// Clears the pause of client `id` when it was for a set time that has
    /// run out at `now`, so the stored body stops saying paused once somebody
    /// looks (a start, a sync). Everything else that reads a pause goes by
    /// [`Pause::at`], which needs no clearing. Returns the client as stored.
    pub async fn settle_pause(
        &self,
        id: &str,
        now: Timestamp,
    ) -> Result<Stored<ClientSettings>, Error> {
        self.change_client(id, |s| {
            let ran_out = s.paused && s.resume_at.is_some_and(|at| at <= now.0);
            if ran_out {
                s.paused = false;
                s.resume_at = None;
            }
            ran_out
        })
        .await
    }

    /// Makes `change` to the stored body of client `id` and writes it only over
    /// the body it read: a save that lands between the read and the write (a new
    /// set of accounts, whose passwords it seals in the secret) makes the write
    /// match no row, and the change is made again on the saved body. So a write
    /// of a few fields never puts back the rest of an older body. `change`
    /// returns whether it changed anything; when not, nothing is written.
    async fn change_client(
        &self,
        id: &str,
        mut change: impl FnMut(&mut ClientSettings) -> bool,
    ) -> Result<Stored<ClientSettings>, Error> {
        loop {
            let read: String = self.row(Table::Clients, id).await?.get("body")?;
            let mut settings: ClientSettings =
                serde_json::from_str(&read).map_err(|e| Error::Corrupt {
                    id: id.to_string(),
                    message: e.to_string(),
                })?;
            if !change(&mut settings) {
                return self.get_client(id).await;
            }
            let body = serde_json::to_string(&settings).expect("settings are JSON");
            let written = self
                .db
                .query("UPDATE download_clients SET body = ? WHERE id = ? AND body = ?")
                .bind(body)
                .bind(id)
                .bind(&read)
                .execute(&self.db)
                .await?;
            if written > 0 {
                return self.get_client(id).await;
            }
            // Saved (or deleted) since the read: `row` says which on the next turn.
        }
    }

    /// Seals the passwords of each built-in Usenet client as the map of
    /// account id to password ([`AccountPasswords`]). `0008_downloaders` gave
    /// each such client one account but could not re-seal its secret (sealing
    /// needs the server's key): the secret still holds the one password, which
    /// becomes the password of the client's first account. A secret that is
    /// already a map, or that does not open, stays. Running it again changes
    /// nothing. Returns how many clients it re-sealed.
    pub async fn reseal_account_passwords(&self) -> Result<usize, Error> {
        let mut done = 0;
        for client in self.list_clients().await? {
            if self.reseal_client(&client.id).await? {
                done += 1;
            }
        }
        Ok(done)
    }

    /// [`reseal_account_passwords`](Self::reseal_account_passwords) for client
    /// `id`. The secret is written only over the body and secret it was made
    /// from: a save between (new accounts, their passwords sealed as a map)
    /// makes the write match no row, and the client is read again.
    async fn reseal_client(&self, id: &str) -> Result<bool, Error> {
        let key = self.db.sealing_key();
        loop {
            let row = match self.row(Table::Clients, id).await {
                Err(Error::NotFound) => return Ok(false),
                row => row?,
            };
            let client: Stored<ClientSettings> = scan(&row, Table::Clients, key.as_deref())?;
            let s = &client.settings;
            if s.client_kind() != moss_download::ClientKind::BuiltinUsenet
                || client.secret_unreadable
                || AccountPasswords::parse(&client.secret).is_some()
            {
                return Ok(false);
            }
            let mut passwords = AccountPasswords::default();
            if let Some(first) = s.accounts.first() {
                passwords.set(&first.id, client.secret.reveal());
            }
            let sealed = self.seal(Table::Clients, id, &passwords.to_secret())?;
            let read_body: String = row.get("body")?;
            let read_secret: String = row.get("secret")?;
            let written = self
                .db
                .query(
                    "UPDATE download_clients SET secret = ? WHERE id = ? AND body = ? AND secret = ?",
                )
                .bind(sealed)
                .bind(id)
                .bind(read_body)
                .bind(read_secret)
                .execute(&self.db)
                .await?;
            if written > 0 {
                return Ok(true);
            }
        }
    }

    // --- library default profiles -------------------------------------

    /// `NotFound` when there is no library `id`.
    pub async fn known_library(&self, id: &str) -> Result<(), Error> {
        self.known("SELECT id FROM libraries WHERE id = ?", id)
            .await
    }

    async fn known(&self, sql: &str, id: &str) -> Result<(), Error> {
        let row = self.db.query(sql).bind(id).fetch_optional(&self.db).await?;
        row.map(|_| ()).ok_or(Error::NotFound)
    }

    /// The default profile of a library, if one is set.
    pub async fn library_profile(&self, library_id: &str) -> Result<Option<String>, Error> {
        let row = self
            .db
            .query("SELECT profile_id FROM library_profiles WHERE library_id = ?")
            .bind(library_id)
            .fetch_optional(&self.db)
            .await?;
        Ok(match row {
            Some(row) => Some(row.get("profile_id")?),
            None => None,
        })
    }

    /// Every library's default profile, as `(library_id, profile_id)`.
    pub async fn library_profiles(&self) -> Result<Vec<(String, String)>, Error> {
        let rows = self
            .db
            .query("SELECT library_id, profile_id FROM library_profiles ORDER BY library_id")
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|row| Ok((row.get("library_id")?, row.get("profile_id")?)))
            .collect()
    }

    /// Sets a library's default profile. `NotFound` when the library or the
    /// profile does not exist.
    pub async fn set_library_profile(
        &self,
        library_id: &str,
        profile_id: &str,
    ) -> Result<(), Error> {
        self.known_library(library_id).await?;
        self.known("SELECT id FROM quality_profiles WHERE id = ?", profile_id)
            .await?;
        let mut tx = self.db.begin().await?;
        self.db
            .query("DELETE FROM library_profiles WHERE library_id = ?")
            .bind(library_id)
            .execute_tx(&mut tx)
            .await?;
        self.db
            .query("INSERT INTO library_profiles (library_id, profile_id) VALUES (?, ?)")
            .bind(library_id)
            .bind(profile_id)
            .execute_tx(&mut tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Clears a library's default profile.
    pub async fn clear_library_profile(&self, library_id: &str) -> Result<(), Error> {
        self.db
            .query("DELETE FROM library_profiles WHERE library_id = ?")
            .bind(library_id)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// The library a request for a title of library kind `kind` (`movies`
    /// or `shows`) goes into when it names none, if one is set.
    pub async fn default_library(&self, kind: &str) -> Result<Option<String>, Error> {
        let row = self
            .db
            .query(
                "SELECT movies_library_id, shows_library_id FROM acquisition_defaults WHERE id = 1",
            )
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else { return Ok(None) };
        Ok(row.get(default_library_column(kind)?)?)
    }

    /// Sets (or with `None` clears) the default library of kind `kind`.
    /// `NotFound` when the library does not exist; `WrongKind` when it holds
    /// another kind.
    pub async fn set_default_library(
        &self,
        kind: &str,
        library_id: Option<&str>,
    ) -> Result<(), Error> {
        let column = default_library_column(kind)?;
        if let Some(id) = library_id {
            let row = self
                .db
                .query("SELECT kind FROM libraries WHERE id = ?")
                .bind(id)
                .fetch_optional(&self.db)
                .await?
                .ok_or(Error::NotFound)?;
            let found: String = row.get("kind")?;
            if found != kind {
                return Err(Error::WrongKind);
            }
        }
        self.db
            .query(&format!(
                "INSERT INTO acquisition_defaults (id, {column}) VALUES (1, ?) \
                 ON CONFLICT (id) DO UPDATE SET {column} = excluded.{column}"
            ))
            .bind(library_id.map(str::to_string))
            .execute(&self.db)
            .await?;
        Ok(())
    }
}
