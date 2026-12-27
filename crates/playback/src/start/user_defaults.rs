//! The signed-in user's saved track choices, layered between the server
//! defaults and the request. Port of `internal/playback/start/user_defaults.go`.

use async_trait::async_trait;
use serde::Deserialize;

use super::Service;
use crate::selection::Defaults;
use moss_accounts::preferences as userprefs;
use moss_platform::languagecode;
use moss_vodengine::{MediaInfo, TRACK_AUDIO};

/// Reads the stored preference documents of a user. `Ok(None)` from [`get`]
/// means nothing is stored under `key`.
///
/// [`get_many`] exists so a request path can read several keys in one
/// statement; the default asks `get` once per key, which is what a test double
/// wants.
///
/// [`get`]: UserPreferences::get
/// [`get_many`]: UserPreferences::get_many
#[async_trait]
pub trait UserPreferences: Send + Sync {
    /// The stored document, if any.
    async fn get(&self, user_id: &str, key: &str) -> Result<Option<Vec<u8>>, String>;

    /// The stored documents of `keys`, keyed like the request. Keys with
    /// nothing stored are absent.
    async fn get_many(
        &self,
        user_id: &str,
        keys: &[&str],
    ) -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
        let mut out = std::collections::BTreeMap::new();
        for key in keys {
            if let Some(raw) = self.get(user_id, key).await? {
                out.insert((*key).to_string(), raw);
            }
        }
        Ok(out)
    }

    /// As [`UserPreferences::get_many`], on one held connection (handoff O34).
    /// The default asks [`UserPreferences::get_many`], which a test double can
    /// serve without a database.
    async fn get_many_on(
        &self,
        _db: &mut moss_platform::db::DbRef<'_>,
        user_id: &str,
        keys: &[&str],
    ) -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
        self.get_many(user_id, keys).await
    }
}

/// Adapts the per-user preference store to [`UserPreferences`].
pub struct StoredPreferences {
    store: std::sync::Arc<userprefs::Store>,
}

impl StoredPreferences {
    /// Wraps the preferences store.
    pub fn new(store: std::sync::Arc<userprefs::Store>) -> StoredPreferences {
        StoredPreferences { store }
    }
}

#[async_trait]
impl UserPreferences for StoredPreferences {
    async fn get(&self, user_id: &str, key: &str) -> Result<Option<Vec<u8>>, String> {
        match self.store.get(user_id, key).await {
            Ok(entry) => Ok(Some(entry.value.into_bytes())),
            Err(userprefs::Error::NotFound) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// One statement for the whole set (profile P7). The values are the same
    /// bytes [`UserPreferences::get`] answers.
    async fn get_many(
        &self,
        user_id: &str,
        keys: &[&str],
    ) -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
        let stored = self
            .store
            .get_many(user_id, keys)
            .await
            .map_err(|e| e.to_string())?;
        Ok(stored
            .into_iter()
            .map(|(key, value)| (key, value.into_bytes()))
            .collect())
    }

    /// The same one statement, on the connection the request path holds.
    async fn get_many_on(
        &self,
        db: &mut moss_platform::db::DbRef<'_>,
        user_id: &str,
        keys: &[&str],
    ) -> Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
        let stored = self
            .store
            .get_many_on(db, user_id, keys)
            .await
            .map_err(|e| e.to_string())?;
        Ok(stored
            .into_iter()
            .map(|(key, value)| (key, value.into_bytes()))
            .collect())
    }
}

/// The longest language name taken from a stored document.
const MAX_LANGUAGE_LEN: usize = 32;

/// The stored language that means the language the title was made in.
const ORIGINAL_LANGUAGE: &str = "original";

/// The part of the user's playback document moss reads. Every other field
/// belongs to the clients.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PlaybackDocument {
    version: Option<i64>,
    audio: Option<AudioDocument>,
    subtitles: Option<SubtitleDocument>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AudioDocument {
    language: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SubtitleDocument {
    mode: Option<String>,
    language: Option<String>,
}

/// The shape of the audio-language and subtitle-language keys:
/// `{"version": 1, "language": "<code>"}`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LanguageDocument {
    version: Option<i64>,
    language: Option<String>,
}

/// The track choices one person saved. An empty field is not set, so the server
/// default applies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UserChoices {
    audio_language: String,
    subtitle_mode: String,
    subtitle_language: String,
}

impl Service {
    /// Reads the signed-in user's saved choices. The playback document wins
    /// field by field; the audio-language and subtitle-language keys fill in
    /// the languages it leaves out. A document that cannot be read or is
    /// malformed is ignored, so it never fails a playback. With no signed-in
    /// user, or no store, there are no choices.
    ///
    /// The three keys are read in one statement (profile P7); the answers are
    /// the three reads it replaces.
    pub(crate) async fn user_choices(&self, held: &mut super::Held, user_id: &str) -> UserChoices {
        let mut choices = UserChoices::default();
        let Some(prefs) = &self.prefs else {
            return choices;
        };
        if user_id.is_empty() {
            return choices;
        }

        let keys = [
            userprefs::keys::PLAYBACK,
            userprefs::keys::AUDIO_LANGUAGE,
            userprefs::keys::SUBTITLE_LANGUAGE,
        ];
        let stored = match held.prefs_get_many(prefs.as_ref(), user_id, &keys).await {
            Ok(stored) => stored,
            Err(e) => {
                // The three reads this replaces failed one at a time and each
                // wrote its own line; the same lines are written here.
                for key in keys {
                    self.ignore_preference(key, &e);
                }
                return choices;
            }
        };

        let mut document = PlaybackDocument::default();
        if self.decode_preference(&stored, userprefs::keys::PLAYBACK, &mut document) {
            match document.check() {
                Err(e) => self.ignore_preference(userprefs::keys::PLAYBACK, &e),
                Ok(()) => choices = document.choices(),
            }
        }
        if choices.audio_language.is_empty() {
            choices.audio_language =
                self.language_preference(&stored, userprefs::keys::AUDIO_LANGUAGE);
        }
        if choices.subtitle_language.is_empty() {
            choices.subtitle_language =
                self.language_preference(&stored, userprefs::keys::SUBTITLE_LANGUAGE);
        }
        choices
    }

    /// Overrides only the languages explicitly set for this series. A subtitle
    /// language opts in to subtitles; an explicit playback request still wins.
    pub(crate) async fn series_choices(
        &self,
        held: &mut super::Held,
        user_id: &str,
        series_id: &str,
    ) -> UserChoices {
        let mut choices = UserChoices::default();
        let Some(prefs) = &self.prefs else {
            return choices;
        };
        if user_id.is_empty() || series_id.is_empty() {
            return choices;
        }
        let key = format!("series-playback-{series_id}");
        let mut document = SeriesDocument::default();
        if !self
            .read_preference(held, prefs, user_id, &key, &mut document)
            .await
        {
            return choices;
        }
        if document.version != Some(1) {
            return choices;
        }
        if let Some(language) = &document.audio_language {
            if valid_language(language) {
                choices.audio_language = language.clone();
            }
        }
        if let Some(language) = &document.subtitle_language {
            if valid_language(language) {
                choices.subtitle_language = language.clone();
                choices.subtitle_mode = "always".to_string();
            }
        }
        choices
    }

    /// Returns the language of a legacy language key, or `""` when it is absent
    /// or unusable.
    fn language_preference(
        &self,
        stored: &std::collections::BTreeMap<String, Vec<u8>>,
        key: &str,
    ) -> String {
        let mut document = LanguageDocument::default();
        if !self.decode_preference(stored, key, &mut document) {
            return String::new();
        }
        let valid = document.version.is_some_and(|v| v >= 1)
            && document
                .language
                .as_ref()
                .is_some_and(|language| valid_language(language));
        if !valid {
            self.ignore_preference(key, "not a version and language document");
            return String::new();
        }
        document.language.unwrap_or_default()
    }

    /// Decodes the stored document under `key` into `value`. It reports false
    /// when nothing is stored, or when the document cannot be decoded.
    fn decode_preference<T: serde::de::DeserializeOwned>(
        &self,
        stored: &std::collections::BTreeMap<String, Vec<u8>>,
        key: &str,
        target: &mut T,
    ) -> bool {
        let raw = stored.get(key).map(Vec::as_slice);
        self.decode_into(raw, key, target)
    }

    /// Decodes `raw` — the bytes stored under `key` — into `value`.
    fn decode_into<T: serde::de::DeserializeOwned>(
        &self,
        raw: Option<&[u8]>,
        key: &str,
        target: &mut T,
    ) -> bool {
        let Some(raw) = raw else {
            return false;
        };
        // The error text is not logged: it can quote part of the stored
        // document.
        match serde_json::from_slice(raw) {
            Ok(value) => {
                *target = value;
                true
            }
            Err(_) => {
                self.ignore_preference(key, "malformed document");
                false
            }
        }
    }

    /// Decodes the stored document under `key` into `value`. It reports false
    /// when nothing is stored, or when the document cannot be read or decoded.
    async fn read_preference<T: serde::de::DeserializeOwned>(
        &self,
        held: &mut super::Held,
        prefs: &std::sync::Arc<dyn UserPreferences>,
        user_id: &str,
        key: &str,
        target: &mut T,
    ) -> bool {
        let raw = match held.prefs_get(prefs.as_ref(), user_id, key).await {
            Ok(Some(raw)) => raw,
            Ok(None) => return false,
            Err(e) => {
                self.ignore_preference(key, &e);
                return false;
            }
        };
        self.decode_into(Some(raw.as_slice()), key, target)
    }

    /// Logs a stored document that playback does not use.
    fn ignore_preference(&self, key: &str, error: &str) {
        tracing::warn!(key, error, "playback: ignoring stored preference");
    }
}

/// The series document: `{"version":1,"audioLanguage":"…","subtitleLanguage":"…"}`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SeriesDocument {
    version: Option<i64>,
    #[serde(rename = "audioLanguage")]
    audio_language: Option<String>,
    #[serde(rename = "subtitleLanguage")]
    subtitle_language: Option<String>,
}

impl UserChoices {
    /// Returns `defaults` with the saved choices in place of the server
    /// defaults. `original` is the title's original language, which `defaults`
    /// holds. For the audio it is what applies with no language at all, so it
    /// takes away the server's. When the title's language is not known it is
    /// that of `info`'s default audio track for the subtitles.
    pub(crate) fn overlay(&self, mut defaults: Defaults, info: &MediaInfo) -> Defaults {
        if !self.audio_language.is_empty() {
            defaults.audio_language = match self.audio_language.as_str() {
                ORIGINAL_LANGUAGE => "none".to_string(),
                language => language.to_string(),
            };
        }
        if !self.subtitle_mode.is_empty() {
            defaults.subtitle_mode = self.subtitle_mode.clone();
        }
        if !self.subtitle_language.is_empty() {
            defaults.subtitle_language =
                resolve_original(&self.subtitle_language, &defaults.original_language, info);
        }
        defaults
    }
}

fn resolve_original(language: &str, original: &str, info: &MediaInfo) -> String {
    if language != ORIGINAL_LANGUAGE {
        return language.to_string();
    }
    // The code this file writes it with, so a subtitle in it is found.
    let codes = languagecode::spoken_as(original);
    let in_file = |code: &&String| {
        let mut languages = info
            .tracks
            .iter()
            .map(|t| languagecode::normalize(&t.language));
        languages.any(|language| language == **code)
    };
    if let Some(code) = codes.iter().find(in_file).or(codes.first()) {
        return code.clone();
    }
    for track in &info.tracks {
        if track.track_type == TRACK_AUDIO && track.default && !track.language.is_empty() {
            return track.language.clone();
        }
    }
    "none".to_string()
}

impl PlaybackDocument {
    /// Reports why a playback document cannot be used, or `Ok(())`. Its version
    /// must be at least 1, and each field moss reads must have a valid value.
    fn check(&self) -> Result<(), String> {
        if !self.version.is_some_and(|version| version >= 1) {
            return Err("version must be a whole number of at least 1".to_string());
        }
        if let Some(audio) = &self.audio {
            if let Some(language) = &audio.language {
                if !valid_language(language) {
                    return Err("audio.language is not a language".to_string());
                }
            }
        }
        if let Some(subtitles) = &self.subtitles {
            if let Some(mode) = &subtitles.mode {
                match mode.as_str() {
                    "off" | "foreign_only" | "always" => {}
                    _ => {
                        return Err("subtitles.mode is not off, foreign_only or always".to_string())
                    }
                }
            }
            if let Some(language) = &subtitles.language {
                if !valid_language(language) {
                    return Err("subtitles.language is not a language".to_string());
                }
            }
        }
        Ok(())
    }

    /// Returns the fields of a checked document.
    fn choices(&self) -> UserChoices {
        let mut choices = UserChoices::default();
        if let Some(audio) = &self.audio {
            if let Some(language) = &audio.language {
                choices.audio_language = language.clone();
            }
        }
        if let Some(subtitles) = &self.subtitles {
            if let Some(mode) = &subtitles.mode {
                choices.subtitle_mode = mode.clone();
            }
            if let Some(language) = &subtitles.language {
                choices.subtitle_language = language.clone();
            }
        }
        choices
    }
}

fn valid_language(language: &str) -> bool {
    let trimmed = language.trim();
    !trimmed.is_empty() && trimmed.chars().count() <= MAX_LANGUAGE_LEN
}
