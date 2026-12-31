//! Sends a saved setting to the component that uses it, without a restart.

use moss_admin::settings::service::Applier;
use moss_platform::config::{discovery, jellyfin, nfs, Resolved, SettingValue, LOGS_DEBUG_UNTIL};
use moss_platform::logging::Level;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Duration;
use moss_vodengine::HWSettings;

use super::acquisition;

/// What takes a setting's new value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    LogLevel,
    Logs,
    MaxConversions,
    LinkTtl,
    MetadataProvider,
    RequestApproval,
    Releases,
    UsenetCache,
    Playback,
    SignIn,
    Server,
    Task,
    Search,
    Strm,
    Webdav,
    Sabnzbd,
    Nfs,
    Jellyfin,
    Discovery,
    Hardware,
    Secret,
}

/// What takes the new value of the setting `key`. `None` for a setting that is
/// only read at start, and for `KOWNIP_MEDIA_DIR` (read per request) and
/// `KOWNIP_TRANSCODE_WORK_DIR` (vod takes it when its engine is built).
fn target(key: &str) -> Option<Target> {
    Some(match key {
        "KOWNIP_SERVER_LOG_LEVEL" => Target::LogLevel,
        "KOWNIP_LOGS_STDERR"
        | "KOWNIP_LOGS_MAX_SIZE_MB"
        | "KOWNIP_LOGS_MAX_AGE_LOW"
        | "KOWNIP_LOGS_MAX_AGE_NORMAL"
        | "KOWNIP_LOGS_MAX_AGE_HIGH"
        | LOGS_DEBUG_UNTIL => Target::Logs,
        "KOWNIP_TRANSCODE_MAX_CONVERSIONS" => Target::MaxConversions,
        "KOWNIP_PLAYBACK_LINK_TTL" => Target::LinkTtl,
        "KOWNIP_METADATA_PROVIDER" => Target::MetadataProvider,
        "KOWNIP_ACQUISITION_REQUIRE_APPROVAL" => Target::RequestApproval,
        acquisition::MINIMUM_AGE
        | acquisition::RETENTION
        | acquisition::MAXIMUM_SIZE
        | moss_acquisition::wanted::RSS_SETTING => Target::Releases,
        "KOWNIP_ACQUISITION_USENET_CACHE_BYTES" => Target::UsenetCache,
        "KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_LANGUAGE"
        | "KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_MODE"
        | "KOWNIP_PLAYBACK_AUDIO_DEFAULT_LANGUAGE"
        | "KOWNIP_PLAYBACK_AUDIO_USE_DEFAULT_TRACK"
        | "KOWNIP_PLAYBACK_RESUME_MIN_PERCENT"
        | "KOWNIP_PLAYBACK_RESUME_MAX_PERCENT"
        | "KOWNIP_PLAYBACK_SAVE_TITLES" => Target::Playback,
        "KOWNIP_SERVER_PUBLIC_URL" | "KOWNIP_ACCOUNTS_SIGNIN_METHODS" | "KOWNIP_SIGNIN_ARTWORK" => {
            Target::SignIn
        }
        "KOWNIP_SERVER_NAME"
        | "KOWNIP_SERVER_TRUSTED_PROXIES"
        | "KOWNIP_SERVER_TIMEZONE"
        | "KOWNIP_LIBRARIES_DEFAULT_SCAN_SCHEDULE" => Target::Server,
        "KOWNIP_JOBS_WORKERS"
        | "KOWNIP_JOBS_DISK_SLOTS"
        | "KOWNIP_JOBS_CPU_SLOTS"
        | "KOWNIP_JOBS_TMDB_SLOTS"
        | "KOWNIP_JOBS_AGE_AFTER"
        | "KOWNIP_JOBS_KEEP"
        | "KOWNIP_JOBS_MAX_AGE"
        | "KOWNIP_JOBS_LOG_MAX_AGE"
        | "KOWNIP_METADATA_CHANGES_SCHEDULE"
        | "KOWNIP_METADATA_SWEEP_SCHEDULE"
        | "KOWNIP_JOBS_PRUNE_SCHEDULE"
        | "KOWNIP_JOBS_SNAPSHOT_SCHEDULE"
        | "KOWNIP_SEGMENTS_SCHEDULE"
        | "KOWNIP_METADATA_TMDB_RATE"
        | "KOWNIP_METADATA_TMDB_BURST"
        | "KOWNIP_METADATA_TMDB_TASK_SHARE" => Target::Task,
        "KOWNIP_METADATA_STILLS"
        | "KOWNIP_METADATA_STILLS_MAX_SIZE"
        | "KOWNIP_METADATA_STILLS_MAX_AGE"
        | "KOWNIP_METADATA_EPISODES_WITHOUT_FILES"
        | "KOWNIP_SEARCH_ONLINE_FOR_USERS"
        | "KOWNIP_SEARCH_ONLINE_PER_MINUTE"
        | "KOWNIP_SEARCH_METADATA_MAX_AGE"
        | "KOWNIP_SEARCH_METADATA_MAX_SIZE"
        | "KOWNIP_SEARCH_ALIAS_LANGUAGES"
        | "KOWNIP_SEARCH_ALIAS_COUNTRIES" => Target::Search,
        "KOWNIP_EXPORT_STRM_ENABLED"
        | "KOWNIP_EXPORT_STRM_DIR"
        | "KOWNIP_EXPORT_STRM_KEY"
        | "KOWNIP_EXPORT_STRM_BASE_URL"
        | "KOWNIP_EXPORT_STRM_FILES" => Target::Strm,
        "KOWNIP_EXPORT_WEBDAV_ENABLED" => Target::Webdav,
        "KOWNIP_EXPORT_SABNZBD_ENABLED" | "KOWNIP_EXPORT_SABNZBD_CATEGORIES" => Target::Sabnzbd,
        nfs::ENABLED_KEY | nfs::PORT_KEY | nfs::MOUNT_KEY_KEY | nfs::PATH_KEY => Target::Nfs,
        jellyfin::ENABLED_KEY | jellyfin::PORT_KEY => Target::Jellyfin,
        discovery::ENABLED_KEY | discovery::PORT_KEY => Target::Discovery,
        "KOWNIP_TRANSCODE_HWACCEL"
        | "KOWNIP_TRANSCODE_HWACCEL_DEVICE"
        | "KOWNIP_TRANSCODE_HWACCEL_DECODE"
        | "KOWNIP_TRANSCODE_HWACCEL_MAX_SESSIONS"
        | "KOWNIP_TRANSCODE_HWACCEL_PREFER" => Target::Hardware,
        "KOWNIP_METADATA_TMDB_API_KEY"
        | "KOWNIP_METADATA_TVDB_API_KEY"
        | "KOWNIP_METRICS_TOKEN" => Target::Secret,
        _ => return None,
    })
}

/// The live components. Each method applies a new value without interrupting
/// work started under the old one.
pub(super) trait Components: Send + Sync {
    /// The process log level.
    fn set_log_level(&self, level: Level);
    /// A `KOWNIP_LOGS_*` setting: retention, stderr, the debug window.
    fn set_logs_setting(&self, key: &str, value: &SettingValue);
    /// `KOWNIP_TRANSCODE_MAX_CONVERSIONS`.
    fn set_max_conversions(&self, n: i64);
    /// `KOWNIP_PLAYBACK_LINK_TTL`.
    fn set_playback_link_ttl(&self, ttl: Duration);
    /// A playback default: the track and resume settings.
    fn set_playback_setting(&self, key: &str, value: &SettingValue);
    /// A server or library default.
    fn set_server_setting(&self, key: &str, value: &SettingValue);
    /// `KOWNIP_ACQUISITION_REQUIRE_APPROVAL`.
    fn set_requests_need_approval(&self, on: bool);
    /// A limit every release must pass, or the RSS sync's interval.
    fn set_release_setting(&self, key: &str, value: i64);
    /// `KOWNIP_ACQUISITION_USENET_CACHE_BYTES`.
    fn set_usenet_cache_bytes(&self, bytes: i64);
    /// A sign-in setting: `KOWNIP_SERVER_PUBLIC_URL`, `KOWNIP_ACCOUNTS_SIGNIN_METHODS`
    /// or `KOWNIP_SIGNIN_ARTWORK`.
    fn set_signin_setting(&self, key: &str, value: &SettingValue);
    /// A task scheduler setting: lane sizes, aging, retention, the TMDB
    /// limiter.
    fn set_task_setting(&self, key: &str, value: &SettingValue);
    /// `KOWNIP_METADATA_PROVIDER`: tmdb, tvdb or hybrid.
    fn set_metadata_provider(&self, choice: &str);
    /// A secret setting after a change (a metadata provider's API key, the
    /// metrics token). Empty means none.
    fn set_secret(&self, key: &str, secret: &Secret);
    /// A `KOWNIP_SEARCH_*`, still or episode setting.
    fn set_search_setting(&self, key: &str, value: &SettingValue);
    /// The five hardware acceleration settings in effect, after one patch
    /// changed any of them. Streams that start afterwards use them.
    fn set_hardware(&self, settings: HWSettings);
    /// A `KOWNIP_EXPORT_STRM_*` setting, as text.
    fn set_export_setting(&self, key: &str, value: &SettingValue);
    /// `KOWNIP_EXPORT_WEBDAV_ENABLED`.
    fn set_webdav_enabled(&self, on: bool);
    /// `KOWNIP_EXPORT_SABNZBD_ENABLED` or `KOWNIP_EXPORT_SABNZBD_CATEGORIES`.
    fn set_sabnzbd_setting(&self, key: &str, value: &SettingValue);
    /// A NFS export setting: `KOWNIP_EXPORT_NFS_ENABLED`,
    /// `KOWNIP_EXPORT_NFS_PORT`, `KOWNIP_EXPORT_MOUNT_KEY` or
    /// `KOWNIP_EXPORT_MOUNT_PATH`.
    fn set_nfs_setting(&self, key: &str, value: &SettingValue);
    /// A setting of the listener for Jellyfin apps:
    /// `KOWNIP_EXPORT_JELLYFIN_ENABLED` or `KOWNIP_EXPORT_JELLYFIN_PORT`.
    fn set_jellyfin_setting(&self, key: &str, value: &SettingValue);
    /// `KOWNIP_LOCAL_DISCOVERY` or `KOWNIP_LOCAL_DISCOVERY_PORT`.
    fn set_discovery_setting(&self, key: &str, value: &SettingValue);
}

/// Sends each saved setting to its component.
pub(super) struct LiveSettings<C>(pub C);

impl<C: Components> Applier for LiveSettings<C> {
    fn apply(&self, resolved: &[Resolved], changed: &[&str]) {
        let find = |key: &str| resolved.iter().find(|r| r.key() == key);
        let to = &self.0;
        let mut hardware = false;
        for key in changed {
            let (Some(target), Some(r)) = (target(key), find(key)) else {
                continue;
            };
            let (value, text) = (&r.value, r.value.text());
            match target {
                Target::LogLevel => to.set_log_level(Level::parse(text)),
                Target::Logs => to.set_logs_setting(key, value),
                Target::MaxConversions => to.set_max_conversions(value.integer()),
                Target::LinkTtl => {
                    if let Ok(d) = Duration::parse(text) {
                        to.set_playback_link_ttl(d);
                    }
                }
                Target::MetadataProvider => to.set_metadata_provider(text),
                Target::RequestApproval => to.set_requests_need_approval(text == "true"),
                Target::Releases => to.set_release_setting(key, value.integer()),
                Target::UsenetCache => to.set_usenet_cache_bytes(value.integer()),
                Target::Playback => to.set_playback_setting(key, value),
                Target::SignIn => to.set_signin_setting(key, value),
                Target::Server => to.set_server_setting(key, value),
                Target::Task => to.set_task_setting(key, value),
                Target::Search => to.set_search_setting(key, value),
                Target::Strm => to.set_export_setting(key, value),
                Target::Webdav => to.set_webdav_enabled(text == "true"),
                Target::Sabnzbd => to.set_sabnzbd_setting(key, value),
                Target::Nfs => to.set_nfs_setting(key, value),
                Target::Jellyfin => to.set_jellyfin_setting(key, value),
                Target::Discovery => to.set_discovery_setting(key, value),
                Target::Hardware => hardware = true,
                // A resolved secret carries no value; set_secret has it.
                Target::Secret => {}
            }
        }
        // The hardware settings go to vod together: a new device re-probes, and
        // one call per patch means one probe whatever the number of keys.
        if hardware {
            let text = |key: &str| {
                find(key)
                    .map(|r| r.value.text().to_string())
                    .unwrap_or_default()
            };
            to.set_hardware(HWSettings {
                accel: text("KOWNIP_TRANSCODE_HWACCEL"),
                device: text("KOWNIP_TRANSCODE_HWACCEL_DEVICE"),
                decode: text("KOWNIP_TRANSCODE_HWACCEL_DECODE"),
                max_sessions: find("KOWNIP_TRANSCODE_HWACCEL_MAX_SESSIONS")
                    .map(|r| r.value.integer())
                    .unwrap_or(0),
                prefer: text("KOWNIP_TRANSCODE_HWACCEL_PREFER"),
            });
        }
    }

    fn set_secret(&self, key: &str, secret: &Secret) {
        self.0.set_secret(key, secret);
    }
}
