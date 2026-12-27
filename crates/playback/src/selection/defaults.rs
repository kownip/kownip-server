//! The server-wide track choices that apply when a request leaves them open.
//! Port of `internal/playback/selection/defaults.go`.

use std::sync::{Arc, RwLock};

use super::Preferences;

/// The server-wide track choices that apply when a request leaves them open.
/// The zero value is the built-in behaviour: no language preference, the
/// title's original language, else the container's default audio track,
/// subtitles off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Defaults {
    /// The audio language to prefer when the request names none. `""` and
    /// `"none"` mean no preference: the title's original language is first.
    pub audio_language: String,
    /// The language the title was made in, as its metadata writes it; empty
    /// when that is not known.
    pub original_language: String,
    /// Skips the container's default audio track when no preferred language
    /// matches, and takes the first track instead.
    pub audio_no_default_track: bool,
    /// The subtitle language used when the request names none. `""` and
    /// `"none"` mean no language.
    pub subtitle_language: String,
    /// `off`, `forced_only`, `foreign_only` or `always`, applied when the
    /// request leaves `subtitle_mode` out. `""` means off. `foreign_only` shows
    /// subtitles only when the chosen audio is not in `subtitle_language`.
    pub subtitle_mode: String,
}

impl Defaults {
    /// Fills in the open parts of `prefs` from these defaults. A request's own
    /// choice always wins: an omitted `subtitle_mode` takes the default mode,
    /// and a default language is used only when the request gave no languages
    /// for the same field.
    pub fn apply(&self, mut prefs: Preferences) -> Preferences {
        let language = self.audio_language_or_empty();
        if !language.is_empty() && prefs.audio_languages.is_empty() {
            prefs.audio_languages = vec![language];
        }
        if !prefs.subtitle_mode.is_empty() {
            return prefs;
        }
        prefs.subtitle_mode = match self.subtitle_mode.as_str() {
            "forced_only" => "forced",
            "always" => "on",
            "foreign_only" => "foreign_only",
            _ => "off",
        }
        .to_string();
        let language = self.subtitle_language_or_empty();
        if !language.is_empty() && prefs.subtitle_languages.is_empty() {
            prefs.subtitle_languages = vec![language];
        }
        prefs
    }

    fn audio_language_or_empty(&self) -> String {
        language_or_empty(&self.audio_language)
    }

    fn subtitle_language_or_empty(&self) -> String {
        language_or_empty(&self.subtitle_language)
    }
}

fn language_or_empty(language: &str) -> String {
    if language == "none" {
        String::new()
    } else {
        language.to_string()
    }
}

/// Keeps the server-wide defaults. A settings change replaces them while
/// requests keep running; each request reads one consistent copy.
#[derive(Debug, Clone, Default)]
pub struct DefaultsHolder {
    value: Arc<RwLock<Defaults>>,
}

impl DefaultsHolder {
    /// Returns a holder that starts with `defaults`.
    pub fn new(defaults: Defaults) -> DefaultsHolder {
        DefaultsHolder {
            value: Arc::new(RwLock::new(defaults)),
        }
    }

    /// Returns the current defaults.
    pub fn get(&self) -> Defaults {
        self.value.read().expect("selection: defaults lock").clone()
    }

    /// Replaces the defaults.
    pub fn set(&self, defaults: Defaults) {
        *self.value.write().expect("selection: defaults lock") = defaults;
    }
}
