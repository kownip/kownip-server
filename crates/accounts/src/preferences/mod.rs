//! Per-user preferences that follow a person across devices. moss stores each
//! one as a JSON document and returns it as it was saved; the client that owns
//! the document decides what is inside. Port of `internal/accounts/preferences`.
//!
//! Every key has a value shape that moss checks when it stores a document
//! ([`shapes`]), and a person's documents together are bounded
//! ([`MAX_USER_BYTES`]).

use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use thiserror::Error;

use moss_platform::api::{self, Expected, Got};
use moss_platform::changes::Change;
use moss_platform::db::{self, Db, DbRef};
use moss_platform::identity;
use moss_platform::timestamp::Timestamp;

mod shapes;
use shapes::Shape;

/// The most characters all of one user's preference documents may hold together.
pub const MAX_USER_BYTES: usize = 2 << 20;

/// The keys moss accepts.
pub mod keys {
    /// How the person wants subtitles drawn (KOW request 19).
    pub const SUBTITLE_STYLE: &str = "subtitle-style";
    /// The language playback picks first for audio.
    pub const AUDIO_LANGUAGE: &str = "audio-language";
    /// The language playback picks first for subtitles.
    pub const SUBTITLE_LANGUAGE: &str = "subtitle-language";
    /// How the client looks for this person.
    pub const APPEARANCE: &str = "appearance";
    /// The playback document.
    pub const PLAYBACK: &str = "playback";
    /// Library pins and the search results view.
    pub const BROWSE: &str = "browse";
    /// What each swipe across an episode row does.
    pub const SWIPE_ACTIONS: &str = "swipe-actions";
    /// The person's recent searches, newest first.
    pub const RECENT_SEARCHES: &str = "recent-searches";
    /// How the calendar page looks, and whether the person has it.
    pub const CALENDAR: &str = "calendar";
    /// What Home shows, and the order of its rows.
    pub const HOME: &str = "home";
    /// The badges on posters: which, in what order, where and how they look.
    pub const BADGES: &str = "badges";
    /// How the admin portal behaves for this person.
    pub const ADMIN_PORTAL: &str = "admin-portal";
}

const ITEM_SUBTITLE_PREFIX: &str = "item-subtitle-";
const SERIES_PLAYBACK_PREFIX: &str = "series-playback-";

/// One user setting in the registry.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// `user.settings.<page>.<name>`; also accepted as the preference key.
    pub name: &'static str,
    /// The preference key.
    pub key: &'static str,
    /// The label the settings screen shows.
    pub label: &'static str,
    /// The description the settings screen shows.
    pub description: &'static str,
    /// The client settings page that edits it.
    pub page: &'static str,
}

/// Every user setting. A new user setting is a new preference key plus an entry
/// here.
pub const REGISTRY: &[Setting] = &[
    Setting {
        name: "user.settings.subtitles.style",
        key: keys::SUBTITLE_STYLE,
        label: "Subtitle style",
        description: "How subtitles look: font, size, colour, outline and background.",
        page: "subtitles",
    },
    Setting {
        name: "user.settings.playback.audio_language",
        key: keys::AUDIO_LANGUAGE,
        label: "Default audio language",
        description: "The audio track language playback picks first.",
        page: "playback",
    },
    Setting {
        name: "user.settings.playback.subtitle_language",
        key: keys::SUBTITLE_LANGUAGE,
        label: "Default subtitle language",
        description: "The subtitle language playback picks first, or none.",
        page: "playback",
    },
    Setting {
        name: "user.settings.playback.autoplay_next_episode",
        key: keys::PLAYBACK,
        label: "Play next episode automatically",
        description: "The player starts the next episode when one ends.",
        page: "playback",
    },
    Setting {
        name: "user.settings.playback.seek_seconds",
        key: keys::PLAYBACK,
        label: "Seek interval",
        description: "How many seconds the skip buttons and double-tap jump.",
        page: "playback",
    },
    Setting {
        name: "user.settings.playback.quality",
        key: keys::PLAYBACK,
        label: "Preferred quality",
        description: "The quality a stream starts at.",
        page: "playback",
    },
    Setting {
        name: "user.settings.playback.hide_controls_seconds",
        key: keys::PLAYBACK,
        label: "Hide controls after",
        description: "How long the player's controls stay up when nothing moves.",
        page: "playback",
    },
    Setting {
        name: "user.settings.playback.skip_buttons",
        key: keys::PLAYBACK,
        label: "Skip intro button",
        description: "The player offers a button to skip an intro, recap or credits.",
        page: "playback",
    },
    Setting {
        name: "user.settings.playback.remember_volume",
        key: keys::PLAYBACK,
        label: "Remember volume",
        description: "Each title starts at the volume you last used on the device.",
        page: "playback",
    },
    Setting {
        name: "user.settings.appearance.scheme",
        key: keys::APPEARANCE,
        label: "Appearance",
        description: "The colour palette and how the app looks, on every device.",
        page: "appearance",
    },
];

/// Maps a registry name to its preference key; other keys pass through.
pub fn resolve(key: &str) -> String {
    for setting in REGISTRY {
        if setting.name == key {
            return setting.key.to_string();
        }
    }
    key.to_string()
}

/// The largest document accepted for `key` and its shape, or `None` for a key
/// moss does not know.
fn spec(key: &str) -> Option<(usize, Shape)> {
    Some(match key {
        keys::SUBTITLE_STYLE => (2 << 10, Shape::SubtitleStyle),
        keys::AUDIO_LANGUAGE | keys::SUBTITLE_LANGUAGE => (64, Shape::Language),
        keys::APPEARANCE => (512, Shape::Appearance),
        keys::PLAYBACK => (1 << 10, Shape::Playback),
        keys::BROWSE => (16 << 10, Shape::Browse),
        keys::SWIPE_ACTIONS => (256, Shape::SwipeActions),
        keys::RECENT_SEARCHES => (16 << 10, Shape::RecentSearches),
        keys::CALENDAR => (256, Shape::Calendar),
        keys::HOME => (32 << 10, Shape::Home),
        keys::BADGES => (512, Shape::Badges),
        keys::ADMIN_PORTAL => (16 << 10, Shape::AdminPortal),
        _ => {
            if key
                .strip_prefix(ITEM_SUBTITLE_PREFIX)
                .is_some_and(valid_suffix)
            {
                return Some((256, Shape::ItemSubtitle));
            }
            if key
                .strip_prefix(SERIES_PLAYBACK_PREFIX)
                .is_some_and(valid_suffix)
            {
                return Some((256, Shape::SeriesPlayback));
            }
            return None;
        }
    })
}

fn valid_suffix(rest: &str) -> bool {
    (1..=128).contains(&rest.len())
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A preferences error.
#[derive(Debug, Error)]
pub enum Error {
    /// The user stored nothing under a key.
    #[error("preference not found")]
    NotFound,
    /// The user's documents would pass [`MAX_USER_BYTES`].
    #[error("the preferences of one user may hold {MAX_USER_BYTES} characters")]
    TooMuch,
    /// The database failed.
    #[error(transparent)]
    Db(#[from] db::Error),
}

/// The result of a preferences operation.
pub type Result<T> = std::result::Result<T, Error>;

/// One stored preference.
#[derive(Debug, Clone)]
pub struct Entry {
    /// The user the preference belongs to.
    pub user_id: String,
    /// The preference key.
    pub key: String,
    /// The stored document.
    pub value: String,
    /// When it was last written.
    pub updated_at: Timestamp,
}

/// What [`Store::list_for_admin`] read.
#[derive(Debug, Clone)]
pub struct AdminListing {
    /// The stored documents, by key.
    pub items: Vec<Entry>,
    /// How many per-title documents the user stored.
    pub title_count: i64,
}

/// Reads and writes the `user_preferences` table.
#[derive(Clone)]
pub struct Store {
    conn: Db,
    now: std::sync::Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl Store {
    /// A store. `now` may be `None`, which uses the system clock.
    pub fn new(
        conn: Db,
        now: Option<std::sync::Arc<dyn Fn() -> Timestamp + Send + Sync>>,
    ) -> Store {
        Store {
            conn,
            now: now.unwrap_or_else(|| std::sync::Arc::new(Timestamp::now)),
        }
    }

    /// Stores `value` for the user and key, replacing what was there, and
    /// tells the user's other devices. The documents of one user may not pass
    /// [`MAX_USER_BYTES`] characters together (this one replacing its old
    /// self): [`Error::TooMuch`] otherwise, and nothing is stored. The check
    /// and the write are one statement.
    pub async fn put(&self, user_id: &str, key: &str, value: &str) -> Result<()> {
        let changed = self
            .conn
            .query(
                "INSERT INTO user_preferences (user_id, key, value, updated_at) \
                 SELECT ?, ?, ?, ? WHERE (SELECT COALESCE(SUM(LENGTH(value)), 0) \
                 FROM user_preferences WHERE user_id = ? AND key <> ?) + ? <= ? \
                 ON CONFLICT (user_id, key) DO UPDATE SET value = excluded.value, \
                 updated_at = excluded.updated_at",
            )
            .bind(user_id.to_string())
            .bind(key.to_string())
            .bind(value.to_string())
            .bind((self.now)().0)
            .bind(user_id.to_string())
            .bind(key.to_string())
            .bind(value.chars().count() as i64)
            .bind(MAX_USER_BYTES as i64)
            .execute(&self.conn)
            .await?;
        if changed == 0 {
            return Err(Error::TooMuch);
        }
        self.conn.announce(vec![Change::preference(user_id, key)]);
        Ok(())
    }

    /// What the user stored under `key`, or [`Error::NotFound`].
    pub async fn get(&self, user_id: &str, key: &str) -> Result<Entry> {
        self.get_on(&mut DbRef::Db(&self.conn), user_id, key).await
    }

    /// As [`Store::get`], on one held connection.
    pub(crate) async fn get_on(
        &self,
        db: &mut DbRef<'_>,
        user_id: &str,
        key: &str,
    ) -> Result<Entry> {
        let row = db
            .query("SELECT value, updated_at FROM user_preferences WHERE user_id = ? AND key = ?")
            .bind(user_id.to_string())
            .bind(key.to_string())
            .fetch_optional_on(db)
            .await?;
        let Some(row) = row else {
            return Err(Error::NotFound);
        };
        Ok(Entry {
            user_id: user_id.to_string(),
            key: key.to_string(),
            value: row.get("value")?,
            updated_at: Timestamp(row.get("updated_at")?),
        })
    }

    /// What the user stored under each of `keys`, in one statement. A key with
    /// nothing stored is absent from the result, as [`Store::get`] would answer
    /// `NotFound` for it (profile P7).
    pub async fn get_many(
        &self,
        user_id: &str,
        keys: &[&str],
    ) -> Result<std::collections::BTreeMap<String, String>> {
        self.get_many_on(&mut DbRef::Db(&self.conn), user_id, keys)
            .await
    }

    /// As [`Store::get_many`], on one held connection.
    pub async fn get_many_on(
        &self,
        db: &mut DbRef<'_>,
        user_id: &str,
        keys: &[&str],
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let mut out = std::collections::BTreeMap::new();
        if keys.is_empty() {
            return Ok(out);
        }
        let marks = std::iter::repeat_n("?", keys.len())
            .collect::<Vec<_>>()
            .join(", ");
        let query = format!(
            "SELECT key, value FROM user_preferences WHERE user_id = ? AND key IN ({marks})"
        );
        let mut builder = db.query(&query).bind(user_id.to_string());
        for key in keys {
            builder = builder.bind((*key).to_string());
        }
        let rows = builder.fetch_all_on(db).await?;
        for row in &rows {
            out.insert(row.get("key")?, row.get("value")?);
        }
        Ok(out)
    }

    /// What the user stored, by key, for an administrator's view. It leaves
    /// out the recent searches (private) and the per-title keys
    /// (`item-subtitle-*`, `series-playback-*`); `title_count` counts those.
    pub async fn list_for_admin(&self, user_id: &str) -> Result<AdminListing> {
        let rows = self
            .conn
            .query(
                "SELECT key, value, updated_at FROM user_preferences WHERE user_id = ? \
                 AND key <> ? AND key NOT LIKE ? AND key NOT LIKE ? ORDER BY key",
            )
            .bind(user_id.to_string())
            .bind(keys::RECENT_SEARCHES.to_string())
            .bind(format!("{ITEM_SUBTITLE_PREFIX}%"))
            .bind(format!("{SERIES_PLAYBACK_PREFIX}%"))
            .fetch_all(&self.conn)
            .await?;
        let mut items = Vec::with_capacity(rows.len());
        for row in &rows {
            items.push(Entry {
                user_id: user_id.to_string(),
                key: row.get("key")?,
                value: row.get("value")?,
                updated_at: Timestamp(row.get("updated_at")?),
            });
        }
        let count = self
            .conn
            .query(
                "SELECT COUNT(*) AS n FROM user_preferences WHERE user_id = ? \
                 AND (key LIKE ? OR key LIKE ?)",
            )
            .bind(user_id.to_string())
            .bind(format!("{ITEM_SUBTITLE_PREFIX}%"))
            .bind(format!("{SERIES_PLAYBACK_PREFIX}%"))
            .fetch_one(&self.conn)
            .await?;
        Ok(AdminListing {
            items,
            title_count: count.get("n")?,
        })
    }

    /// Removes what the user stored under `key` and tells the user's other
    /// devices. Deleting nothing is not an error and tells nobody.
    pub async fn delete(&self, user_id: &str, key: &str) -> Result<()> {
        let removed = self
            .conn
            .query("DELETE FROM user_preferences WHERE user_id = ? AND key = ?")
            .bind(user_id.to_string())
            .bind(key.to_string())
            .execute(&self.conn)
            .await?;
        if removed > 0 {
            self.conn.announce(vec![Change::preference(user_id, key)]);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct PutBody {
    value: Option<Box<RawValue>>,
}

#[derive(Serialize)]
struct PreferenceResponse<'a> {
    key: &'a str,
    value: &'a RawValue,
    updated_at: Timestamp,
}

#[derive(Serialize)]
struct SettingJson<'a> {
    name: &'a str,
    key: &'a str,
    label: &'a str,
    description: &'a str,
    page: &'a str,
    set: bool,
}

#[derive(Serialize)]
struct SettingsResponse<'a> {
    items: Vec<SettingJson<'a>>,
}

/// The size limit and shape of `key`, or a 404 `unknown_preference`.
fn known(key: &str) -> std::result::Result<(usize, Shape), api::Failure> {
    let key = resolve(key);
    spec(&key).ok_or_else(|| {
        api::Failure::Api(api::error(
            crate::codes::UNKNOWN_PREFERENCE,
            format!("no preference named {key:?}"),
        ))
    })
}

/// Checks a document: within the size limit, a JSON object, with a whole-number
/// `version` of at least 1, and the fields of the key's shape.
fn validate(value: &str, limit: usize, shape: Shape) -> std::result::Result<(), api::Failure> {
    if value.is_empty() {
        return Err(api::Failure::Api(value_required()));
    }
    if value.len() > limit {
        return Err(api::Failure::Api(
            api::Invalid::new("value", api::Expected::Object, api::Got::TooLong)
                .max(limit)
                .error(
                    crate::codes::INVALID_PREFERENCE,
                    format!("value exceeds {limit} bytes"),
                ),
        ));
    }
    let parsed: std::result::Result<serde_json::Value, _> = serde_json::from_str(value);
    let object = match parsed {
        Ok(serde_json::Value::Object(object)) => object,
        _ => {
            return Err(api::Failure::Api(
                api::Invalid::new("value", api::Expected::Object, api::Got::Invalid).error(
                    crate::codes::INVALID_PREFERENCE,
                    "value must be a JSON object",
                ),
            ))
        }
    };
    // The raw text, so "1" (a string) and 1.5 are refused as well as 0.
    let version_ok = match object.get("version") {
        Some(serde_json::Value::Number(number)) => number.as_i64().is_some_and(|v| v >= 1),
        _ => false,
    };
    if !version_ok {
        return Err(api::Failure::Api(
            api::Invalid::new("value.version", api::Expected::Integer, api::Got::Invalid)
                .min(1)
                .error(
                    crate::codes::INVALID_PREFERENCE,
                    "value must have a whole-number version of at least 1",
                ),
        ));
    }
    shape.check(&object).map_err(api::Failure::Api)
}

/// A 400 `invalid_preference` for an empty or missing value.
fn value_required() -> api::Error {
    api::Invalid::new("value", api::Expected::Object, api::Got::Missing)
        .error(crate::codes::INVALID_PREFERENCE, "value is required")
}

/// Removes insignificant whitespace from a JSON document, keeping key order and
/// the escapes of the original bytes, as Go's `json.Compact` does.
fn compact(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escaped = false;
    for &byte in bytes {
        if in_string {
            out.push(byte as char);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => {
                in_string = true;
                out.push('"');
            }
            b' ' | b'\t' | b'\n' | b'\r' => {}
            _ => out.push(byte as char),
        }
    }
    out
}

/// The preferences handler over one store.
pub struct Handler {
    store: Store,
}

impl Handler {
    /// A handler over `store`.
    pub fn new(store: Store) -> Handler {
        Handler { store }
    }

    /// The store, for other features that read preferences.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// GET `/api/v1/me/preferences/{key}`.
    pub async fn get(
        &self,
        user: &identity::User,
        key: &str,
    ) -> std::result::Result<Response, api::Failure> {
        let key = resolve(key);
        known(&key)?;
        let entry = match self.store.get(&user.id, &key).await {
            Ok(entry) => entry,
            Err(Error::NotFound) => {
                return Err(api::Failure::Api(api::error(
                    crate::codes::NO_PREFERENCE,
                    format!("nothing stored for {key:?}"),
                )))
            }
            Err(e) => return Err(api::Failure::internal(e)),
        };
        let raw = RawValue::from_string(entry.value)
            .map_err(|e| api::Failure::internal(PreferenceJsonError(e.to_string())))?;
        Ok(api::write_json(
            StatusCode::OK,
            &PreferenceResponse {
                key: &key,
                value: &raw,
                updated_at: entry.updated_at,
            },
        ))
    }

    /// PUT `/api/v1/me/preferences/{key}`.
    pub async fn put(
        &self,
        user: &identity::User,
        key: &str,
        body: Vec<u8>,
    ) -> std::result::Result<Response, api::Failure> {
        let key = resolve(key);
        let (limit, shape) = known(&key)?;
        let body: PutBody = decode(body)?;
        let value = body
            .value
            .ok_or_else(|| api::Failure::Api(value_required()))?;
        validate(value.get(), limit, shape)?;
        let compacted = compact(value.get());
        match self.store.put(&user.id, &key, &compacted).await {
            Ok(()) => {}
            Err(Error::TooMuch) => {
                return Err(api::Failure::Api(
                    api::Invalid::new("value", Expected::Object, Got::TooLong)
                        .max(MAX_USER_BYTES)
                        .error(
                            crate::codes::INVALID_PREFERENCE,
                            format!(
                                "the preferences of one user may hold {MAX_USER_BYTES} characters"
                            ),
                        ),
                ))
            }
            Err(e) => return Err(api::Failure::internal(e)),
        }
        let entry = self
            .store
            .get(&user.id, &key)
            .await
            .map_err(api::Failure::internal)?;
        let raw = RawValue::from_string(entry.value)
            .map_err(|e| api::Failure::internal(PreferenceJsonError(e.to_string())))?;
        Ok(api::write_json(
            StatusCode::OK,
            &PreferenceResponse {
                key: &key,
                value: &raw,
                updated_at: entry.updated_at,
            },
        ))
    }

    /// DELETE `/api/v1/me/preferences/{key}`.
    pub async fn delete(
        &self,
        user: &identity::User,
        key: &str,
    ) -> std::result::Result<Response, api::Failure> {
        let key = resolve(key);
        known(&key)?;
        self.store
            .delete(&user.id, &key)
            .await
            .map_err(api::Failure::internal)?;
        let mut response = Response::new(axum::body::Body::empty());
        *response.status_mut() = StatusCode::NO_CONTENT;
        Ok(response)
    }

    /// GET `/api/v1/me/settings`.
    pub async fn list_settings(
        &self,
        user: &identity::User,
    ) -> std::result::Result<Response, api::Failure> {
        let mut items = Vec::with_capacity(REGISTRY.len());
        for setting in REGISTRY {
            let set = match self.store.get(&user.id, setting.key).await {
                Ok(_) => true,
                Err(Error::NotFound) => false,
                Err(e) => return Err(api::Failure::internal(e)),
            };
            items.push(SettingJson {
                name: setting.name,
                key: setting.key,
                label: setting.label,
                description: setting.description,
                page: setting.page,
                set,
            });
        }
        Ok(api::write_json(StatusCode::OK, &SettingsResponse { items }))
    }
}

/// A preference document that would not parse back.
#[derive(Debug, Error)]
#[error("preferences: stored value: {0}")]
struct PreferenceJsonError(String);

fn decode<T: serde::de::DeserializeOwned>(body: Vec<u8>) -> std::result::Result<T, api::Failure> {
    let text = std::str::from_utf8(&body)
        .map_err(|e| api::Failure::Api(api::malformed_body(format!("invalid JSON body: {e}"))))?;
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let mut unknown: Option<String> = None;
    let value: T = serde_ignored::deserialize(&mut deserializer, |path| {
        if unknown.is_none() {
            unknown = Some(path.to_string());
        }
    })
    .map_err(|e| api::Failure::Api(api::malformed_body(format!("invalid JSON body: {e}"))))?;
    if let Some(path) = unknown {
        return Err(api::Failure::Api(api::unknown_field(path)));
    }
    Ok(value)
}

#[cfg(test)]
mod shape_tests;
#[cfg(test)]
mod tests;
