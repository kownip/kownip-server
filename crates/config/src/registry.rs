//! The KOWNIP_* settings registry and the three-layer resolution (stored, then
//! environment, then default). Port of `internal/platform/config/settings.go`.

use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

use crate::load::{
    Config, DEFAULT_PLAYBACK_LINK_TTL, DEFAULT_SABNZBD_CATEGORIES, DEFAULT_TASK_AGE_AFTER,
};
use moss_platform::config::{
    env_name, jellyfin, nfs, tls, Error, Resolved, Rule, Setting, SettingType, SettingValue,
    Settings, SigninArtwork, SigninMethods, Source, DEFAULT_AUTH_SESSION_MAX_AGE,
    DEFAULT_AUTH_SESSION_TTL,
};
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Duration;

/// A type a [`Config`] field is shown and set as.
trait FieldValue: Sized + 'static {
    /// The value as the settings API has it.
    fn show(self) -> SettingValue;
    /// The field value of a checked setting value.
    fn read(value: &SettingValue) -> Self;
}

impl FieldValue for i64 {
    fn show(self) -> SettingValue {
        SettingValue::Integer(self)
    }
    fn read(value: &SettingValue) -> i64 {
        value.integer()
    }
}

impl FieldValue for String {
    fn show(self) -> SettingValue {
        SettingValue::Text(self)
    }
    fn read(value: &SettingValue) -> String {
        value.text().to_string()
    }
}

impl FieldValue for bool {
    fn show(self) -> SettingValue {
        SettingValue::Text(self.to_string())
    }
    fn read(value: &SettingValue) -> bool {
        value.text() == "true"
    }
}

impl FieldValue for Duration {
    fn show(self) -> SettingValue {
        SettingValue::Text(self.to_string())
    }
    fn read(value: &SettingValue) -> Duration {
        // Setting::parse already checked it.
        Duration::parse(value.text()).unwrap_or_default()
    }
}

/// Where a setting's value is in [`Config`].
struct Field<V: 'static> {
    get: fn(&Config) -> V,
    /// Only a writable setting has one.
    set: Option<fn(&mut Config, V)>,
}

/// A registry entry's field, whatever its type.
trait Access: Send + Sync {
    /// The value in `cfg`; empty text for a secret.
    fn show(&self, cfg: &Config) -> SettingValue;
    /// Sets the field of a writable setting to a checked value.
    fn apply(&self, cfg: &mut Config, value: &SettingValue);
    /// The secret in `cfg`; an empty one when the setting is not a secret.
    fn secret(&self, cfg: &Config) -> Secret;
}

impl<V: FieldValue> Access for Field<V> {
    fn show(&self, cfg: &Config) -> SettingValue {
        (self.get)(cfg).show()
    }
    fn apply(&self, cfg: &mut Config, value: &SettingValue) {
        if let Some(set) = self.set {
            set(cfg, V::read(value));
        }
    }
    fn secret(&self, _cfg: &Config) -> Secret {
        Secret::default()
    }
}

impl Access for Field<Secret> {
    fn show(&self, _cfg: &Config) -> SettingValue {
        SettingValue::Text(String::new())
    }
    fn apply(&self, cfg: &mut Config, value: &SettingValue) {
        if let Some(set) = self.set {
            set(cfg, Secret::new(value.text()));
        }
    }
    fn secret(&self, cfg: &Config) -> Secret {
        (self.get)(cfg)
    }
}

/// A setting and where its value is in [`Config`].
struct Entry {
    setting: Setting,
    field: Box<dyn Access>,
}

/// An [`Entry`] being described. The getter is an argument and the setter
/// comes with [`Draft::writable`], so a setting that is not wired to [`Config`]
/// does not compile.
struct Draft<V: 'static> {
    setting: Setting,
    field: Field<V>,
}

impl<V> From<Draft<V>> for Entry
where
    Field<V>: Access,
{
    fn from(draft: Draft<V>) -> Entry {
        Entry {
            setting: draft.setting,
            field: Box::new(draft.field),
        }
    }
}

fn draft<V>(
    name: &str,
    label: &str,
    page: &str,
    setting_type: SettingType,
    description: &str,
    get: fn(&Config) -> V,
) -> Draft<V> {
    Draft {
        setting: Setting {
            key: env_name(name),
            name: name.to_string(),
            label: label.to_string(),
            page: page.to_string(),
            setting_type,
            description: description.to_string(),
            ..Setting::default()
        },
        field: Field { get, set: None },
    }
}

/// A text, path, schedule or enum setting.
fn text(
    name: &str,
    label: &str,
    page: &str,
    setting_type: SettingType,
    description: &str,
    get: fn(&Config) -> String,
) -> Draft<String> {
    draft(name, label, page, setting_type, description, get)
}

/// A whole number.
fn int(
    name: &str,
    label: &str,
    page: &str,
    description: &str,
    get: fn(&Config) -> i64,
) -> Draft<i64> {
    draft(name, label, page, SettingType::Integer, description, get)
}

/// An enum of `true` and `false`.
fn flag(
    name: &str,
    label: &str,
    page: &str,
    description: &str,
    get: fn(&Config) -> bool,
) -> Draft<bool> {
    draft(name, label, page, SettingType::Enum, description, get).options(&["true", "false"])
}

/// A duration.
fn duration(
    name: &str,
    label: &str,
    page: &str,
    description: &str,
    get: fn(&Config) -> Duration,
) -> Draft<Duration> {
    draft(name, label, page, SettingType::Duration, description, get)
}

/// A secret.
fn secret(
    name: &str,
    label: &str,
    page: &str,
    description: &str,
    get: fn(&Config) -> Secret,
) -> Draft<Secret> {
    draft(name, label, page, SettingType::Secret, description, get)
}

impl<V> Draft<V> {
    fn default_value(mut self, value: &str) -> Draft<V> {
        self.setting.default = value.to_string();
        self.setting.has_default = true;
        self
    }

    fn allow_manual(mut self) -> Draft<V> {
        self.setting.allow_manual = true;
        self
    }

    fn writable(mut self, set: fn(&mut Config, V)) -> Draft<V> {
        self.setting.writable = true;
        self.field.set = Some(set);
        self
    }

    fn startup(mut self) -> Draft<V> {
        self.setting.startup = true;
        self
    }

    fn advanced(mut self) -> Draft<V> {
        self.setting.advanced = true;
        self
    }

    fn min(mut self, value: i64) -> Draft<V> {
        self.setting.min = value;
        self
    }

    fn max(mut self, value: i64) -> Draft<V> {
        self.setting.max = value;
        self
    }

    fn options(mut self, values: &[&str]) -> Draft<V> {
        self.setting.options = values.iter().map(|v| (*v).to_string()).collect();
        self
    }

    fn empty_means_default(mut self) -> Draft<V> {
        self.setting.empty_means_default = true;
        self
    }

    /// Marks a setting that opens a way into accounts or hands out access, so a
    /// stolen session must not change it.
    fn recent_sign_in(mut self) -> Draft<V> {
        self.setting.recent_sign_in = true;
        self
    }

    fn canonical_dir(mut self) -> Draft<V> {
        self.setting.canonical_dir = true;
        self
    }

    fn rule(mut self, rule: Rule) -> Draft<V> {
        self.setting.rule = rule;
        self
    }
}

/// `d`, or `default` when it is zero.
fn or_default(d: Duration, default: Duration) -> Duration {
    if d.nanos() == 0 {
        default
    } else {
        d
    }
}

macro_rules! entries {
    ($($draft:expr),* $(,)?) => { vec![$(Entry::from($draft)),*] };
}

/// The longest minimum age: 30 days.
const MAX_MINIMUM_AGE_MINUTES: i64 = 30 * 24 * 60;
/// The longest retention: about 27 years, more than Usenet has.
const MAX_RETENTION_DAYS: i64 = 10_000;
/// The largest size limit: 10 TB.
const MAX_RELEASE_SIZE_MB: i64 = 10_000_000;
/// The shortest RSS sync interval an indexer is asked at.
const MIN_RSS_INTERVAL_MINUTES: i64 = 10;
/// The longest RSS sync interval: one day.
const MAX_RSS_INTERVAL_MINUTES: i64 = 24 * 60;

/// The registry, in display order.
static REGISTRY: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    entries![
        text(
            "admin.settings.server.http_addr",
            "Listen Address",
            "server",
            SettingType::Str,
            "The address the server listens on.",
            |c| c.http_addr.clone(),
        )
        .default_value("127.0.0.1:8080")
        .advanced(),
        text(
            "admin.settings.server.data_dir",
            "Data Directory",
            "server",
            SettingType::Path,
            "The directory for the database, artwork and transcoded segments.",
            |c| c.data_dir.clone(),
        )
        .default_value("data")
        .advanced(),
        text(
            "admin.settings.server.config",
            "Settings File",
            "server",
            SettingType::Path,
            "The file that holds the settings changed in the admin portal; defaults to <data dir>/settings.toml.",
            |c| c.settings_file.clone(),
        )
        .advanced(),
        text(
            "admin.settings.server.web_dir",
            "Web App Directory",
            "server",
            SettingType::Path,
            "The built web app to serve at /app/. Empty serves no web app. Set at start-up only.",
            |c| c.web_dir.clone(),
        )
        .startup()
        // kownip serves the files in it.
        .recent_sign_in()
        .writable(|c, v| c.web_dir = v)
        .default_value("")
        .advanced(),
        text(
            "admin.settings.server.db_driver",
            "Database Driver",
            "server",
            SettingType::Enum,
            "The database driver.",
            |c| c.db_driver.clone(),
        )
        .default_value("sqlite")
        .options(&["sqlite", "postgres"])
        .advanced(),
        text(
            "admin.settings.server.db_dsn",
            "Database Connection",
            "server",
            SettingType::Str,
            "The database connection string; defaults to <data dir>/moss.db for SQLite.",
            |c| c.db_dsn.clone(),
        )
        .advanced(),
        text(
            "admin.settings.server.log_level",
            "Log Level",
            "server",
            SettingType::Enum,
            "The process log level.",
            |c| c.log_level.clone(),
        )
        .default_value("info")
        .options(&["debug", "info", "warn", "error"])
        .advanced()
        .writable(|c, v| c.log_level = v),
        text(
            "admin.settings.server.log_dir",
            "Log Folder",
            "server",
            SettingType::Path,
            "The folder for the text log moss.log (10 MB per file, 5 files); defaults to <data dir>/logs. Set in the environment only.",
            |c| c.log_dir.clone(),
        )
        .advanced(),
        flag(
            "admin.settings.logs.stderr",
            "Log to Stderr",
            "logs",
            "Whether log lines also go to stderr, for docker logs and journald.",
            |c| c.logs_stderr,
        )
        .default_value("true")
        .advanced()
        .writable(|c, v| c.logs_stderr = v),
        int(
            "admin.settings.logs.max_size_mb",
            "Stored Log Size",
            "logs",
            "The largest size of the stored log (logs.db) in MB. Over it, the oldest rows are deleted, lowest priority first. Job logs have their own limits and do not count.",
            |c| c.logs_max_size_mb,
        )
        .default_value("256")
        .min(1)
        .advanced()
        .writable(|c, v| c.logs_max_size_mb = v),
        duration(
            "admin.settings.logs.max_age_low",
            "Debug Log Age",
            "logs",
            "Debug rows older than this are deleted from the stored log.",
            |c| c.logs_max_age_low,
        )
        .default_value("48h0m0s")
        .advanced()
        .writable(|c, v| c.logs_max_age_low = v),
        duration(
            "admin.settings.logs.max_age_normal",
            "Normal Log Age",
            "logs",
            "Normal-priority rows and request lines older than this are deleted from the stored log.",
            |c| c.logs_max_age_normal,
        )
        .default_value("336h0m0s")
        .advanced()
        .writable(|c, v| c.logs_max_age_normal = v),
        duration(
            "admin.settings.logs.max_age_high",
            "Warning Log Age",
            "logs",
            "Warnings, errors and panics older than this are deleted from the stored log.",
            |c| c.logs_max_age_high,
        )
        .default_value("2160h0m0s")
        .advanced()
        .writable(|c, v| c.logs_max_age_high = v),
        text(
            "admin.settings.logs.debug_until",
            "Debug Logging Until",
            "logs",
            SettingType::Str,
            "Debug lines go to the stored log and moss.log until this time (RFC 3339). A duration such as 1h means that long from now. Empty turns it off; it turns off by itself when the time passes.",
            |c| c.logs_debug_until.clone(),
        )
        .rule(Rule::DebugUntil)
        .default_value("")
        .writable(|c, v| c.logs_debug_until = v),
        int(
            "admin.settings.transcode.segment_duration_ms",
            "Segment Length",
            "transcode",
            "The transcoded segment length in milliseconds; 0 uses kownip's default.",
            |c| c.segment_duration_ms as i64,
        )
        .startup()
        .writable(|c, v| c.segment_duration_ms = v.max(0) as u64)
        .default_value("0")
        .advanced(),
        duration(
            "admin.settings.playback.link_ttl",
            "Playback Link Lifetime",
            "playback",
            "How long a signed playback link stays valid, as a duration such as 6h.",
            |c| or_default(c.playback_link_ttl, DEFAULT_PLAYBACK_LINK_TTL),
        )
        .default_value("6h")
        .advanced()
        .writable(|c, v| c.playback_link_ttl = or_default(v, DEFAULT_PLAYBACK_LINK_TTL)),
        text(
            "admin.settings.playback.subtitle_default_language",
            "Default Subtitle Language",
            "playback",
            SettingType::Str,
            "ISO 639-1 language for subtitles when a playback request does not choose; none for no language. A request's own languages win.",
            |c| c.subtitle_default_language.clone(),
        )
        .default_value("none")
        .writable(|c, v| c.subtitle_default_language = v),
        text(
            "admin.settings.playback.subtitle_default_mode",
            "Default Subtitle Mode",
            "playback",
            SettingType::Enum,
            "When subtitles show by default: off; forced_only for forced subtitles in the audio language; foreign_only when the audio is not in the subtitle language; always. A request's own subtitle_mode wins.",
            |c| c.subtitle_default_mode.clone(),
        )
        .default_value("off")
        .options(&["off", "forced_only", "foreign_only", "always"])
        .writable(|c, v| c.subtitle_default_mode = v),
        text(
            "admin.settings.playback.audio_default_language",
            "Default Audio Language",
            "playback",
            SettingType::Str,
            "ISO 639-1 language for audio when a playback request names none; none starts a title in the language it was made in. A request's own languages win.",
            |c| c.audio_default_language.clone(),
        )
        .default_value("none")
        .writable(|c, v| c.audio_default_language = v),
        flag(
            "admin.settings.playback.audio_use_default_track",
            "Use the File's Default Audio Track",
            "playback",
            "When the file has neither a preferred language nor the title's original one, take the track the file marks as default (true) or the first audio track (false).",
            |c| c.audio_use_default_track,
        )
        .default_value("true")
        .writable(|c, v| c.audio_use_default_track = v),
        int(
            "admin.settings.playback.resume_min_percent",
            "Resume Minimum",
            "playback",
            "A title resumes only when its saved position is at least this percent of its length; 0 resumes any position.",
            |c| c.resume_min_percent,
        )
        .default_value("0")
        .min(0)
        .max(100)
        .writable(|c, v| c.resume_min_percent = v),
        int(
            "admin.settings.playback.resume_max_percent",
            "Watched Threshold",
            "playback",
            "A position at or above this percent of the length counts as watched.",
            |c| c.resume_max_percent,
        )
        .default_value("90")
        .min(1)
        .max(100)
        .writable(|c, v| c.resume_max_percent = v),
        flag(
            "admin.settings.playback.save_titles",
            "Save Titles on Devices",
            "playback",
            "People can save films and episodes in the kownip app on a phone or tablet and watch them without a connection. They can save only what they may watch. When off, saved titles stay on the device and new ones cannot be saved.",
            |c| c.save_titles,
        )
        .default_value("true")
        .writable(|c, v| c.save_titles = v),
        int(
            "admin.settings.playback.media_cache_bytes",
            "Media Cache Size",
            "playback",
            "The memory that kownip may use to keep media files ready between requests. When it is full, the files used least recently go first. A file that alone needs more is still played, and is the only one kept. Type a size such as 512M or 2G. Default 1G. Applies after a restart.",
            |c| c.media_cache_bytes,
        )
        .startup()
        .writable(|c, v| c.media_cache_bytes = v)
        .default_value("1073741824")
        .min(1)
        .advanced(),
        text(
            "admin.settings.server.name",
            "Server Name",
            "server",
            SettingType::Str,
            "The name of this server, shown on the admin dashboard. Empty for no name.",
            |c| c.server_name.clone(),
        )
        .default_value("")
        .writable(|c, v| c.server_name = v),
        flag(
            "admin.settings.local.discovery",
            "Let Apps Find This Server on the Local Network",
            "server",
            "Whether kownip answers when a kownip app on the same network searches for a server. The answer has the server's name, id and port, and only senders on a private network get one. kownip sends nothing by itself. In Docker, publish the UDP port too (-p 23976:23976/udp) or use host networking. A change applies at once.",
            |c| c.local_discovery,
        )
        .default_value("true")
        .writable(|c, v| c.local_discovery = v),
        int(
            "admin.settings.local.discovery_port",
            "Search Port",
            "server",
            "The UDP port on which kownip answers searching apps; 0 uses the number of the HTTP port. The apps ask on 23976 and on 8080. A change applies at once.",
            |c| i64::from(c.local_discovery_port),
        )
        .default_value("0")
        .max(65535)
        .advanced()
        .writable(|c, v| c.local_discovery_port = u16::try_from(v).unwrap_or(0)),
        text(
            "admin.settings.server.public_url",
            "Public URL",
            "server",
            SettingType::Str,
            "The address people use to reach this server, such as https://media.example.com. Passkeys and signing in to other apps need an https address with a host name (or localhost); an IP address cannot have passkeys. The kownip apps use an https address when they are away from home. Empty for none. A change applies at once.",
            |c| c.public_url.clone(),
        )
        .rule(Rule::PublicUrl)
        // Login code links, the passkey site and the OIDC issuer point at it.
        .recent_sign_in()
        .writable(|c, v| c.public_url = v)
        .default_value(""),
        text(
            "admin.settings.server.trusted_proxies",
            "Trusted Proxies",
            "server",
            SettingType::Str,
            "IP addresses or ranges (CIDR), one per line. The default trusts this computer (127.0.0.1 and ::1).",
            |c| c.trusted_proxies.clone(),
        )
        .rule(Rule::ProxyList)
        .default_value(moss_platform::http::client_addr::DEFAULT_TRUSTED_PROXIES)
        // Trusting every address lets a client make up its address and start
        // fresh sign-in limiter counts.
        .recent_sign_in()
        .writable(|c, v| c.trusted_proxies = v),
        flag(
            "admin.settings.server.tls",
            "HTTPS",
            "server",
            "Serve HTTPS and HTTP/2 on a port of its own, with your certificate. The HTTP port stays on. Browsers show a warning, and passkeys do not work, when the browser does not trust the certificate. Applies after a restart.",
            |c| c.tls,
        )
        .startup()
        .writable(|c, v| c.tls = v)
        .default_value("false"),
        int(
            "admin.settings.server.tls_port",
            "HTTPS Port",
            "server",
            "The port HTTPS uses. It must differ from the HTTP port. Applies after a restart.",
            |c| i64::from(c.tls_port),
        )
        .startup()
        .writable(|c, v| c.tls_port = u16::try_from(v).unwrap_or(tls::DEFAULT_PORT))
        .default_value("8443")
        .min(1)
        .max(65535),
        text(
            "admin.settings.server.tls_cert",
            "Certificate File",
            "server",
            SettingType::Path,
            "The full path of the certificate, a PEM file with the server's certificate first and the intermediate ones after it. kownip reads a renewed file within a minute. A new path applies after a restart.",
            |c| c.tls_cert.clone(),
        )
        .rule(Rule::AbsolutePath)
        .startup()
        .writable(|c, v| c.tls_cert = v)
        .default_value(""),
        text(
            "admin.settings.server.tls_key",
            "Private Key File",
            "server",
            SettingType::Path,
            "The full path of the certificate's private key, a PEM file without a password. kownip reads a renewed file within a minute. A new path applies after a restart.",
            |c| c.tls_key.clone(),
        )
        .rule(Rule::AbsolutePath)
        .startup()
        .writable(|c, v| c.tls_key = v)
        .default_value(""),
        flag(
            "admin.settings.server.tls_redirect",
            "Send HTTP to HTTPS",
            "server",
            "Answer requests on the HTTP port with a redirect to HTTPS. This computer and trusted proxies still use HTTP. Other apps with an http:// link to this server need a certificate they trust, or a new https:// link. File links (/x/, as in .strm files) stay on HTTP. While HTTPS is on, WebDAV (/dav) on the HTTP port is refused (403) with or without this setting, but a client that sends its WebDAV credentials before it is asked (rclone, Finder with saved credentials) has already sent them over HTTP when it gets the 403: change its address to https. A trusted proxy on another computer reaches this server over plain HTTP. No effect on redirects while HTTPS is off. Applies after a restart.",
            |c| c.tls_redirect,
        )
        .startup()
        // It decides whether the session cookie can cross plain HTTP.
        .recent_sign_in()
        .writable(|c, v| c.tls_redirect = v)
        .default_value("false"),
        secret(
            "admin.settings.metrics.token",
            "Metrics Token",
            "server",
            "A Prometheus server on another computer sends this token to read /metrics. Leave empty to allow only admins and this computer.",
            |c| c.metrics_token.clone(),
        )
        .writable(|c, v| c.metrics_token = v),
        text(
            "admin.settings.server.timezone",
            "Server Time Zone",
            "server",
            SettingType::Str,
            "The time zone cron schedules run in, as an IANA name such as Europe/London or America/New_York. Empty uses the host's zone.",
            |c| c.timezone.clone(),
        )
        .rule(Rule::TimeZone)
        .default_value(moss_platform::schedule::host_zone().name())
        .writable(|c, v| c.timezone = v),
        text(
            "admin.settings.libraries.default_scan_schedule",
            "Default Scan Schedule for New Libraries",
            "libraries",
            SettingType::Schedule,
            "When a new library is scanned automatically: every so often (30m, 6h) or on a cron schedule such as 0 3 * * *; manual means only when asked. Libraries that already exist keep their own schedule.",
            |c| c.library_scan_schedule.clone(),
        )
        .default_value("manual")
        .allow_manual()
        .writable(|c, v| c.library_scan_schedule = v),
        text(
            "admin.settings.media.dir",
            "Media Folder",
            "libraries",
            SettingType::Path,
            "The folder the folder browser opens at when you add a library, such as /media in a container. Empty opens at /. Set it to an absolute path to a folder that exists.",
            |c| c.media_dir.clone(),
        )
        .default_value("")
        .writable(|c, v| c.media_dir = v),
        text(
            "admin.settings.metadata.language",
            "Metadata Language",
            "metadata",
            SettingType::Str,
            "The language titles and overviews are fetched in, as a BCP 47 tag such as en-US. Both metadata servers use it; TVDB gets the matching three-letter code. Read at start; restart to change it.",
            |c| c.metadata_language.clone(),
        )
        .startup()
        .writable(|c, v| c.metadata_language = v)
        .default_value("en-US"),
        text(
            "admin.settings.metadata.country",
            "Metadata Country",
            "metadata",
            SettingType::Str,
            "The ISO 3166-1 country whose content rating titles are shown with, on either metadata server. Read at start; restart to change it.",
            |c| c.metadata_country.clone(),
        )
        .startup()
        .writable(|c, v| c.metadata_country = v)
        .default_value("US"),
        text(
            "admin.settings.transcode.ffmpeg_path",
            "ffmpeg Binary",
            "transcode",
            SettingType::Path,
            "The ffmpeg binary. Unset, kownip uses the ffmpeg on PATH; set it empty to disable transcoding.",
            |c| c.ffmpeg_path.clone(),
        )
        .startup()
        // kownip runs it.
        .recent_sign_in()
        .writable(|c, v| { c.ffmpeg_explicit = !v.is_empty(); c.ffmpeg_path = v; })
        .default_value("")
        .advanced(),
        text(
            "admin.settings.transcode.work_dir",
            "Transcode Work Directory",
            "transcode",
            SettingType::Path,
            "Where kownip keeps transcoded segments; defaults to <data dir>/transcode. kownip owns the contents and deletes them. Applies at the next restart.",
            |c| c.transcode_work_dir.clone(),
        )
        .writable(|c, v| c.transcode_work_dir = v),
        int(
            "admin.settings.transcode.cache_bytes",
            "Segment Cache Size",
            "transcode",
            "The most disk space that finished stream segments may use. Type a size such as 512M or 2G; 0 sets the limit automatically.",
            |c| c.transcode_cache_bytes,
        )
        .startup()
        .writable(|c, v| c.transcode_cache_bytes = v)
        .default_value("0")
        .min(0)
        .advanced(),
        text(
            "admin.settings.transcode.hwaccel",
            "Hardware Encoding",
            "transcode",
            SettingType::Enum,
            "The GPU backend streams are encoded with; none turns hardware encoding off. The admin portal offers the backends kownip found usable at the start (nvenc, amf, rkmpp and v4l2m2m are experimental). Applies to streams that start afterwards.",
            |c| if c.hw_accel.is_empty() { "none".to_string() } else { c.hw_accel.clone() },
        )
        .default_value("none")
        .options(&[
                "none",
                "videotoolbox",
                "qsv",
                "vaapi",
                "nvenc",
                "amf",
                "rkmpp",
                "v4l2m2m",
        ])
        .writable(|c, v| c.hw_accel = v),
        text(
            "admin.settings.transcode.hwaccel_device",
            "Hardware Device",
            "transcode",
            SettingType::Str,
            "The render node or GPU index, for example /dev/dri/renderD128; empty picks one. A new device is probed again in the background, and applies to streams that start afterwards.",
            |c| c.hw_accel_device.clone(),
        )
        .default_value("")
        .advanced()
        .writable(|c, v| c.hw_accel_device = v),
        text(
            "admin.settings.transcode.hwaccel_decode",
            "Hardware Decode",
            "transcode",
            SettingType::Enum,
            "Decode and scale on the GPU as well as encode. Only VideoToolbox does this today. Applies to streams that start afterwards.",
            |c| c.hw_accel_decode.clone(),
        )
        .default_value("off")
        .options(&["on", "off"])
        .advanced()
        .writable(|c, v| c.hw_accel_decode = v)
        .empty_means_default(),
        int(
            "admin.settings.transcode.hwaccel_max_sessions",
            "Hardware Sessions",
            "transcode",
            "Concurrent hardware encodes before kownip falls back to software; 0 means no limit. Applies to streams that start afterwards.",
            |c| c.hw_accel_max_sessions,
        )
        .default_value("0")
        .min(0)
        .advanced()
        .writable(|c, v| c.hw_accel_max_sessions = v),
        text(
            "admin.settings.transcode.hwaccel_prefer",
            "Prefer Hardware",
            "transcode",
            SettingType::Enum,
            "efficiency prefers hardware to save CPU; speed prefers whichever encodes fastest. Applies to streams that start afterwards.",
            |c| c.hw_accel_prefer.clone(),
        )
        .default_value("efficiency")
        .options(&["efficiency", "speed"])
        .advanced()
        .writable(|c, v| c.hw_accel_prefer = v)
        .empty_means_default(),
        int(
            "admin.settings.transcode.max_conversions",
            "Video Conversions at Once",
            "transcode",
            "How many videos the server converts at the same time. Automatic chooses the number from its memory and CPU cores. With no limit, the server can run out of memory.",
            |c| c.transcode_max_conversions,
        )
        .default_value("0")
        .min(-1)
        .writable(|c, v| c.transcode_max_conversions = v),
        int(
            "admin.settings.jobs.workers",
            "Task Workers",
            "jobs",
            "Background tasks (scan, probe, metadata) that run at once in total; 0 picks max(4, CPU cores).",
            |c| c.task_workers,
        )
        .default_value("0")
        .min(0)
        .writable(|c, v| c.task_workers = v),
        int(
            "admin.settings.jobs.disk_slots",
            "Disk Tasks at Once",
            "jobs",
            "Background tasks that read files (walk, probe) at once; 0 means 4.",
            |c| c.task_disk_slots,
        )
        .default_value("0")
        .min(0)
        .writable(|c, v| c.task_disk_slots = v),
        int(
            "admin.settings.jobs.cpu_slots",
            "CPU Tasks at Once",
            "jobs",
            "CPU-heavy background tasks at once; 0 picks max(1, CPU cores / 2).",
            |c| c.task_cpu_slots,
        )
        .default_value("0")
        .min(0)
        .advanced()
        .writable(|c, v| c.task_cpu_slots = v),
        int(
            "admin.settings.jobs.tmdb_slots",
            "Metadata Lookups at Once",
            "jobs",
            "Background tasks that call the metadata provider at once; 0 means 1.",
            |c| c.task_tmdb_slots,
        )
        .default_value("0")
        .min(0)
        .advanced()
        .writable(|c, v| c.task_tmdb_slots = v),
        duration(
            "admin.settings.jobs.age_after",
            "Background Task Aging",
            "jobs",
            "How long a background task may wait before it is ordered like normal work, so maintenance cannot starve. 0 means 6h.",
            |c| or_default(c.task_age_after, DEFAULT_TASK_AGE_AFTER),
        )
        .default_value("6h0m0s")
        .advanced()
        .writable(|c, v| c.task_age_after = or_default(v, DEFAULT_TASK_AGE_AFTER)),
        int(
            "admin.settings.jobs.keep",
            "Finished Jobs Kept",
            "jobs",
            "Newest finished jobs kept in the job history; older ones are deleted with their log.",
            |c| c.job_retention().0,
        )
        .default_value("200")
        .min(1)
        .advanced()
        .writable(|c, v| c.job_keep = v),
        duration(
            "admin.settings.jobs.max_age",
            "Job History Age",
            "jobs",
            "A finished job older than this is deleted with its log. 0 means 720h.",
            |c| c.job_retention().1,
        )
        .default_value("720h0m0s")
        .advanced()
        .writable(|c, v| c.job_max_age = v),
        duration(
            "admin.settings.jobs.log_max_age",
            "Job Log Age",
            "jobs",
            "Job log lines older than this are deleted, and never outlive the job history age. 0 means 168h.",
            // What was set; job_retention applies the cap.
            |c| if c.job_log_max_age.nanos() > 0 { c.job_log_max_age } else { c.job_retention().2 },
        )
        .default_value("168h0m0s")
        .advanced()
        .writable(|c, v| c.job_log_max_age = v),
        text(
            "admin.settings.metadata.changes_schedule",
            "Metadata Change Check Schedule",
            "metadata",
            SettingType::Schedule,
            "When kownip asks the metadata provider which titles changed and refreshes them: every so often (6h) or on a cron schedule such as 0 3 * * *, in the server time zone. An interval also runs at start when it is overdue; a missed cron time is skipped.",
            |c| c.changes_schedule().text(),
        )
        .default_value("24h0m0s")
        .writable(|c, v| c.metadata_changes_schedule = v),
        text(
            "admin.settings.metadata.sweep_schedule",
            "Stored Title Data Sweep Schedule",
            "metadata",
            SettingType::Schedule,
            "When kownip checks stored provider data for titles that are stale or gone: every so often (24h) or on a cron schedule such as 0 4 * * *, in the server time zone. An interval first runs a minute after start.",
            |c| c.sweep_schedule().text(),
        )
        .default_value("24h0m0s")
        .advanced()
        .writable(|c, v| c.metadata_sweep_schedule = v),
        text("admin.settings.metadata.stills", "Episode Stills", "metadata", SettingType::Enum, "Full-size episode stills, shown in episode details. off keeps only the small ones.",
            |c| c.metadata_stills.clone(),
        )
        .default_value("all").options(&["all", "off"]).advanced().writable(|c, v| c.metadata_stills = v),
        int("admin.settings.metadata.stills_max_size", "Episode Still Size Limit", "metadata", "The most space full-size stills may use, in GB. The least recently viewed go first. 0 means no limit.",
            |c| c.metadata_stills_max_size,
        )
        .default_value("0").advanced().writable(|c, v| c.metadata_stills_max_size = v),
        duration("admin.settings.metadata.stills_max_age", "Episode Still Age Limit", "metadata", "Full-size stills not viewed for this long are deleted, and downloaded again when someone opens them. 0 means keep them.",
            |c| c.metadata_stills_max_age,
        )
        .default_value("0s").advanced().writable(|c, v| c.metadata_stills_max_age = v),
        text("admin.settings.metadata.episodes_without_files", "Episodes Without Files", "metadata", SettingType::Enum, "keep lists every episode the provider knows, also the ones you do not have, and shows them as missing. off lists only the episodes that have a file, and switching to off deletes the details, stills and credits of the others.",
            |c| c.metadata_episodes_without_files.clone(),
        )
        .default_value("keep").options(&["keep", "off"]).writable(|c, v| c.metadata_episodes_without_files = v),
        text(
            "admin.settings.jobs.prune_schedule",
            "Job History Prune Schedule",
            "jobs",
            SettingType::Schedule,
            "When kownip deletes finished jobs, tasks and log lines that are past the history limits: every so often (1h) or on a cron schedule such as 30 * * * *, in the server time zone.",
            |c| c.prune_schedule().text(),
        )
        .default_value("1h0m0s")
        .advanced()
        .writable(|c, v| c.jobs_prune_schedule = v),
        text(
            "admin.settings.jobs.snapshot_schedule",
            "Database Snapshot Schedule",
            "jobs",
            SettingType::Schedule,
            "When kownip writes a copy of the database (SQLite only): every so often (24h) or on a cron schedule such as 0 4 * * *, in the server time zone. Pick a quiet hour. It cannot be turned off here. An interval first runs ten minutes after start.",
            |c| c.snapshot_schedule().text(),
        )
        .default_value("24h0m0s")
        .writable(|c, v| c.jobs_snapshot_schedule = v),
        flag(
            "admin.settings.segments.detect",
            "Intro and Credits Detection",
            "jobs",
            "Find intros and credits in episodes from their own audio and picture, so players can offer Skip intro and Skip credits. Files are read only in the quiet hours and never while someone is watching. Applies after a restart.",
            |c| !c.segments_detect_off,
        )
        .startup()
        .writable(|c, v| c.segments_detect_off = !v)
        .default_value("true"),
        text(
            "admin.settings.segments.quiet_hours",
            "Detection Quiet Hours",
            "jobs",
            SettingType::Str,
            "When intro and credits detection may read files, as HH:MM-HH:MM in the server time zone, for example 01:00-06:00 or 23:00-07:00. Empty means any time. Applies after a restart.",
            |c| c.segments_quiet_hours.clone(),
        )
        .startup()
        .writable(|c, v| c.segments_quiet_hours = v)
        .default_value(""),
        text(
            "admin.settings.segments.schedule",
            "Detection Schedule",
            "jobs",
            SettingType::Schedule,
            "How often kownip looks for episodes to detect intros and credits in: every so often (6h) or on a cron schedule such as 0 2 * * *, in the server time zone. Applies at once while detection is on.",
            |c| c.segments_schedule().text(),
        )
        .default_value("6h0m0s")
        .advanced()
        .writable(|c, v| c.segments_schedule = v),
        flag(
            "admin.settings.segments.new_anytime",
            "Detect New Episodes Right Away",
            "jobs",
            "Read the season of a newly added episode right away, outside the quiet hours, so its Skip intro button is there soon. Never while someone is watching. Applies after a restart.",
            |c| !c.segments_new_off,
        )
        .startup()
        .writable(|c, v| c.segments_new_off = !v)
        .default_value("true"),
        flag(
            "admin.settings.segments.introdb",
            "IntroDB Intros and Credits",
            "jobs",
            "Import intro and credits times from the IntroDB daily export (introdb.app, ODbL). kownip downloads one file a day and sends nothing about your library. Detection and admin edits come first; IntroDB times are used only where they fit the file. Applies after a restart.",
            |c| c.segments_introdb,
        )
        .startup()
        .writable(|c, v| c.segments_introdb = v)
        .default_value("false"),
        flag(
            "admin.settings.segments.theintrodb",
            "TheIntroDB Intros and Credits",
            "jobs",
            "Ask TheIntroDB (theintrodb.org) for intro and credits times. kownip sends the TMDB id, season, episode and file duration of each episode and movie in scope, so the service sees which titles you have. At most 20 requests per 10 seconds; answers are kept for 7 days (no data) or 30 days. Applies after a restart.",
            |c| c.segments_theintrodb,
        )
        .startup()
        .writable(|c, v| c.segments_theintrodb = v)
        .default_value("false"),
        flag(
            "admin.settings.segments.aniskip",
            "AniSkip Openings and Endings",
            "jobs",
            "Ask AniSkip (aniskip.com) for anime opening and ending times. kownip sends the MyAnimeList id and episode number, so the service sees which titles you have. Only episodes with a MyAnimeList id are asked. Applies after a restart.",
            |c| c.segments_aniskip,
        )
        .startup()
        .writable(|c, v| c.segments_aniskip = v)
        .default_value("false"),
        flag(
            "admin.settings.segments.trust_community",
            "Skip Detection Where Community Times Fit",
            "jobs",
            "Read only three episodes per season where a community source already has intro and credits times that fit the files, to check its intros; read the whole season if they do not match. A movie with community credits is not read. Saves reads on slow storage; detection checks every file when this is off. Detect now always reads. Applies after a restart.",
            |c| c.segments_trust_community,
        )
        .startup()
        .writable(|c, v| c.segments_trust_community = v)
        .default_value("false"),
        text(
            "admin.settings.segments.credits_model",
            "Credits Model File",
            "jobs",
            SettingType::Path,
            "Path to a credits model file. With a model, kownip finds credits that have no shared music, and the credits of movies. Empty means no model. Applies after a restart.",
            |c| c.segments_credits_model.clone(),
        )
        .startup()
        .advanced()
        .writable(|c, v| c.segments_credits_model = v),
        int(
            "admin.settings.metadata.tmdb_rate",
            "TMDB Requests per Second",
            "metadata",
            "Requests per second kownip sends to TMDB, for searches and background lookups together.",
            |c| c.tmdb_limits().0 as i64,
        )
        .default_value("40")
        .min(1)
        .advanced()
        .writable(|c, v| c.tmdb_rate = v),
        int(
            "admin.settings.metadata.tmdb_burst",
            "TMDB Request Burst",
            "metadata",
            "Requests that may go to TMDB at once before the rate limit holds them back.",
            |c| c.tmdb_limits().1,
        )
        .default_value("40")
        .min(1)
        .advanced()
        .writable(|c, v| c.tmdb_burst = v),
        int(
            "admin.settings.metadata.tmdb_task_share",
            "TMDB Share for Background Work",
            "metadata",
            "Percent of the TMDB rate background lookups may use; the rest stays free for searches.",
            |c| (c.tmdb_limits().2 * 100.0 + 0.5) as i64,
        )
        .default_value("80")
        .min(1)
        .max(100)
        .advanced()
        .writable(|c, v| c.tmdb_task_share = v),
        duration(
            "admin.settings.accounts.session_ttl",
            "Session Idle Lifetime",
            "accounts",
            "How long a sign-in session lasts without activity; activity renews it.",
            |c| or_default(c.auth_session_ttl, DEFAULT_AUTH_SESSION_TTL),
        )
        .startup()
        // It can keep a stolen session alive for years.
        .recent_sign_in()
        .writable(|c, v| c.auth_session_ttl = or_default(v, DEFAULT_AUTH_SESSION_TTL))
        .default_value("720h0m0s")
        .advanced(),
        duration(
            "admin.settings.accounts.session_max_age",
            "Session Maximum Age",
            "accounts",
            "The longest a sign-in session lasts, counted from sign-in, however active.",
            |c| or_default(c.auth_session_max_age, DEFAULT_AUTH_SESSION_MAX_AGE),
        )
        .startup()
        // It can keep a stolen session alive for years.
        .recent_sign_in()
        .writable(|c, v| c.auth_session_max_age = or_default(v, DEFAULT_AUTH_SESSION_MAX_AGE))
        .default_value("2160h0m0s")
        .advanced(),
        flag(
            "admin.settings.accounts.cookie_secure",
            "Secure Sign-in Cookie",
            "accounts",
            "Whether the sign-in cookie of the HTTP port is marked Secure. Set true when a proxy in front of kownip serves HTTPS. The cookie of kownip's own HTTPS port is always Secure.",
            |c| c.cookie_secure,
        )
        .startup()
        // It decides whether the session cookie can cross plain HTTP.
        .recent_sign_in()
        .writable(|c, v| c.cookie_secure = v)
        .default_value("false")
        .advanced(),
        text(
            "admin.settings.accounts.signin_methods",
            "Sign-in Methods",
            "accounts",
            SettingType::Enum,
            "How people sign in: both (password or passkey), password (passkeys are off and none can be added; saved passkeys are kept), or passkey (password sign-in is refused). Passkeys need a public URL with a host name (https, or localhost). While they cannot work, passwords stay on. One-time sign-in codes work in every mode. You can choose passkey only after you add a passkey to your own account. A change applies at once.",
            |c| c.signin_methods.as_str().to_string(),
        )
        // It can turn password sign-in back on.
        .recent_sign_in()
        .writable(|c, v| c.signin_methods = SigninMethods::parse(&v).unwrap_or_default())
        .default_value("both")
        .options(&["both", "password", "passkey"]),
        text(
            "admin.settings.signin.artwork",
            "Sign-in Artwork",
            "accounts",
            SettingType::Enum,
            "The picture beside the sign-in form: forest (a photo that ships with kownip) or posters (up to 5 posters from your libraries, picked again every hour). Posters are shown to people who are not signed in. A library with fewer than 3 posters shows the forest photo. A change applies at once.",
            |c| c.signin_artwork.as_str().to_string(),
        )
        .writable(|c, v| c.signin_artwork = SigninArtwork::parse(&v).unwrap_or_default())
        .default_value("forest")
        .options(&["forest", "posters"]),
        text(
            "admin.settings.metadata.provider",
            "Metadata Server",
            "metadata",
            SettingType::Enum,
            "Where titles are matched and described: tmdb for movies and series from TMDB; tvdb for both from TVDB; hybrid for movies from TMDB and series from TVDB. A server that has no key is skipped, never replaced by the other one. A change applies to the next refresh; titles already described keep their metadata until refreshed.",
            |c| c.metadata_provider.clone(),
        )
        .default_value("tmdb")
        .options(&["tmdb", "tvdb", "hybrid"])
        .writable(|c, v| c.metadata_provider = v),
        secret(
            "admin.settings.metadata.tmdb_api_key",
            "TMDB API Key",
            "metadata",
            "Your own TMDB API key (v3 key or v4 read token). Without one, kownip uses its built-in key when it has one; with neither, TMDB lookups are skipped. The key is never shown again after it is saved.",
            |c| c.tmdb_api_key.clone(),
        )
        .writable(|c, v| c.tmdb_api_key = v),
        secret(
            "admin.settings.metadata.tvdb_api_key",
            "TVDB API Key",
            "metadata",
            "Your TVDB v4 project API key. Needed when TVDB is the metadata server for series; without it TVDB lookups are skipped. The key is never shown again after it is saved.",
            |c| c.tvdb_api_key.clone(),
        )
        .writable(|c, v| c.tvdb_api_key = v),
        flag(
            "admin.settings.search.online_for_users",
            "Online Search for Users",
            "search",
            "Whether users who are not administrators may search the metadata providers online; administrators always may.",
            |c| !c.search_online_users_denied,
        )
        .default_value("true")
        .writable(|c, v| c.search_online_users_denied = !v),
        int(
            "admin.settings.search.online_per_minute",
            "Online Searches per Minute",
            "search",
            "Online searches one user may send to the providers per minute; cached answers do not count. 0 means no limit.",
            |c| c.search_online_per_minute,
        )
        .default_value("10")
        .min(0)
        .writable(|c, v| c.search_online_per_minute = v),
        duration(
            "admin.settings.search.metadata_max_age",
            "Provider Data Lifetime",
            "search",
            "How long stored provider metadata is kept before it is fetched again, or deleted when no library holds it. TMDB allows at most 6 months (4320h); longer values are capped.",
            |c| c.title_metadata_max_age,
        )
        .default_value("3600h0m0s")
        .writable(|c, v| c.title_metadata_max_age = v),
        int(
            "admin.settings.search.metadata_max_size",
            "Provider Data Size Limit",
            "search",
            "The most space the images of stored provider data no library holds may use, in GB. The least recently used titles go first. 0 means no limit.",
            |c| c.title_metadata_max_size,
        )
        .default_value("0")
        .min(0)
        .writable(|c, v| c.title_metadata_max_size = v),
        text(
            "admin.settings.search.alias_languages",
            "Searchable Title Languages",
            "search",
            SettingType::Str,
            "Comma-separated ISO 639-1 languages whose translated titles are searchable, besides each title's original language. Reindex search to apply it to existing titles.",
            |c| c.search_alias_languages.clone(),
        )
        .default_value("en")
        .writable(|c, v| c.search_alias_languages = v),
        text(
            "admin.settings.search.alias_countries",
            "Searchable Alternative-title Countries",
            "search",
            SettingType::Str,
            "Comma-separated ISO 3166-1 countries whose alternative titles are searchable. Reindex search to apply it to existing titles.",
            |c| c.search_alias_countries.clone(),
        )
        .default_value("US")
        .writable(|c, v| c.search_alias_countries = v),
        flag(
            "admin.settings.acquisition.enabled",
            "Find and Download Media",
            "acquisition",
            "Whether kownip finds and downloads new media, or only serves the libraries it has. Applies after a restart.",
            |c| c.acquisition_enabled.unwrap_or(false),
        )
        .default_value("false")
        .startup()
        .writable(|c, v| c.acquisition_enabled = Some(v)),
        flag(
            "admin.settings.acquisition.require_approval",
            "Requests Need Approval",
            "acquisition",
            "Whether a request from a user who is not an administrator waits for an administrator to approve it before kownip searches; an administrator's request never waits.",
            |c| !c.acquisition_approval_off,
        )
        .default_value("true")
        .writable(|c, v| c.acquisition_approval_off = !v),
        int(
            "admin.settings.acquisition.minimum_age_minutes",
            "Minimum Age",
            "acquisition",
            "How old a Usenet post must be before kownip downloads it, in minutes, so it has time to reach your provider. A newer post waits until it is old enough. 0 for no minimum.",
            |c| c.acquisition_minimum_age_minutes,
        )
        .default_value("0")
        .min(0)
        .max(MAX_MINIMUM_AGE_MINUTES)
        .writable(|c, v| c.acquisition_minimum_age_minutes = v),
        int(
            "admin.settings.acquisition.retention_days",
            "Retention",
            "acquisition",
            "How many days your Usenet provider keeps a post. An older post is not downloaded. 0 for no limit.",
            |c| c.acquisition_retention_days,
        )
        .default_value("0")
        .min(0)
        .max(MAX_RETENTION_DAYS)
        .writable(|c, v| c.acquisition_retention_days = v),
        int(
            "admin.settings.acquisition.maximum_size_mb",
            "Maximum Size",
            "acquisition",
            "The largest release kownip downloads on its own, in MB. A season pack counts as one release. 0 for no limit.",
            |c| c.acquisition_maximum_size_mb,
        )
        .default_value("0")
        .min(0)
        .max(MAX_RELEASE_SIZE_MB)
        .writable(|c, v| c.acquisition_maximum_size_mb = v),
        int(
            "admin.settings.acquisition.rss_interval_minutes",
            "RSS Sync Interval",
            "acquisition",
            "How often kownip reads the newest releases of every indexer, in minutes: at least 10. 0 turns it off; the searches for missing media still run. Indexers have their own rules on how often you may ask.",
            |c| c.acquisition_rss_interval_minutes,
        )
        .default_value("15")
        .min(0)
        .max(MAX_RSS_INTERVAL_MINUTES)
        .rule(Rule::ZeroOrAtLeast(MIN_RSS_INTERVAL_MINUTES))
        .writable(|c, v| c.acquisition_rss_interval_minutes = v),
        int(
            "admin.settings.acquisition.usenet_cache_bytes",
            "Usenet Cache Size",
            "acquisition",
            "The most disk space for parts of films that are played from Usenet. kownip saves them so that a second viewer does not download them again. It uses less when the disk has little free space, and deletes them when it stops. Type a size such as 4G; 0 turns it off.",
            |c| c.acquisition_usenet_cache_bytes,
        )
        .default_value("8589934592")
        .min(0)
        .writable(|c, v| c.acquisition_usenet_cache_bytes = v),
        flag(
            "admin.settings.export.strm.enabled",
            "Write .strm Files",
            "export",
            "Whether kownip writes a .strm file for each library file into the export folder, so a media server such as Jellyfin, Emby or Kodi can play it through kownip. Turning it off leaves the folder as it is.",
            |c| c.export_strm_enabled,
        )
        .default_value("false")
        .writable(|c, v| c.export_strm_enabled = v),
        text(
            "admin.settings.export.strm.dir",
            "Export Folder",
            "export",
            SettingType::Path,
            "The absolute folder the .strm files go in. It must not be inside a library folder or the data folder, and no library folder may be inside it. kownip only writes into an empty folder or one it made; changing it leaves the old folder as it is.",
            |c| c.export_strm_dir.clone(),
        )
        .rule(Rule::AbsolutePath)
        .canonical_dir()
        .writable(|c, v| c.export_strm_dir = v),
        text(
            "admin.settings.export.strm.key",
            "Access Key",
            "export",
            SettingType::Str,
            "The id of the access key whose URLs the .strm files hold. The files show what the key's user may see; revoking the key stops every file.",
            |c| c.export_strm_key.clone(),
        )
        .rule(Rule::Trimmed)
        // The files' links carry its access.
        .recent_sign_in()
        .writable(|c, v| c.export_strm_key = v),
        text(
            "admin.settings.export.strm.base_url",
            "Export Base URL",
            "export",
            SettingType::Str,
            "The URL the .strm files start with, as the media server reaches kownip. Empty uses the public URL.",
            |c| c.export_strm_base_url.clone(),
        )
        .rule(Rule::PublicUrl)
        // The files' signed links point at it.
        .recent_sign_in()
        .writable(|c, v| c.export_strm_base_url = v),
        text(
            "admin.settings.export.strm.files",
            "Files to Export",
            "export",
            SettingType::Enum,
            "on_demand writes a .strm only for files kownip streams on demand (Usenet, torrents); add the library folder and the export folder to one media server library. all writes one for every file, for a media server that cannot reach kownip's disks.",
            |c| c.export_strm_files.clone(),
        )
        .default_value("on_demand")
        .options(&["on_demand", "all"])
        .writable(|c, v| c.export_strm_files = v),
        flag(
            "admin.settings.export.webdav.enabled",
            "WebDAV Share",
            "export",
            "Whether kownip serves the libraries as a read-only WebDAV share at <public URL>/dav/library/, for video players and file managers. Sign in with any user name and an access key's secret as the password; the share shows what the key's user may see. With the key of an administrator, and while kownip downloads, the share also has the files of completed Usenet downloads (/dav/content/), and an NZB file put in /dav/nzbs/ is downloaded. Use it over HTTPS only: over plain HTTP the secret crosses the network readable. Off, /dav/ does not exist.",
            |c| c.export_webdav_enabled,
        )
        .default_value("false")
        .writable(|c, v| c.export_webdav_enabled = v),
        flag(
            "admin.settings.export.sabnzbd.enabled",
            "SABnzbd API",
            "export",
            "Whether Sonarr, Radarr and other apps can use kownip's built-in Usenet client as if it were SABnzbd. It must be a client in download mode: one that streams on demand writes no files an app could import. In the app, add SABnzbd with kownip's address and port, the URL base /sabnzbd, and the secret of an administrator's access key as the API key. The apps see only the downloads they added. Use HTTPS when the app is on another computer: the key is part of every address it asks for. Off, /sabnzbd/ does not exist.",
            |c| c.export_sabnzbd_enabled,
        )
        .default_value("false")
        .writable(|c, v| c.export_sabnzbd_enabled = v),
        text(
            "admin.settings.export.sabnzbd.categories",
            "SABnzbd Categories",
            "export",
            SettingType::Str,
            "Comma-separated names of the download categories other apps may use. Each is a folder in the Usenet client's folder. Use the category set in each app (Sonarr's is tv, Radarr's is movies). The category of kownip's own downloads cannot be one of them.",
            |c| c.export_sabnzbd_categories.clone(),
        )
        .default_value(DEFAULT_SABNZBD_CATEGORIES)
        .writable(|c, v| c.export_sabnzbd_categories = v),
        flag(
            "admin.settings.export.nfs.enabled",
            "NFS Export",
            "export",
            "Whether kownip serves the libraries as a read-only NFSv3 export on 127.0.0.1, for a mount on this machine. It shows what the mount key's user may see. Turning it on needs a mount key; turning it off stops the listener and every connection at once.",
            |c| c.export_nfs_enabled,
        )
        .default_value("false")
        .writable(|c, v| c.export_nfs_enabled = v),
        int(
            "admin.settings.export.nfs.port",
            "NFS Port",
            "export",
            "The port on 127.0.0.1 the NFS export listens on; the mount protocol uses the same port. A change moves the listener at once.",
            |c| i64::from(c.export_nfs_port),
        )
        .default_value("11111")
        .min(1)
        .max(65535)
        .writable(|c, v| c.export_nfs_port = u16::try_from(v).unwrap_or(nfs::DEFAULT_PORT)),
        text(
            "admin.settings.export.mount.key",
            "Mount Key",
            "export",
            SettingType::Str,
            "The id of the access key whose user's libraries the NFS export and the library mount show. Revoking the key empties both.",
            |c| c.export_mount_key.clone(),
        )
        .rule(Rule::Trimmed)
        .writable(|c, v| c.export_mount_key = v),
        text(
            "admin.settings.export.mount.path",
            "Mount the Library at",
            "export",
            SettingType::Path,
            "An absolute folder on this machine where kownip mounts the libraries read-only, such as a kownip folder in your home folder (/Users/<you>/kownip), so other apps (Plex, Jellyfin, a file manager) read them as files. It needs a mount key; on macOS it also needs the NFS export on, and on Linux a build with FUSE support. The folder must belong to the user kownip runs as, or be creatable in a folder that user owns (so not under /Volumes); it must be empty, and not inside a library folder or the data folder. kownip keeps the mount healthy and unmounts it when it stops. Empty mounts nothing.",
            |c| c.export_mount_path.clone(),
        )
        .rule(Rule::AbsolutePath)
        .canonical_dir()
        .writable(|c, v| c.export_mount_path = v),
        flag(
            "admin.settings.export.jellyfin.enabled",
            "Jellyfin Apps",
            "export",
            "Whether kownip answers Jellyfin apps (Infuse, Plezy) on a port of its own, on the same address as the web server (KOWNIP_SERVER_HTTP_ADDR). People sign in with their kownip account and see the libraries they may see. Turning it off stops the listener and every connection at once.",
            |c| c.export_jellyfin_enabled,
        )
        .default_value("false")
        .writable(|c, v| c.export_jellyfin_enabled = v),
        int(
            "admin.settings.export.jellyfin.port",
            "Jellyfin Port",
            "export",
            "The port Jellyfin apps connect to. 8096 is the port of a Jellyfin server, which the apps try first. A change moves the listener at once.",
            |c| i64::from(c.export_jellyfin_port),
        )
        .default_value("8096")
        .min(1)
        .max(65535)
        .writable(|c, v| {
            c.export_jellyfin_port = u16::try_from(v).unwrap_or(jellyfin::DEFAULT_PORT)
        }),
    ]
});

/// The entry of the environment variable `key`.
fn entry(key: &str) -> Option<&'static Entry> {
    REGISTRY.iter().find(|e| e.setting.key == key)
}

/// The effective text value for a non-secret key.
pub fn config_value(cfg: &Config, key: &str) -> SettingValue {
    entry(key).map_or_else(|| SettingValue::Text(String::new()), |e| e.field.show(cfg))
}

/// The secret `cfg` holds for `key` (the environment, key file or built-in
/// layer), or an empty one for a key that is not a configurable secret.
pub fn secret_value(cfg: &Config, key: &str) -> Secret {
    entry(key).map_or_else(Secret::default, |e| e.field.secret(cfg))
}

/// Sets the field of the writable setting `key` to the checked value `v`.
pub(super) fn apply_value(cfg: &mut Config, key: &str, v: &SettingValue) {
    if let Some(e) = entry(key) {
        e.field.apply(cfg, v);
    }
}

/// Every setting in display order. The caller may modify the returned list
/// without affecting the registry.
pub fn settings() -> Vec<Setting> {
    SETTINGS.clone()
}

/// The list as plain settings.
static SETTINGS: LazyLock<Vec<Setting>> =
    LazyLock::new(|| REGISTRY.iter().map(|e| e.setting.clone()).collect());

/// The registry over the configuration [`crate::load`] built from the
/// environment and defaults.
pub struct Registry {
    cfg: Config,
}

impl Registry {
    /// The registry over `cfg`, which must hold no stored values.
    pub fn new(cfg: Config) -> Registry {
        Registry { cfg }
    }
}

impl Settings for Registry {
    fn all(&self) -> &[Setting] {
        &SETTINGS
    }

    fn resolve(
        &self,
        stored: &HashMap<String, String>,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Vec<Resolved>, Error> {
        resolve(&self.cfg, stored, env)
    }

    fn secret(&self, key: &str) -> Secret {
        secret_value(&self.cfg, key)
    }
}

/// The setting with `key`, which may be its environment variable or its dotted
/// registry name.
pub fn lookup_setting(key: &str) -> Option<Setting> {
    SETTINGS
        .iter()
        .find(|s| s.key == key || s.name == key)
        .cloned()
}

/// Merges the three layers for every setting: a stored value beats the
/// environment and the environment beats the default. `cfg` is the
/// configuration [`crate::load`] built from the environment and defaults;
/// `stored` holds the writable values set through the settings API.
///
/// `lookup_env` behaves like `os.LookupEnv`: `None` means unset and `Some("")`
/// counts as unset, matching `load`.
pub fn resolve<F>(
    cfg: &Config,
    stored: &HashMap<String, String>,
    lookup_env: F,
) -> Result<Vec<Resolved>, Error>
where
    F: Fn(&str) -> Option<String>,
{
    let mut out = Vec::with_capacity(REGISTRY.len());
    for e in REGISTRY.iter() {
        let s = &e.setting;
        let mut resolved = Resolved {
            setting: s.clone(),
            value: SettingValue::Text(String::new()),
            source: Source::Default,
            set: false,
            restart_required: false,
        };
        if s.setting_type == SettingType::Secret {
            resolved.set = e.field.secret(cfg).is_set();
            resolved.source = Source::Default;
            if env_set(s, &lookup_env) {
                resolved.source = Source::Env;
            }
            // A stored secret beats the environment and the built-in default.
            if s.writable && stored.get(&s.key).is_some_and(|raw| !raw.is_empty()) {
                resolved.set = true;
                resolved.source = Source::Stored;
            }
            out.push(resolved);
            continue;
        }

        resolved.value = e.field.show(cfg);
        resolved.source = Source::Default;
        if env_set(s, &lookup_env) {
            resolved.source = Source::Env;
        }
        if s.writable {
            if let Some(raw) = stored.get(&s.key) {
                let value = s
                    .parse(raw)
                    .map_err(|e| Error::msg(format!("config: stored {}: {}", s.key, e)))?;
                resolved.value = value;
                resolved.source = Source::File;
                normalize_value(&mut resolved);
            }
        }
        out.push(resolved);
    }
    Ok(out)
}

/// Returns `cfg` with every valid stored writable setting applied. An unknown
/// key is ignored; an invalid value is an error, because the row was validated
/// before it was stored and a bad one means the database was edited by hand.
pub fn apply_stored(cfg: &Config, stored: &HashMap<String, String>) -> Result<Config, Error> {
    let mut out = cfg.clone();
    let keys: BTreeMap<&String, &String> = stored.iter().collect();
    for (key, raw) in keys {
        let Some(s) = lookup_setting(key) else {
            continue;
        };
        if !s.writable {
            continue;
        }
        let v = s
            .parse(raw)
            .map_err(|e| Error::msg(format!("config: stored {}: {}", key, e)))?;
        apply_value(&mut out, key, &v);
    }
    Ok(out)
}

/// Maps the zero duration to its effective value. [`Config`] treats a zero link
/// TTL as "use the default", so the settings screen reports the value the
/// process really uses.
fn normalize_value(r: &mut Resolved) {
    if r.key() == "KOWNIP_PLAYBACK_LINK_TTL" && r.value.text() == "0s" {
        r.value = SettingValue::Text(DEFAULT_PLAYBACK_LINK_TTL.to_string());
    }
}

/// Whether the environment supplies this setting. An empty variable counts as
/// unset, matching [`crate::load`].
fn env_set<F>(s: &Setting, lookup_env: &F) -> bool
where
    F: Fn(&str) -> Option<String>,
{
    if matches!(lookup_env(&s.key), Some(v) if !v.is_empty()) {
        return true;
    }
    if s.setting_type == SettingType::Secret {
        let file_key = format!("{}_FILE", s.key);
        if matches!(lookup_env(&file_key), Some(v) if !v.is_empty()) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_labels_are_in_title_case() {
        let settings = settings();
        moss_platform::title_case::assert_title_case(settings.iter().map(|s| s.label.as_str()));
    }

    /// People read these texts, so they name the product, not its codenames.
    /// The two files with a codename in their name are the exception.
    #[test]
    fn setting_texts_have_no_codenames() {
        for s in settings() {
            for text in [&s.label, &s.description] {
                let plain = text.replace("moss.log", "").replace("moss.db", "");
                let found = plain
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .find(|w| ["moss", "vod", "kow"].contains(&w.to_lowercase().as_str()));
                assert_eq!(found, None, "{}: {text}", s.key);
            }
        }
    }

    /// A value of the setting that is neither its default nor what an empty
    /// [`Config`] shows.
    fn sample(s: &Setting) -> String {
        match (s.key.as_str(), s.setting_type) {
            (moss_platform::config::LOGS_DEBUG_UNTIL, _) => "2026-01-02T15:04:05Z".to_string(),
            ("KOWNIP_SERVER_TIMEZONE", _) => "Europe/London".to_string(),
            ("KOWNIP_SERVER_PUBLIC_URL" | "KOWNIP_EXPORT_STRM_BASE_URL", _) => {
                "https://media.example.com".to_string()
            }
            ("KOWNIP_SERVER_TRUSTED_PROXIES", _) => "10.0.0.1".to_string(),
            ("KOWNIP_SEGMENTS_QUIET_HOURS", _) => "01:00-06:00".to_string(),
            (_, SettingType::Integer) => match s.rule {
                Rule::ZeroOrAtLeast(least) => (least + 1).to_string(),
                _ => "7".to_string(),
            },
            // Longer than every default, so no cap changes another setting.
            (_, SettingType::Duration) => "9000h0m0s".to_string(),
            (_, SettingType::Schedule) => "25h0m0s".to_string(),
            (_, SettingType::Enum) => {
                let shown = config_value(&Config::default(), &s.key);
                s.options
                    .iter()
                    .find(|o| **o != s.default && **o != shown.text())
                    .or_else(|| s.options.iter().find(|o| **o != shown.text()))
                    .expect("an enum has two options")
                    .clone()
            }
            (_, SettingType::Path) => "/sample".to_string(),
            (_, SettingType::Str | SettingType::Secret) => "sample".to_string(),
        }
    }

    /// What every setting shows in `cfg`, secrets included.
    fn shown(cfg: &Config) -> HashMap<String, (SettingValue, String)> {
        settings()
            .into_iter()
            .map(|s| {
                let secret = secret_value(cfg, &s.key).reveal().to_string();
                (s.key.clone(), (config_value(cfg, &s.key), secret))
            })
            .collect()
    }

    /// What `s` shows once it is set to [`sample`].
    fn sample_shown(s: &Setting) -> (SettingValue, String) {
        if s.setting_type == SettingType::Secret {
            (SettingValue::Text(String::new()), sample(s))
        } else {
            let value = s.parse(&sample(s));
            (
                value.unwrap_or_else(|e| panic!("{}: {e}", s.key)),
                String::new(),
            )
        }
    }

    /// A setter that writes another field than the getter reads fails here.
    #[test]
    fn every_writable_setting_round_trips_and_changes_no_other() {
        for s in settings().into_iter().filter(|s| s.writable) {
            let stored = HashMap::from([(s.key.clone(), sample(&s))]);
            let before = Config::default();
            let after = apply_stored(&before, &stored).unwrap();
            let mut want = shown(&before);
            let old = want.insert(s.key.clone(), sample_shown(&s)).unwrap();
            assert_ne!(want[&s.key], old, "{}: the sample changes nothing", s.key);
            for (key, got) in shown(&after) {
                assert_eq!(got, want[&key], "{key}, after setting {}", s.key);
            }
        }
    }
}
