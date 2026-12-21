//! The stored providers and the links of outside accounts to
//! users. The client secret is sealed with the server's secret key
//! (`platform::sealed`), like an indexer key, so a copy of the database alone
//! holds no usable secret.

use std::collections::HashMap;

use crate::ways_in::{Held, Open, Remover};
use moss_platform::db::{self, Db, Row};
use moss_platform::sealed::{self, SealError};
use moss_platform::secrets::{self, Destination, Secret};
use moss_platform::timestamp::Timestamp;

/// The table whose `secret` column is sealed; also the first part of the
/// sealing's associated data (`signin_providers/<id>`).
pub const TABLE: &str = "signin_providers";

/// What a sign-in by an outside account that no kownip account uses gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnknownUsers {
    /// Refused: the person links an account they already have.
    #[default]
    Refuse,
    /// A locked account is made; an admin approves it.
    Pending,
    /// An account is made and signed in at once.
    Create,
}

impl UnknownUsers {
    /// The stored and API text.
    pub fn as_str(self) -> &'static str {
        match self {
            UnknownUsers::Refuse => "refuse",
            UnknownUsers::Pending => "pending",
            UnknownUsers::Create => "create",
        }
    }

    /// The value of the stored or API text.
    pub fn parse(text: &str) -> Option<UnknownUsers> {
        match text {
            "refuse" => Some(UnknownUsers::Refuse),
            "pending" => Some(UnknownUsers::Pending),
            "create" => Some(UnknownUsers::Create),
            _ => None,
        }
    }
}

/// One outside OpenID Connect provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    /// The provider id; it is part of the redirect URI.
    pub id: String,
    /// The button label: "Sign in with <label>".
    pub label: String,
    /// Whether the sign-in button shows and flows run.
    pub enabled: bool,
    /// The issuer, exactly as discovery returns it.
    pub issuer: String,
    /// The client id the admin registered at the provider.
    pub client_id: String,
    /// The client secret; not set for a public client.
    pub secret: Secret,
    /// Whether the stored secret did not open with this server's key (it
    /// then reads as not set and must be entered again).
    pub secret_unreadable: bool,
    /// The scopes asked for, space separated; always holds `openid`.
    pub scopes: String,
    /// What an unknown outside account gets.
    pub unknown_users: UnknownUsers,
    /// Whether plain http is allowed on the issuer's own host.
    pub allow_http: bool,
    /// Extra trusted certificate authorities, PEM.
    pub ca_cert: Option<String>,
    /// The button order.
    pub position: i64,
    /// When the provider was added.
    pub created_at: Timestamp,
    /// When it last changed; a flow started before a change fails.
    pub updated_at: Timestamp,
}

/// What a replace does with the stored client secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretChange {
    /// Left out: the stored secret stays.
    Keep,
    /// A new secret; an empty one clears it.
    Set(Secret),
}

/// An outside account linked to a user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The link id.
    pub id: String,
    /// The user it signs in as.
    pub user_id: String,
    /// The provider it came through.
    pub provider_id: String,
    /// The provider's label, for display.
    pub provider_label: String,
    /// The issuer of the outside account.
    pub issuer: String,
    /// The outside account's `sub`.
    pub subject: String,
    /// The email the provider last sent; display only.
    pub email: Option<String>,
    /// The username the provider last sent; display only.
    pub username: Option<String>,
    /// When the link was made.
    pub created_at: Timestamp,
    /// When it last signed in.
    pub last_used_at: Option<Timestamp>,
}

/// A store error.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// No such provider or link.
    #[error("sign-in providers: not found")]
    NotFound,
    /// Another provider has the label.
    #[error("sign-in providers: another provider has this label")]
    LabelTaken,
    /// Another provider uses the issuer.
    #[error("sign-in providers: another provider uses this issuer")]
    IssuerTaken,
    /// The issuer cannot change while outside accounts of it are linked.
    #[error("sign-in providers: people have linked accounts from this issuer")]
    IssuerHasLinks,
    /// Deleting would leave this many users with no way to sign in.
    #[error("sign-in providers: {0} people can only sign in with this provider")]
    HasDependents(i64),
    /// The outside account is linked to another user.
    #[error("sign-in providers: the outside account is linked to another user")]
    LinkTaken,
    /// Removing the link would leave the user with no way to sign in.
    #[error("sign-in providers: it is the last way to sign in")]
    LastSignInMethod,
    /// A replace left the secret out but moves the issuer to another scheme,
    /// host or port than the stored secret was saved with (`secrets::kept`).
    #[error("sign-in providers: {0}")]
    SecretRequired(#[from] secrets::SecretRequired),
    /// The secret could not be sealed or opened.
    #[error(transparent)]
    Seal(#[from] SealError),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] db::Error),
}

/// The result of a store operation.
pub type Result<T> = std::result::Result<T, Error>;

const PROVIDER_COLUMNS: &str = "id, label, enabled, issuer, client_id, secret, scopes, \
     unknown_users, allow_http, ca_cert, position, created_at, updated_at";

const LINK_COLUMNS: &str =
    "l.id, l.user_id, l.provider_id, COALESCE(p.label, '') AS provider_label, \
     l.issuer, l.subject, l.email, l.username, l.created_at, l.last_used_at";

/// Keeps the providers and the links.
#[derive(Clone)]
pub struct Store {
    db: Db,
}

/// What deleting a provider ended.
#[derive(Debug, Default)]
pub struct Ended {
    /// The revoked sessions.
    pub sessions: Vec<String>,
    /// The users whose links went.
    pub users: Vec<String>,
}

impl Store {
    /// A store over `db`.
    pub fn new(db: Db) -> Store {
        Store { db }
    }

    /// The database.
    pub fn db(&self) -> &Db {
        &self.db
    }

    fn seal(&self, id: &str, secret: &Secret) -> Result<String> {
        let key = self.db.sealing_key().ok_or(SealError::NoKey)?;
        Ok(key.seal(&sealed::row_label(TABLE, id), secret))
    }

    /// The `stored` secret column of provider `id`, opened, and whether it
    /// did not open with this server's key (it then reads as no secret).
    fn open(&self, id: &str, stored: String) -> Result<(Secret, bool)> {
        let label = sealed::row_label(TABLE, id);
        Ok(match self.db.sealing_key() {
            Some(key) => match key.open(&label, &stored) {
                Ok(secret) => (secret, false),
                Err(SealError::WrongKey { .. }) => {
                    tracing::warn!(row = %label, "secrets: the stored secret does not open");
                    (Secret::default(), true)
                }
                Err(e) => return Err(e.into()),
            },
            None if sealed::is_sealed(&stored) => return Err(SealError::NoKey.into()),
            None => (Secret::new(stored), false),
        })
    }

    fn scan(&self, row: &Row) -> Result<Provider> {
        let id: String = row.get("id")?;
        let (secret, secret_unreadable) = self.open(&id, row.get("secret")?)?;
        let unknown: String = row.get("unknown_users")?;
        Ok(Provider {
            id,
            label: row.get("label")?,
            enabled: row.get("enabled")?,
            issuer: row.get("issuer")?,
            client_id: row.get("client_id")?,
            secret,
            secret_unreadable,
            scopes: row.get("scopes")?,
            unknown_users: UnknownUsers::parse(&unknown).unwrap_or_default(),
            allow_http: row.get("allow_http")?,
            ca_cert: row.get("ca_cert")?,
            position: row.get("position")?,
            created_at: Timestamp(row.get("created_at")?),
            updated_at: Timestamp(row.get("updated_at")?),
        })
    }

    /// Every provider, in button order.
    pub async fn list(&self) -> Result<Vec<Provider>> {
        let rows = self
            .db
            .query(&format!(
                "SELECT {PROVIDER_COLUMNS} FROM signin_providers ORDER BY position, label_key, id"
            ))
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(|row| self.scan(row)).collect()
    }

    /// The provider `id`, or [`Error::NotFound`].
    pub async fn get(&self, id: &str) -> Result<Provider> {
        let row = self
            .db
            .query(&format!(
                "SELECT {PROVIDER_COLUMNS} FROM signin_providers WHERE id = ?"
            ))
            .bind(id.to_string())
            .fetch_optional(&self.db)
            .await?
            .ok_or(Error::NotFound)?;
        self.scan(&row)
    }

    /// The next free button position.
    pub async fn next_position(&self) -> Result<i64> {
        let row = self
            .db
            .query("SELECT COALESCE(MAX(position), 0) AS p FROM signin_providers")
            .fetch_one(&self.db)
            .await?;
        Ok(row.get::<i64>("p")? + 1)
    }

    /// Fails when another provider than `id` has the label or the issuer.
    async fn check_unique(tx: &mut db::Tx, provider: &Provider) -> Result<()> {
        let label = tx
            .fetch_optional(
                tx.query("SELECT 1 FROM signin_providers WHERE label_key = ? AND id <> ?")
                    .bind(label_key(&provider.label))
                    .bind(provider.id.clone()),
            )
            .await?;
        if label.is_some() {
            return Err(Error::LabelTaken);
        }
        let issuer = tx
            .fetch_optional(
                tx.query("SELECT 1 FROM signin_providers WHERE issuer = ? AND id <> ?")
                    .bind(provider.issuer.clone())
                    .bind(provider.id.clone()),
            )
            .await?;
        if issuer.is_some() {
            return Err(Error::IssuerTaken);
        }
        Ok(())
    }

    /// Inserts `provider`.
    pub async fn insert(&self, provider: &Provider) -> Result<()> {
        let sealed = self.seal(&provider.id, &provider.secret)?;
        let mut tx = self.db.begin().await?;
        Store::check_unique(&mut tx, provider).await?;
        let inserted = tx
            .execute(
                tx.query(
                    "INSERT INTO signin_providers (id, label, label_key, enabled, issuer, client_id, \
                     secret, scopes, unknown_users, allow_http, ca_cert, position, created_at, \
                     updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(provider.id.clone())
                .bind(provider.label.clone())
                .bind(label_key(&provider.label))
                .bind(provider.enabled)
                .bind(provider.issuer.clone())
                .bind(provider.client_id.clone())
                .bind(sealed)
                .bind(provider.scopes.clone())
                .bind(provider.unknown_users.as_str())
                .bind(provider.allow_http)
                .bind(provider.ca_cert.clone())
                .bind(provider.position)
                .bind(provider.created_at.0)
                .bind(provider.updated_at.0),
            )
            .await;
        inserted.map_err(unique_error)?;
        tx.commit().await?;
        Ok(())
    }

    /// Replaces the stored provider `provider.id` with `provider`. The
    /// secret follows `secret`; a kept one only while the issuer stays on the
    /// scheme, host and port it was saved with, else
    /// [`Error::SecretRequired`] (`secrets::kept`, checked in the same
    /// transaction as the write). Refused with [`Error::IssuerHasLinks`] when
    /// the issuer changes while links of the provider exist, and with
    /// [`Error::LastSignInMethod`] when the admin `caller` turns it off and the
    /// rule of [`crate::ways_in`] would break.
    pub async fn update(
        &self,
        provider: &Provider,
        secret: &SecretChange,
        held: &Held<'_>,
        caller: &str,
    ) -> Result<()> {
        let sealed = match secret {
            SecretChange::Keep => None,
            SecretChange::Set(secret) => Some(self.seal(&provider.id, secret)?),
        };
        let mut tx = self.db.begin().await?;
        let current = tx
            .fetch_optional(
                tx.query("SELECT issuer, enabled, secret FROM signin_providers WHERE id = ?")
                    .bind(provider.id.clone()),
            )
            .await?
            .ok_or(Error::NotFound)?;
        let issuer: String = current.get("issuer")?;
        if *secret == SecretChange::Keep {
            let (saved, _) = self.open(&provider.id, current.get("secret")?)?;
            secrets::kept(
                &saved,
                Destination::of_url(&issuer).as_ref(),
                Destination::of_url(&provider.issuer).as_ref(),
                "client_secret",
            )?;
        }
        let turned_off = current.get::<bool>("enabled")? && !provider.enabled;
        if issuer != provider.issuer {
            let linked = tx
                .fetch_optional(
                    tx.query("SELECT 1 FROM signin_links WHERE provider_id = ? OR issuer = ?")
                        .bind(provider.id.clone())
                        .bind(issuer),
                )
                .await?;
            if linked.is_some() {
                return Err(Error::IssuerHasLinks);
            }
        }
        Store::check_unique(&mut tx, provider).await?;
        let updated = tx
            .execute(
                tx.query(
                    "UPDATE signin_providers SET label = ?, label_key = ?, enabled = ?, issuer = ?, \
                     client_id = ?, secret = COALESCE(?, secret), scopes = ?, unknown_users = ?, \
                     allow_http = ?, ca_cert = ?, position = ?, updated_at = ? WHERE id = ?",
                )
                .bind(provider.label.clone())
                .bind(label_key(&provider.label))
                .bind(provider.enabled)
                .bind(provider.issuer.clone())
                .bind(provider.client_id.clone())
                .bind(sealed)
                .bind(provider.scopes.clone())
                .bind(provider.unknown_users.as_str())
                .bind(provider.allow_http)
                .bind(provider.ca_cert.clone())
                .bind(provider.position)
                .bind(provider.updated_at.0)
                .bind(provider.id.clone()),
            )
            .await;
        updated.map_err(unique_error)?;
        if turned_off {
            let linked = linked_users_on(&mut tx, &provider.id).await?;
            if !held
                .removal_allowed(&mut tx, &linked, Remover::Admin(caller))
                .await?
            {
                return Err(Error::LastSignInMethod);
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the provider `id` with its links, and the
    /// accounts it made that still wait for approval, in one transaction.
    /// Refused with [`Error::HasDependents`] when some user would be left
    /// with no way to sign in, unless `remove_dependents`, and with
    /// [`Error::LastSignInMethod`] in any case when the rule of
    /// [`crate::ways_in`] would break for the admin `caller`. The sessions that
    /// signed in through its links are revoked at `at`; the answer is their
    /// ids and the users the links belonged to, for the caller to end after
    /// the commit ([`crate::users::Service::link_ended`]).
    pub async fn delete(
        &self,
        id: &str,
        remove_dependents: bool,
        at: Timestamp,
        held: &Held<'_>,
        caller: &str,
    ) -> Result<Ended> {
        let mut tx = self.db.begin().await?;
        let found = tx
            .fetch_optional(
                tx.query("SELECT 1 FROM signin_providers WHERE id = ?")
                    .bind(id.to_string()),
            )
            .await?;
        if found.is_none() {
            return Err(Error::NotFound);
        }
        // Hold the linked users' rows, as ways_in::lock_user does, so a
        // password or passkey removed meanwhile cannot slip past the count.
        if tx.is_postgres() {
            tx.fetch_all(
                tx.query(
                    "SELECT id FROM users WHERE id IN \
                     (SELECT user_id FROM signin_links WHERE provider_id = ?) FOR NO KEY UPDATE",
                )
                .bind(id.to_string()),
            )
            .await?;
        }
        if !remove_dependents {
            // Waiting accounts have no other way in, so they count here.
            let n = dependents_on(&mut tx, id, &held.open()).await?;
            if n > 0 {
                return Err(Error::HasDependents(n));
            }
        }
        // Accounts the provider made that wait for approval could only ever
        // sign in through it: they go with it.
        let waiting = tx
            .fetch_all(
                tx.query(
                    "SELECT DISTINCT u.id FROM users u JOIN signin_links l ON l.user_id = u.id \
                     WHERE l.provider_id = ? AND u.approval_requested_at IS NOT NULL",
                )
                .bind(id.to_string()),
            )
            .await?;
        for row in waiting {
            let user_id: String = row.get("id")?;
            delete_pending_user_on(&mut tx, &user_id).await?;
        }
        let rows = tx
            .fetch_all(
                tx.query("SELECT id, user_id FROM signin_links WHERE provider_id = ?")
                    .bind(id.to_string()),
            )
            .await?;
        let mut links = Vec::with_capacity(rows.len());
        let mut users = Vec::with_capacity(rows.len());
        for row in &rows {
            links.push(row.get::<String>("id")?);
            users.push(row.get::<String>("user_id")?);
        }
        users.sort();
        users.dedup();
        let sessions = crate::users::revoke_link_sessions_on(&mut tx, &links, at).await?;
        for sql in [
            "DELETE FROM signin_links WHERE provider_id = ?",
            "DELETE FROM signin_providers WHERE id = ?",
        ] {
            tx.execute(tx.query(sql).bind(id.to_string())).await?;
        }
        if !held
            .removal_allowed(&mut tx, &users, Remover::Admin(caller))
            .await?
        {
            return Err(Error::LastSignInMethod);
        }
        tx.commit().await?;
        Ok(Ended { sessions, users })
    }

    /// How many users can sign in only through provider `id` while the settings
    /// leave `open`.
    pub async fn dependents(&self, id: &str, open: &Open) -> Result<i64> {
        let mut tx = self.db.begin().await?;
        let n = dependents_on(&mut tx, id, open).await?;
        tx.rollback().await?;
        Ok(n)
    }

    /// Per provider id, how many links it has.
    pub async fn link_counts(&self) -> Result<HashMap<String, i64>> {
        let rows = self
            .db
            .query("SELECT provider_id, COUNT(*) AS n FROM signin_links GROUP BY provider_id")
            .fetch_all(&self.db)
            .await?;
        let mut out = HashMap::new();
        for row in rows {
            out.insert(row.get("provider_id")?, row.get("n")?);
        }
        Ok(out)
    }

    /// Per provider id, how many accounts it made wait for approval.
    pub async fn pending_counts(&self) -> Result<HashMap<String, i64>> {
        let rows = self
            .db
            .query(
                "SELECT l.provider_id, COUNT(DISTINCT u.id) AS n FROM signin_links l \
                 JOIN users u ON u.id = l.user_id \
                 WHERE u.approval_requested_at IS NOT NULL GROUP BY l.provider_id",
            )
            .fetch_all(&self.db)
            .await?;
        let mut out = HashMap::new();
        for row in rows {
            out.insert(row.get("provider_id")?, row.get("n")?);
        }
        Ok(out)
    }

    // --- links ---------------------------------------------------------

    /// The link of the outside account (`issuer`, `subject`), if any.
    pub async fn link_by_account(&self, issuer: &str, subject: &str) -> Result<Option<Link>> {
        let row = self
            .db
            .query(&format!(
                "SELECT {LINK_COLUMNS} FROM signin_links l \
                 LEFT JOIN signin_providers p ON p.id = l.provider_id \
                 WHERE l.issuer = ? AND l.subject = ?"
            ))
            .bind(issuer.to_string())
            .bind(subject.to_string())
            .fetch_optional(&self.db)
            .await?;
        row.map(|row| scan_link(&row)).transpose()
    }

    /// The links of `user_id`, oldest first.
    pub async fn links_of(&self, user_id: &str) -> Result<Vec<Link>> {
        let rows = self
            .db
            .query(&format!(
                "SELECT {LINK_COLUMNS} FROM signin_links l \
                 LEFT JOIN signin_providers p ON p.id = l.provider_id \
                 WHERE l.user_id = ? ORDER BY l.created_at, l.id"
            ))
            .bind(user_id.to_string())
            .fetch_all(&self.db)
            .await?;
        rows.iter().map(scan_link).collect()
    }

    /// Inserts `link` in `tx`. An outside account linked already (to anyone)
    /// is [`Error::LinkTaken`].
    pub async fn insert_link_on(tx: &mut db::Tx, link: &Link) -> Result<()> {
        let taken = tx
            .fetch_optional(
                tx.query("SELECT 1 FROM signin_links WHERE issuer = ? AND subject = ?")
                    .bind(link.issuer.clone())
                    .bind(link.subject.clone()),
            )
            .await?;
        if taken.is_some() {
            return Err(Error::LinkTaken);
        }
        let inserted = tx
            .execute(
                tx.query(
                    "INSERT INTO signin_links (id, user_id, provider_id, issuer, subject, email, \
                     username, created_at, last_used_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(link.id.clone())
                .bind(link.user_id.clone())
                .bind(link.provider_id.clone())
                .bind(link.issuer.clone())
                .bind(link.subject.clone())
                .bind(link.email.clone())
                .bind(link.username.clone())
                .bind(link.created_at.0)
                .bind(link.last_used_at.map(|t| t.0)),
            )
            .await;
        match inserted {
            // Two links of one account at once: the unique key decides.
            Err(e) if is_unique_violation(&e) => Err(Error::LinkTaken),
            Err(e) => Err(e.into()),
            Ok(_) => Ok(()),
        }
    }

    /// Inserts `link`.
    pub async fn insert_link(&self, link: &Link) -> Result<()> {
        let mut tx = self.db.begin().await?;
        Store::insert_link_on(&mut tx, link).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records a sign-in through link `id`, with what the provider sent now.
    pub async fn touch_link(
        &self,
        id: &str,
        email: Option<&str>,
        username: Option<&str>,
        at: Timestamp,
    ) -> Result<()> {
        self.db
            .query("UPDATE signin_links SET email = ?, username = ?, last_used_at = ? WHERE id = ?")
            .bind(email.map(str::to_string))
            .bind(username.map(str::to_string))
            .bind(at.0)
            .bind(id.to_string())
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

/// Deletes the waiting account `user_id` with every row that names it,
/// inside `tx`. The user row goes first and only while it still waits, so an
/// approval that got there first wins. False when the user does not wait.
pub(crate) async fn delete_pending_user_on(tx: &mut db::Tx, user_id: &str) -> Result<bool> {
    let n = tx
        .execute(
            tx.query("DELETE FROM users WHERE id = ? AND approval_requested_at IS NOT NULL")
                .bind(user_id.to_string()),
        )
        .await?;
    if n == 0 {
        return Ok(false);
    }
    // Tables with a foreign key to users cascade; these have none.
    for sql in [
        "DELETE FROM signin_links WHERE user_id = ?",
        "DELETE FROM access_grants WHERE principal_type = 'user' AND principal_id = ?",
        "DELETE FROM user_permissions WHERE user_id = ?",
        "DELETE FROM login_codes WHERE user_id = ?",
        "DELETE FROM credentials WHERE user_id = ?",
        "DELETE FROM passkeys WHERE user_id = ?",
        "DELETE FROM passkey_users WHERE user_id = ?",
        "DELETE FROM user_preferences WHERE user_id = ?",
        "DELETE FROM auth_sessions WHERE user_id = ?",
    ] {
        tx.execute(tx.query(sql).bind(user_id.to_string())).await?;
    }
    tx.announce(moss_platform::changes::Change::access());
    Ok(true)
}

/// The users with an outside account linked through provider `id`.
async fn linked_users_on(tx: &mut db::Tx, id: &str) -> Result<Vec<String>> {
    let rows = tx
        .fetch_all(
            tx.query("SELECT DISTINCT user_id FROM signin_links WHERE provider_id = ?")
                .bind(id.to_string()),
        )
        .await?;
    rows.iter().map(|row| Ok(row.get("user_id")?)).collect()
}

/// How many users have a link of provider `id` and no other way in that works
/// while the settings leave `open`: no password, no passkey, no link of another
/// provider.
async fn dependents_on(tx: &mut db::Tx, id: &str, open: &Open) -> Result<i64> {
    let row = tx
        .fetch_one(
            tx.query(
                "SELECT COUNT(DISTINCT l.user_id) AS n FROM signin_links l \
                 WHERE l.provider_id = ? \
                 AND NOT EXISTS (SELECT 1 FROM credentials c WHERE c.user_id = l.user_id \
                                 AND CAST(? AS BIGINT) = 1) \
                 AND NOT EXISTS (SELECT 1 FROM passkeys k WHERE k.user_id = l.user_id \
                                 AND k.rp_id = ?) \
                 AND NOT EXISTS (SELECT 1 FROM signin_links o \
                                 JOIN signin_providers p ON p.id = o.provider_id \
                                 WHERE o.user_id = l.user_id AND o.provider_id <> l.provider_id \
                                 AND p.enabled = ?)",
            )
            .bind(id.to_string())
            .bind(i64::from(open.password))
            .bind(open.passkey_host.clone().unwrap_or_default())
            .bind(true),
        )
        .await?;
    Ok(row.get("n")?)
}

fn scan_link(row: &Row) -> Result<Link> {
    Ok(Link {
        id: row.get("id")?,
        user_id: row.get("user_id")?,
        provider_id: row.get("provider_id")?,
        provider_label: row.get("provider_label")?,
        issuer: row.get("issuer")?,
        subject: row.get("subject")?,
        email: row.get("email")?,
        username: row.get("username")?,
        created_at: Timestamp(row.get("created_at")?),
        last_used_at: row.get::<Option<i64>>("last_used_at")?.map(Timestamp),
    })
}

/// The unique form of a label: lower case, trimmed.
pub fn label_key(label: &str) -> String {
    label.trim().to_lowercase()
}

fn is_unique_violation(err: &db::Error) -> bool {
    let message = err.to_string();
    message.contains("UNIQUE") || message.contains("duplicate key")
}

/// A unique violation the check before missed (two writes at once).
fn unique_error(err: db::Error) -> Error {
    if !is_unique_violation(&err) {
        return err.into();
    }
    if err.to_string().contains("issuer") {
        Error::IssuerTaken
    } else {
        Error::LabelTaken
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
