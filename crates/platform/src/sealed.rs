//! Secrets sealed at rest: indexer API keys, download-client passwords and
//! the client secrets of sign-in providers are stored encrypted
//! (AES-256-GCM), with a key that is not in the database. A copy of the
//! database alone (a backup, a stolen file, a Postgres dump) then holds no
//! usable key or password.
//!
//! The key is 32 random bytes in `<data dir>/secret.key` (hex, mode 0600),
//! created on the first start. A sealed value is text:
//! `sealed:v1:` + base64url(nonce ‖ ciphertext ‖ tag). The row it belongs to
//! (`table/id`) is the associated data, so a sealed value copied into
//! another row does not open. A value without the prefix is a plain value
//! from before sealing; [`reseal_all`] seals those once at start.

use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use aws_lc_rs::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use thiserror::Error;

use super::secrets::Secret;

/// The key file's name in the data directory.
pub const KEY_FILE: &str = "secret.key";

/// The prefix of a sealed value.
pub const PREFIX: &str = "sealed:v1:";

const KEY_LEN: usize = 32;

/// A sealing failure. No variant carries a secret or the key.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum SealError {
    /// The key file could not be read or written.
    #[error("secret key {path}: {message}")]
    KeyFile {
        /// The key file.
        path: String,
        /// What went wrong.
        message: String,
    },
    /// The key file is there but is not a key (empty, not hex, or not
    /// 32 bytes). `sealed` is whether the database holds secrets sealed
    /// with the key it should hold: the advice differs.
    #[error("{}", damaged_text(path, message, *sealed))]
    KeyDamaged {
        /// The key file.
        path: String,
        /// What is wrong with it.
        message: String,
        /// Whether sealed secrets need the lost key.
        sealed: bool,
    },
    /// No key file, while the database holds sealed secrets: they cannot be
    /// opened.
    #[error(
        "secret key {path} is missing, but the database holds secrets sealed with it; \
         restore the key file that belongs to this database"
    )]
    KeyMissing {
        /// The key file.
        path: String,
    },
    /// A sealed value does not open with this key: another database's key,
    /// or a damaged value.
    #[error(
        "the stored secret of {row} does not open with this secret key; \
         restore the key file that belongs to this database, or enter the secret again"
    )]
    WrongKey {
        /// `table/id`.
        row: String,
    },
    /// Sealed values exist and not one opens: the key file is not the one
    /// of this database.
    #[error(
        "no stored secret opens with this secret key ({row} does not open, nor any other); \
         the key file is not the one of this database: restore the key file that belongs \
         to it"
    )]
    NoneOpens {
        /// The first `table/id` that did not open.
        row: String,
    },
    /// No key is loaded on this database handle.
    #[error("no secret key is loaded, so secrets cannot be stored or read")]
    NoKey,
}

fn damaged_text(path: &str, message: &str, sealed: bool) -> String {
    if sealed {
        format!(
            "secret key {path} is damaged ({message}), and the database holds secrets \
             sealed with it; restore the key file from a backup"
        )
    } else {
        format!(
            "secret key {path} is damaged ({message}); no secret is sealed with it yet, \
             so delete the file and start kownip again to create a new key"
        )
    }
}

/// The key that seals and opens secrets.
pub struct SealingKey {
    key: LessSafeKey,
}

impl std::fmt::Debug for SealingKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SealingKey([redacted])")
    }
}

impl SealingKey {
    /// A key from 32 bytes.
    pub fn from_bytes(bytes: &[u8; KEY_LEN]) -> SealingKey {
        let unbound = UnboundKey::new(&AES_256_GCM, bytes).expect("a 32-byte AES-256 key");
        SealingKey {
            key: LessSafeKey::new(unbound),
        }
    }

    /// A new random key.
    pub fn generate() -> SealingKey {
        SealingKey::from_bytes(&super::random::bytes::<KEY_LEN>())
    }

    /// `secret` sealed for the row `row` (`table/id`). An empty secret
    /// stays empty: it means "not set", which the API shows anyway.
    pub fn seal(&self, row: &str, secret: &Secret) -> String {
        if !secret.is_set() {
            return String::new();
        }
        let nonce_bytes = super::random::bytes::<NONCE_LEN>();
        let mut buf = secret.reveal().as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(row.as_bytes()),
                &mut buf,
            )
            .expect("AES-GCM sealing of a short value");
        let mut out = Vec::with_capacity(NONCE_LEN + buf.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&buf);
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(out))
    }

    /// The secret in the stored text of row `row`: a sealed value opened,
    /// a plain one (from before sealing) as it is.
    pub fn open(&self, row: &str, stored: &str) -> Result<Secret, SealError> {
        let Some(body) = stored.strip_prefix(PREFIX) else {
            return Ok(Secret::new(stored));
        };
        let wrong = || SealError::WrongKey {
            row: row.to_string(),
        };
        let raw = URL_SAFE_NO_PAD.decode(body).map_err(|_| wrong())?;
        if raw.len() < NONCE_LEN {
            return Err(wrong());
        }
        let (nonce, sealed) = raw.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| wrong())?;
        let mut buf = sealed.to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(row.as_bytes()), &mut buf)
            .map_err(|_| wrong())?;
        let text = std::str::from_utf8(plain).map_err(|_| wrong())?;
        Ok(Secret::new(text))
    }
}

/// Whether `stored` is a sealed value.
pub fn is_sealed(stored: &str) -> bool {
    stored.starts_with(PREFIX)
}

/// The key file of the data directory `data_dir`.
pub fn key_path(data_dir: &Path) -> PathBuf {
    data_dir.join(KEY_FILE)
}

/// Reads the key file at `path`; `None` when there is none.
pub fn read_key(path: &Path) -> Result<Option<SealingKey>, SealError> {
    let fail = |message: String| SealError::KeyFile {
        path: path.display().to_string(),
        message,
    };
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(e.to_string())),
    };
    let damaged = |message: String| SealError::KeyDamaged {
        path: path.display().to_string(),
        message,
        sealed: false,
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(damaged("empty".into()));
    }
    let bytes = hex::decode(text).map_err(|_| damaged("not hex".into()))?;
    let bytes: [u8; KEY_LEN] = bytes
        .try_into()
        .map_err(|_| damaged(format!("not {KEY_LEN} bytes")))?;
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.permissions().mode() & 0o077 != 0 {
            tracing::warn!(
                path = %path.display(),
                "secret key: the file can be read by other users; set its mode to 0600"
            );
        }
    }
    Ok(Some(SealingKey::from_bytes(&bytes)))
}

/// Writes a new random key to `path` (mode 0600; never over an existing
/// file) and returns it.
///
/// The key is written whole to a temporary file beside it, flushed to disk,
/// then linked into place (a link never replaces an existing file) and the
/// directory flushed. A crash leaves either no key file or a complete one,
/// never an empty or partial key (at worst a stray temporary file).
pub fn create_key(path: &Path) -> Result<SealingKey, SealError> {
    let fail = |message: String| SealError::KeyFile {
        path: path.display().to_string(),
        message,
    };
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let name = path
        .file_name()
        .ok_or_else(|| fail("not a file path".into()))?
        .to_string_lossy();
    let temp = dir.join(format!(
        ".{name}.{}.tmp",
        hex::encode(super::random::bytes::<8>())
    ));
    let bytes = super::random::bytes::<KEY_LEN>();
    let written = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        file.write_all(format!("{}\n", hex::encode(bytes)).as_bytes())?;
        file.sync_all()?;
        std::fs::hard_link(&temp, path)
    })();
    let _ = std::fs::remove_file(&temp);
    written.map_err(|e| fail(e.to_string()))?;
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| fail(format!("flushing the folder: {e}")))?;
    Ok(SealingKey::from_bytes(&bytes))
}

/// One table whose `secret` column is sealed.
struct SealedTable {
    name: &'static str,
}

/// The tables with a sealed `secret` column, keyed by `id`.
const TABLES: [SealedTable; 3] = [
    SealedTable { name: "indexers" },
    SealedTable {
        name: "download_clients",
    },
    SealedTable {
        name: "signin_providers",
    },
];

/// The associated data of a row: `table/id`.
pub fn row_label(table: &str, id: &str) -> String {
    format!("{table}/{id}")
}

/// Whether any row of the sealed tables holds a sealed value.
async fn any_sealed(db: &super::db::Db) -> Result<bool, String> {
    for table in TABLES {
        let rows = db
            .query(&format!("SELECT secret FROM {}", table.name))
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
        for row in rows {
            let secret: String = row.get("secret").map_err(|e| e.to_string())?;
            if is_sealed(&secret) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Loads the key of `data_dir` (creating it on the first start) and puts it
/// on `db`, then seals every plain secret left from before sealing. When
/// sealed values exist and none opens, the key file is the wrong one and
/// the start stops ([`SealError::NoneOpens`]): running on would lose every
/// secret. One damaged value (or one copied from another row) does not
/// stop it: that row is logged and shows as needing its secret again.
pub async fn install(db: &super::db::Db, data_dir: &Path) -> Result<(), String> {
    let path = key_path(data_dir);
    let read = match read_key(&path) {
        Err(SealError::KeyDamaged { path, message, .. }) => Err(SealError::KeyDamaged {
            path,
            message,
            sealed: any_sealed(db).await?,
        }),
        read => read,
    };
    let key = match read.map_err(|e| e.to_string())? {
        Some(key) => key,
        None => {
            if any_sealed(db).await? {
                return Err(SealError::KeyMissing {
                    path: path.display().to_string(),
                }
                .to_string());
            }
            create_key(&path).map_err(|e| e.to_string())?
        }
    };
    db.set_sealing_key(key);
    let sealed = reseal_all(db).await?;
    if sealed > 0 {
        tracing::info!(count = sealed, "secrets: sealed the stored plain secrets");
    }
    Ok(())
}

/// Seals every plain secret in the sealed tables with `db`'s key and checks
/// the sealed ones: an error when some exist and none opens, a warning for
/// each one that does not open. Returns how many were sealed. Running it
/// again seals nothing.
pub async fn reseal_all(db: &super::db::Db) -> Result<usize, String> {
    let key = db
        .sealing_key()
        .ok_or_else(|| SealError::NoKey.to_string())?;
    let mut count = 0;
    let mut opened = 0;
    let mut unreadable: Vec<String> = Vec::new();
    for table in TABLES {
        let rows = db
            .query(&format!("SELECT id, secret FROM {}", table.name))
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
        for row in rows {
            let id: String = row.get("id").map_err(|e| e.to_string())?;
            let stored: String = row.get("secret").map_err(|e| e.to_string())?;
            let label = row_label(table.name, &id);
            if is_sealed(&stored) {
                match key.open(&label, &stored) {
                    Ok(_) => opened += 1,
                    Err(_) => unreadable.push(label),
                }
                continue;
            }
            if stored.is_empty() {
                continue;
            }
            let sealed = key.seal(&label, &Secret::new(stored.clone()));
            // Only a row still holding the plain value is changed, so a
            // secret replaced meanwhile is not overwritten.
            db.query(&format!(
                "UPDATE {} SET secret = ? WHERE id = ? AND secret = ?",
                table.name
            ))
            .bind(sealed)
            .bind(id)
            .bind(stored)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
            count += 1;
        }
    }
    if let Some(first) = unreadable.first() {
        if opened == 0 {
            return Err(SealError::NoneOpens { row: first.clone() }.to_string());
        }
        for row in &unreadable {
            tracing::warn!(
                row = %row,
                "secrets: the stored secret does not open (damaged, or copied from another \
                 row); it shows as needing to be entered again"
            );
        }
    }
    Ok(count)
}

#[cfg(test)]
#[path = "sealed_tests.rs"]
mod tests;
