//! One KOWNIP_* setting: its description, the rules its value follows, and the
//! value in effect.

use std::fmt;

use super::Error;
use crate::timestamp::Duration;

/// How a setting's value is read and edited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingType {
    /// A whole number.
    Integer,
    /// Free text.
    #[default]
    Str,
    /// A Go duration such as `6h`.
    Duration,
    /// When something repeats: an interval such as `6h` or a cron schedule
    /// such as `0 3 * * *`.
    Schedule,
    /// One of a fixed list.
    Enum,
    /// A filesystem path.
    Path,
    /// A secret, readable but never writable.
    Secret,
}

impl SettingType {
    /// The wire name, as the settings API renders it.
    pub fn as_str(self) -> &'static str {
        match self {
            SettingType::Integer => "integer",
            SettingType::Str => "string",
            SettingType::Duration => "duration",
            SettingType::Schedule => "schedule",
            SettingType::Enum => "enum",
            SettingType::Path => "path",
            SettingType::Secret => "secret",
        }
    }
}

impl fmt::Display for SettingType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The layer an effective value came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A secret set through the settings API and stored in the database.
    Stored,
    /// Set through the settings API and kept in the settings file.
    File,
    /// Set in the process environment.
    Env,
    /// The registry default.
    Default,
}

impl Source {
    /// The wire name.
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Stored => "stored",
            Source::File => "file",
            Source::Env => "env",
            Source::Default => "default",
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One KOWNIP_* setting. The registry is the single list the settings API renders,
/// so adding a setting here adds it to the screen without a client release.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Setting {
    /// The environment variable name, derived from `name` by [`env_name`].
    pub key: String,
    /// The dotted registry key (`admin.settings.<page>.<name>`); the settings
    /// API accepts it as an alias of `key`, and admin search finds settings by
    /// it.
    pub name: String,
    /// The setting's short title.
    pub label: String,
    /// The admin settings page the setting belongs to.
    pub page: String,
    /// How the value is read and edited.
    pub setting_type: SettingType,
    /// The textual value used when neither a stored value nor the environment
    /// supplies one. `has_default` is false for a default computed from other
    /// settings (the database DSN and the transcode work dir).
    pub default: String,
    /// Whether `default` is a real registry default.
    pub has_default: bool,
    /// Whether the settings API may change it.
    pub writable: bool,
    /// Whether moss reads it once at start, so a change applies after a
    /// restart.
    pub startup: bool,
    /// Whether a settings screen hides it until the person asks for advanced
    /// settings.
    pub advanced: bool,
    /// Whether an empty value means the default, so a value stored or set
    /// before the empty choice was removed from `options` still loads.
    pub empty_means_default: bool,
    /// The smallest accepted value of an integer setting.
    pub min: i64,
    /// The largest accepted value, when it is above zero.
    pub max: i64,
    /// The accepted values of an enum setting.
    pub options: Vec<String>,
    /// Whether a schedule setting may be `manual`, meaning never on its own.
    pub allow_manual: bool,
    /// The one-line description shown beside the setting.
    pub description: String,
    /// How a value is checked beyond its type.
    pub rule: Rule,
    /// Whether a change needs a recent sign-in: it opens a way into accounts
    /// or hands out access, so a stolen session must not make it.
    pub recent_sign_in: bool,
    /// Whether the value is a folder that is stored in its canonical form.
    pub canonical_dir: bool,
}

/// How a setting's value is checked beyond its type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Rule {
    /// The type is the whole rule.
    #[default]
    Plain,
    /// Empty for off, an RFC 3339 time, or a duration from now.
    DebugUntil,
    /// An IANA zone name; empty means the host's zone.
    TimeZone,
    /// A URL people reach the server at; empty for none.
    PublicUrl,
    /// IP addresses and ranges.
    ProxyList,
    /// Text without the spaces around it.
    Trimmed,
    /// An absolute path; empty for none.
    AbsolutePath,
    /// A whole number: 0 for off, else at least this.
    ZeroOrAtLeast(i64),
}

/// One parsed setting value: `Integer` for integer settings, `Text` for every
/// other type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingValue {
    /// An integer setting's value.
    Integer(i64),
    /// Every other setting's value, in canonical text form.
    Text(String),
}

impl SettingValue {
    /// The integer, or zero for a text value.
    pub fn integer(&self) -> i64 {
        match self {
            SettingValue::Integer(n) => *n,
            SettingValue::Text(_) => 0,
        }
    }

    /// The text, or empty for an integer value.
    pub fn text(&self) -> &str {
        match self {
            SettingValue::Integer(_) => "",
            SettingValue::Text(s) => s,
        }
    }
}

/// One setting with the value in effect and where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The setting itself.
    pub setting: Setting,
    /// The value in effect.
    pub value: SettingValue,
    /// The layer the value came from.
    pub source: Source,
    /// Whether a secret is configured. Meaningless for a non-secret setting.
    pub set: bool,
    /// Whether the value in effect differs from the one the running process
    /// uses, so the change applies only after a restart.
    pub restart_required: bool,
}

impl Resolved {
    /// The environment variable name.
    pub fn key(&self) -> &str {
        &self.setting.key
    }
}

/// The environment variable name of a setting: `KOWNIP_` plus the dotted
/// registry name without its `admin.settings.` prefix, upper-cased, dots as
/// underscores. `admin.settings.playback.link_ttl` gives
/// `KOWNIP_PLAYBACK_LINK_TTL`. A secret also reads `<name>_FILE`.
pub fn env_name(name: &str) -> String {
    let short = name.strip_prefix("admin.settings.").unwrap_or(name);
    format!("KOWNIP_{}", short.to_ascii_uppercase().replace('.', "_"))
}

impl Setting {
    /// Validates `raw` as the setting's type and returns the canonical value.
    /// It applies the same rules as the configuration's own checks for that key.
    ///
    /// An error does not name the setting: a person reads it beside the field
    /// (see [`sentence`]), and a caller that reads an environment or a file adds
    /// the name. It is a sentence, or the end of one that starts with "must" or
    /// "is".
    pub fn parse(&self, raw: &str) -> Result<SettingValue, Error> {
        match self.setting_type {
            SettingType::Integer => {
                let n: i64 = raw
                    .parse()
                    .map_err(|_| Error::msg("must be a whole number"))?;
                if n < self.min {
                    return Err(Error::msg(format!("must be at least {}", self.min)));
                }
                if self.max > 0 && n > self.max {
                    return Err(Error::msg(format!("must be at most {}", self.max)));
                }
                if let Rule::ZeroOrAtLeast(least) = self.rule {
                    if n != 0 && n < least {
                        return Err(Error::msg(format!("must be 0 (off) or at least {least}")));
                    }
                }
                Ok(SettingValue::Integer(n))
            }
            SettingType::Duration => {
                let d =
                    Duration::parse(raw).map_err(|_| Error::msg("must be a time such as 6h"))?;
                if d.nanos() < 0 {
                    return Err(Error::msg("must not be negative"));
                }
                // For a duration, `min` counts seconds.
                if self.min > 0 && d.nanos() / 1_000_000_000 < self.min {
                    return Err(Error::msg(format!("must be at least {} seconds", self.min)));
                }
                Ok(SettingValue::Text(d.to_string()))
            }
            SettingType::Schedule => {
                let schedule =
                    crate::schedule::Schedule::parse(raw, self.allow_manual).map_err(Error::msg)?;
                Ok(SettingValue::Text(schedule.text()))
            }
            SettingType::Enum => {
                let mut value = raw;
                if value.is_empty() && self.empty_means_default {
                    value = &self.default;
                }
                if self.options.iter().any(|option| option == value) {
                    return Ok(SettingValue::Text(value.to_string()));
                }
                Err(Error::msg(format!(
                    "must be one of {}",
                    self.options.join(", ")
                )))
            }
            SettingType::Str | SettingType::Path => self.parse_text(raw),
            SettingType::Secret if self.writable => parse_secret(raw),
            SettingType::Secret => Err(Error::msg("is not writable")),
        }
    }

    /// Validates a text or path value by the setting's [`Rule`].
    fn parse_text(&self, raw: &str) -> Result<SettingValue, Error> {
        let text = match self.rule {
            // The second one is a rule of whole numbers, checked in `parse`.
            Rule::Plain | Rule::ZeroOrAtLeast(_) => raw.to_string(),
            Rule::DebugUntil => parse_debug_until(raw)?,
            Rule::TimeZone => {
                if !raw.trim().is_empty() {
                    crate::schedule::parse_zone(raw).map_err(Error::msg)?;
                }
                raw.trim().to_string()
            }
            Rule::PublicUrl if raw.trim().is_empty() => String::new(),
            Rule::PublicUrl => super::publicurl::PublicUrl::parse(raw)
                .map(|u| u.as_str())
                .map_err(|e| Error::msg(e.to_string()))?,
            Rule::ProxyList => crate::http::client_addr::parse_list(raw)
                .map(|nets| crate::http::client_addr::format_list(&nets))
                .map_err(Error::msg)?,
            Rule::Trimmed => raw.trim().to_string(),
            Rule::AbsolutePath => {
                let dir = raw.trim();
                if !dir.is_empty() && !std::path::Path::new(dir).is_absolute() {
                    return Err(Error::msg("must be an absolute path"));
                }
                dir.to_string()
            }
        };
        Ok(SettingValue::Text(text))
    }

    /// The stored/JSON form of `value`.
    pub fn format(&self, value: &SettingValue) -> String {
        match value {
            SettingValue::Integer(n) => n.to_string(),
            SettingValue::Text(s) => s.clone(),
        }
    }
}

/// A refusal `reason` (see [`Setting::parse`]) as a sentence for a person who
/// just typed the value: "must be at most 5" is "This must be at most 5."
pub fn sentence(reason: &str) -> String {
    let reason = reason.trim().trim_end_matches('.');
    let first = reason.split(' ').next().unwrap_or_default();
    let mut text = match first {
        "must" | "is" | "has" => format!("This {reason}"),
        _ => reason.to_string(),
    };
    if let Some(letter) = text.get(..1) {
        let letter = letter.to_uppercase();
        text.replace_range(..1, &letter);
    }
    text.push('.');
    text
}

/// Reads the debug logging window: empty for off, an RFC 3339 time in UTC, or
/// a duration from now. The canonical value is the RFC 3339 time, so a stored
/// duration does not restart the window at each boot.
fn parse_debug_until(raw: &str) -> Result<String, Error> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(String::new());
    }
    if let Some(at) = crate::timestamp::Timestamp::parse_rfc3339(raw) {
        return Ok(at.rfc3339());
    }
    match Duration::parse(raw) {
        Ok(d) if d.nanos() > 0 => Ok(crate::timestamp::Timestamp::now().add(d).rfc3339()),
        _ => Err(Error::msg(
            "must be empty, a UTC time such as 2026-01-02T15:04:05Z or a duration such as 1h",
        )),
    }
}

/// The longest secret a writable secret setting accepts.
const MAX_SECRET_LEN: usize = 512;

/// Validates a secret written through the settings API and returns it trimmed.
/// Errors name the rule, never the value.
fn parse_secret(raw: &str) -> Result<SettingValue, Error> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(Error::msg("must not be empty"));
    }
    if value.len() > MAX_SECRET_LEN {
        return Err(Error::msg(format!(
            "must be at most {MAX_SECRET_LEN} characters"
        )));
    }
    if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::msg("must not contain spaces or control characters"));
    }
    Ok(SettingValue::Text(value.to_string()))
}
