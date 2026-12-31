//! Ports of `internal/platform/config/config_test.go`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::*;
use moss_platform::timestamp::{Duration, MINUTE, SECOND};

const ALL_ENV: &[&str] = &[
    "KOWNIP_SERVER_HTTP_ADDR",
    "KOWNIP_SERVER_DATA_DIR",
    "KOWNIP_SERVER_WEB_DIR",
    "KOWNIP_SERVER_DB_DRIVER",
    "KOWNIP_SERVER_DB_DSN",
    "KOWNIP_SERVER_LOG_LEVEL",
    "KOWNIP_PLAYBACK_LINK_TTL",
    "KOWNIP_ACCOUNTS_SESSION_IDLE",
    "KOWNIP_ACCOUNTS_SESSION_DROP",
    "KOWNIP_ACCOUNTS_SESSION_TTL",
    "KOWNIP_ACCOUNTS_SESSION_MAX_AGE",
    "KOWNIP_ACCOUNTS_COOKIE_SECURE",
    "KOWNIP_TRANSCODE_SEGMENT_DURATION_MS",
    "KOWNIP_TRANSCODE_FFMPEG_PATH",
    "KOWNIP_TRANSCODE_WORK_DIR",
    "KOWNIP_TRANSCODE_CACHE_BYTES",
    "KOWNIP_TRANSCODE_MAX_CONVERSIONS",
    "KOWNIP_JOBS_WORKERS",
    "KOWNIP_JOBS_DISK_SLOTS",
    "KOWNIP_JOBS_CPU_SLOTS",
    "KOWNIP_JOBS_TMDB_SLOTS",
    "KOWNIP_JOBS_AGE_AFTER",
    "KOWNIP_JOBS_KEEP",
    "KOWNIP_JOBS_MAX_AGE",
    "KOWNIP_JOBS_LOG_MAX_AGE",
    "KOWNIP_METADATA_TMDB_RATE",
    "KOWNIP_METADATA_TMDB_BURST",
    "KOWNIP_METADATA_TMDB_TASK_SHARE",
    "KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_LANGUAGE",
    "KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_MODE",
    "KOWNIP_PLAYBACK_AUDIO_DEFAULT_LANGUAGE",
    "KOWNIP_PLAYBACK_AUDIO_USE_DEFAULT_TRACK",
    "KOWNIP_PLAYBACK_RESUME_MIN_PERCENT",
    "KOWNIP_PLAYBACK_RESUME_MAX_PERCENT",
    "KOWNIP_PLAYBACK_SAVE_TITLES",
    "KOWNIP_SERVER_NAME",
    "KOWNIP_LOCAL_DISCOVERY",
    "KOWNIP_LOCAL_DISCOVERY_PORT",
    "KOWNIP_SERVER_PUBLIC_URL",
    "KOWNIP_SERVER_TRUSTED_PROXIES",
    "KOWNIP_SERVER_TLS",
    "KOWNIP_SERVER_TLS_PORT",
    "KOWNIP_SERVER_TLS_CERT",
    "KOWNIP_SERVER_TLS_KEY",
    "KOWNIP_SERVER_TLS_REDIRECT",
    "KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES",
    "KOWNIP_METRICS_TOKEN",
    "KOWNIP_METRICS_TOKEN_FILE",
    "KOWNIP_LIBRARIES_DEFAULT_SCAN_SCHEDULE",
    "KOWNIP_METADATA_LANGUAGE",
    "KOWNIP_METADATA_COUNTRY",
    "KOWNIP_METADATA_PROVIDER",
    "KOWNIP_METADATA_TMDB_API_KEY",
    "KOWNIP_METADATA_TMDB_API_KEY_FILE",
];

/// The environment `t.Setenv` produces in the Go tests: every KOWNIP_* variable
/// is set (empty unless the case sets it) and HOME is a fresh directory.
struct TestEnv {
    vars: HashMap<String, String>,
    home: PathBuf,
}

impl Env for TestEnv {
    fn var(&self, key: &str) -> Option<String> {
        self.vars.get(key).cloned()
    }

    fn home_dir(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }

    fn lookup_path(&self, name: &str) -> Option<PathBuf> {
        let path = self.vars.get("PATH")?;
        for dir in path.split(':') {
            if dir.is_empty() {
                continue;
            }
            let candidate = Path::new(dir).join(name);
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(&candidate) {
                if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

fn test_env(vars: &[(&str, &str)], home: &Path) -> TestEnv {
    let mut map: HashMap<String, String> = ALL_ENV
        .iter()
        .map(|key| ((*key).to_string(), String::new()))
        .collect();
    map.insert("HOME".to_string(), home.to_string_lossy().into_owned());
    for (key, value) in vars {
        map.insert((*key).to_string(), (*value).to_string());
    }
    TestEnv {
        vars: map,
        home: home.to_path_buf(),
    }
}

/// The configuration the defaults case expects.
fn defaults() -> Config {
    Config {
        http_addr: "127.0.0.1:8080".into(),
        data_dir: "data".into(),
        db_driver: "sqlite".into(),
        db_dsn: Path::new("data")
            .join("moss.db")
            .to_string_lossy()
            .into_owned(),
        log_level: "info".into(),
        log_dir: Path::new("data")
            .join("logs")
            .to_string_lossy()
            .into_owned(),
        logs_stderr: true,
        logs_max_size_mb: DEFAULT_LOGS_MAX_SIZE_MB,
        logs_max_age_low: DEFAULT_LOGS_MAX_AGE_LOW,
        logs_max_age_normal: DEFAULT_LOGS_MAX_AGE_NORMAL,
        logs_max_age_high: DEFAULT_LOGS_MAX_AGE_HIGH,
        playback_link_ttl: DEFAULT_PLAYBACK_LINK_TTL,
        session_idle: DEFAULT_SESSION_IDLE,
        session_drop: DEFAULT_SESSION_DROP,
        auth_session_ttl: DEFAULT_AUTH_SESSION_TTL,
        auth_session_max_age: DEFAULT_AUTH_SESSION_MAX_AGE,
        transcode_work_dir: Path::new("data")
            .join("transcode")
            .to_string_lossy()
            .into_owned(),
        hw_accel_decode: "off".into(),
        hw_accel_prefer: "efficiency".into(),
        search_online_per_minute: 10,
        acquisition_rss_interval_minutes: 15,
        acquisition_usenet_cache_bytes: 8 << 30,
        search_alias_languages: "en".into(),
        search_alias_countries: "US".into(),
        title_metadata_max_age: DEFAULT_TITLE_METADATA_MAX_AGE,
        task_age_after: DEFAULT_TASK_AGE_AFTER,
        subtitle_default_language: "none".into(),
        subtitle_default_mode: "off".into(),
        audio_default_language: "none".into(),
        audio_use_default_track: true,
        save_titles: true,
        resume_max_percent: 90,
        server_name: String::new(),
        local_discovery: true,
        trusted_proxies: moss_platform::http::client_addr::DEFAULT_TRUSTED_PROXIES.into(),
        library_scan_schedule: "manual".into(),
        metadata_language: "en-US".into(),
        metadata_country: "US".into(),
        metadata_provider: "tmdb".into(),
        export_strm_files: "on_demand".into(),
        export_sabnzbd_categories: "tv,movies,music".into(),
        ..Config::default()
    }
}

#[test]
fn load() {
    struct Case {
        name: &'static str,
        env: Vec<(&'static str, &'static str)>,
        want: Option<Config>,
        want_err: &'static str,
    }

    let cases = vec![
        Case {
            name: "defaults",
            env: vec![],
            want: Some(defaults()),
            want_err: "",
        },
        Case {
            name: "all values set",
            env: vec![
                ("KOWNIP_SERVER_HTTP_ADDR", "127.0.0.1:9090"),
                ("KOWNIP_SERVER_DATA_DIR", "/var/lib/moss"),
                ("KOWNIP_SERVER_DB_DRIVER", "postgres"),
                ("KOWNIP_SERVER_DB_DSN", "postgres://moss@localhost/moss"),
                ("KOWNIP_SERVER_LOG_LEVEL", "DEBUG"),
                ("KOWNIP_TRANSCODE_SEGMENT_DURATION_MS", "6000"),
                ("KOWNIP_PLAYBACK_LINK_TTL", "90m"),
                ("KOWNIP_ACCOUNTS_SESSION_IDLE", "45s"),
                ("KOWNIP_ACCOUNTS_SESSION_DROP", "10m"),
                ("KOWNIP_TRANSCODE_FFMPEG_PATH", "/usr/bin/ffmpeg"),
                ("KOWNIP_TRANSCODE_WORK_DIR", "/var/cache/moss/transcode"),
                ("KOWNIP_TRANSCODE_CACHE_BYTES", "4294967296"),
                ("KOWNIP_TRANSCODE_MAX_CONVERSIONS", "3"),
                ("KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES", "268435456"),
            ],
            want: Some(Config {
                http_addr: "127.0.0.1:9090".into(),
                data_dir: "/var/lib/moss".into(),
                db_driver: "postgres".into(),
                db_dsn: "postgres://moss@localhost/moss".into(),
                log_level: "debug".into(),
                log_dir: "/var/lib/moss/logs".into(),
                segment_duration_ms: 6000,
                playback_link_ttl: 90 * MINUTE,
                session_idle: 45 * SECOND,
                session_drop: 10 * MINUTE,
                ffmpeg_path: "/usr/bin/ffmpeg".into(),
                ffmpeg_explicit: true,
                transcode_work_dir: "/var/cache/moss/transcode".into(),
                transcode_cache_bytes: 4294967296,
                transcode_max_conversions: 3,
                media_cache_bytes: 256 << 20,
                ..defaults()
            }),
            want_err: "",
        },
        Case {
            name: "auth settings",
            env: vec![
                ("KOWNIP_ACCOUNTS_SESSION_TTL", "1h"),
                ("KOWNIP_ACCOUNTS_SESSION_MAX_AGE", "2h"),
                ("KOWNIP_ACCOUNTS_COOKIE_SECURE", "true"),
            ],
            want: Some(Config {
                auth_session_ttl: Duration(3600 * 1_000_000_000),
                auth_session_max_age: Duration(2 * 3600 * 1_000_000_000),
                cookie_secure: true,
                ..defaults()
            }),
            want_err: "",
        },
        Case {
            name: "postgres requires a DSN",
            env: vec![("KOWNIP_SERVER_DB_DRIVER", "postgres")],
            want: None,
            want_err: "KOWNIP_SERVER_DB_DSN",
        },
        Case {
            name: "invalid driver",
            env: vec![("KOWNIP_SERVER_DB_DRIVER", "mysql")],
            want: None,
            want_err: "KOWNIP_SERVER_DB_DRIVER",
        },
        Case {
            name: "invalid log level",
            env: vec![("KOWNIP_SERVER_LOG_LEVEL", "verbose")],
            want: None,
            want_err: "KOWNIP_SERVER_LOG_LEVEL",
        },
        Case {
            name: "invalid listen address",
            env: vec![("KOWNIP_SERVER_HTTP_ADDR", "8080")],
            want: None,
            want_err: "host:port",
        },
        Case {
            name: "unparsable playback link ttl",
            env: vec![("KOWNIP_PLAYBACK_LINK_TTL", "long")],
            want: None,
            want_err: "KOWNIP_PLAYBACK_LINK_TTL",
        },
        Case {
            name: "negative playback link ttl",
            env: vec![("KOWNIP_PLAYBACK_LINK_TTL", "-1h")],
            want: None,
            want_err: "KOWNIP_PLAYBACK_LINK_TTL",
        },
        Case {
            name: "unparsable session idle",
            env: vec![("KOWNIP_ACCOUNTS_SESSION_IDLE", "soon")],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_SESSION_IDLE",
        },
        Case {
            name: "unparsable session drop",
            env: vec![("KOWNIP_ACCOUNTS_SESSION_DROP", "later")],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_SESSION_DROP",
        },
        Case {
            name: "unparsable auth session ttl",
            env: vec![("KOWNIP_ACCOUNTS_SESSION_TTL", "long")],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_SESSION_TTL",
        },
        Case {
            name: "negative auth session ttl",
            env: vec![("KOWNIP_ACCOUNTS_SESSION_TTL", "-1h")],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_SESSION_TTL",
        },
        Case {
            name: "unparsable auth session max age",
            env: vec![("KOWNIP_ACCOUNTS_SESSION_MAX_AGE", "long")],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_SESSION_MAX_AGE",
        },
        Case {
            name: "negative auth session max age",
            env: vec![("KOWNIP_ACCOUNTS_SESSION_MAX_AGE", "-1h")],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_SESSION_MAX_AGE",
        },
        Case {
            name: "max age shorter than ttl",
            env: vec![
                ("KOWNIP_ACCOUNTS_SESSION_TTL", "2h"),
                ("KOWNIP_ACCOUNTS_SESSION_MAX_AGE", "1h"),
            ],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_SESSION_MAX_AGE must not be shorter",
        },
        Case {
            name: "unparsable cookie secure",
            env: vec![("KOWNIP_ACCOUNTS_COOKIE_SECURE", "maybe")],
            want: None,
            want_err: "KOWNIP_ACCOUNTS_COOKIE_SECURE",
        },
        Case {
            name: "unparsable segment duration",
            env: vec![("KOWNIP_TRANSCODE_SEGMENT_DURATION_MS", "soon")],
            want: None,
            want_err: "KOWNIP_TRANSCODE_SEGMENT_DURATION_MS",
        },
        Case {
            name: "unparsable transcode cache size",
            env: vec![("KOWNIP_TRANSCODE_CACHE_BYTES", "lots")],
            want: None,
            want_err: "KOWNIP_TRANSCODE_CACHE_BYTES",
        },
        Case {
            name: "negative transcode cache size",
            env: vec![("KOWNIP_TRANSCODE_CACHE_BYTES", "-1")],
            want: None,
            want_err: "KOWNIP_TRANSCODE_CACHE_BYTES",
        },
        Case {
            name: "unparsable media cache size",
            env: vec![("KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES", "lots")],
            want: None,
            want_err: "KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES",
        },
        Case {
            name: "media cache size of zero",
            env: vec![("KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES", "0")],
            want: None,
            want_err: "KOWNIP_PLAYBACK_MEDIA_CACHE_BYTES",
        },
        Case {
            name: "unparsable task workers",
            env: vec![("KOWNIP_JOBS_WORKERS", "many")],
            want: None,
            want_err: "KOWNIP_JOBS_WORKERS",
        },
        Case {
            name: "bad task aging threshold",
            env: vec![("KOWNIP_JOBS_AGE_AFTER", "0s")],
            want: None,
            want_err: "KOWNIP_JOBS_AGE_AFTER",
        },
        Case {
            name: "zero job history age",
            env: vec![("KOWNIP_JOBS_MAX_AGE", "0s")],
            want: None,
            want_err: "KOWNIP_JOBS_MAX_AGE",
        },
        Case {
            name: "unparsable job log age",
            env: vec![("KOWNIP_JOBS_LOG_MAX_AGE", "week")],
            want: None,
            want_err: "KOWNIP_JOBS_LOG_MAX_AGE",
        },
        Case {
            name: "negative finished jobs kept",
            env: vec![("KOWNIP_JOBS_KEEP", "-1")],
            want: None,
            want_err: "KOWNIP_JOBS_KEEP",
        },
        Case {
            name: "tmdb task share over 100 percent",
            env: vec![("KOWNIP_METADATA_TMDB_TASK_SHARE", "150")],
            want: None,
            want_err: "KOWNIP_METADATA_TMDB_TASK_SHARE",
        },
        Case {
            name: "negative task tmdb slots",
            env: vec![("KOWNIP_JOBS_TMDB_SLOTS", "-1")],
            want: None,
            want_err: "KOWNIP_JOBS_TMDB_SLOTS",
        },
        Case {
            name: "unparsable number of video conversions",
            env: vec![("KOWNIP_TRANSCODE_MAX_CONVERSIONS", "many")],
            want: None,
            want_err: "KOWNIP_TRANSCODE_MAX_CONVERSIONS",
        },
        Case {
            name: "number of video conversions below -1",
            env: vec![("KOWNIP_TRANSCODE_MAX_CONVERSIONS", "-2")],
            want: None,
            want_err: "KOWNIP_TRANSCODE_MAX_CONVERSIONS",
        },
    ];

    let home = TempDir::new().unwrap();
    for case in cases {
        let env = test_env(&case.env, home.path());
        let result = load_with(&env).and_then(|cfg| cfg.validate().map(|()| cfg));
        match (result, case.want) {
            (Ok(cfg), Some(want)) => assert_eq!(cfg, want, "case {}", case.name),
            (Ok(_), None) => panic!("case {}: got no error, want one", case.name),
            (Err(err), None) => assert!(
                err.message().contains(case.want_err),
                "case {}: error {:?} does not contain {:?}",
                case.name,
                err.message(),
                case.want_err
            ),
            (Err(err), Some(_)) => panic!("case {}: unexpected error {err:?}", case.name),
        }
    }
}

#[test]
fn tmdb_local_key() {
    let home = TempDir::new().unwrap();
    let dir = home.path().join(".config");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("moss-tmdb-key");
    std::fs::write(&path, "local-key\n").unwrap();

    let mut env = test_env(
        &[
            ("KOWNIP_METADATA_TMDB_API_KEY", ""),
            ("KOWNIP_METADATA_TMDB_API_KEY_FILE", ""),
        ],
        home.path(),
    );
    let key = tmdb_secret(&env).unwrap();
    assert_eq!(key.reveal(), "local-key", "local key not loaded");

    env.vars.insert(
        "KOWNIP_METADATA_TMDB_API_KEY".to_string(),
        "override".to_string(),
    );
    let key = tmdb_secret(&env).unwrap();
    assert_eq!(key.reveal(), "override", "environment key not used");

    env.vars
        .insert("KOWNIP_METADATA_TMDB_API_KEY".to_string(), String::new());
    std::fs::write(&path, " \n").unwrap();
    assert!(tmdb_secret(&env).is_err(), "empty local key accepted");
}

#[test]
fn community_sources_are_off_unless_set_true() {
    let home = TempDir::new().unwrap();
    let cfg = load_with(&test_env(&[], home.path())).unwrap();
    assert!(
        !cfg.segments_introdb
            && !cfg.segments_theintrodb
            && !cfg.segments_aniskip
            && !cfg.segments_trust_community,
        "community sources are opt-in"
    );

    let cfg = load_with(&test_env(
        &[
            ("KOWNIP_SEGMENTS_INTRODB", "true"),
            ("KOWNIP_SEGMENTS_TRUST_COMMUNITY", "true"),
        ],
        home.path(),
    ))
    .unwrap();
    assert!(cfg.segments_introdb && cfg.segments_trust_community);

    // A config built in code stays offline.
    assert!(!Config::default().segments_introdb);
}

/// The three states are told apart: an upgrade may turn acquisition on only
/// when nobody chose.
#[test]
fn acquisition_is_off_and_not_chosen_until_set() {
    let home = TempDir::new().unwrap();
    let load = |value: &str| {
        load_with(&test_env(
            &[("KOWNIP_ACQUISITION_ENABLED", value)],
            home.path(),
        ))
        .map(|cfg| cfg.acquisition_enabled)
    };
    assert_eq!(load("").unwrap(), None);
    assert_eq!(load("true").unwrap(), Some(true));
    assert_eq!(load("false").unwrap(), Some(false));
    assert!(load("maybe").is_err());

    let off = Config {
        acquisition_enabled: Some(false),
        ..Config::default()
    };
    let stored = HashMap::from([("KOWNIP_ACQUISITION_ENABLED".to_string(), "true".to_string())]);
    let cfg = crate::registry::apply_stored(&off, &stored).unwrap();
    assert_eq!(cfg.acquisition_enabled, Some(true));
}

#[test]
fn load_playback_defaults() {
    let home = TempDir::new().unwrap();
    let load = |vars: &[(&str, &str)]| {
        let mut all: Vec<(&str, &str)> = Vec::new();
        all.extend_from_slice(vars);
        let env = test_env(&all, home.path());
        load_with(&env)
    };

    let cfg = load(&[
        ("KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_MODE", "always"),
        ("KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_LANGUAGE", "fr"),
        ("KOWNIP_PLAYBACK_AUDIO_USE_DEFAULT_TRACK", "false"),
        ("KOWNIP_PLAYBACK_SAVE_TITLES", "false"),
        ("KOWNIP_PLAYBACK_RESUME_MIN_PERCENT", "5"),
        ("KOWNIP_PLAYBACK_RESUME_MAX_PERCENT", "95"),
    ])
    .unwrap();
    assert_eq!(cfg.subtitle_default_mode, "always");
    assert_eq!(cfg.subtitle_default_language, "fr");
    assert!(!cfg.audio_use_default_track);
    assert!(!cfg.save_titles);
    assert_eq!(cfg.resume_min_percent, 5);
    assert_eq!(cfg.resume_max_percent, 95);

    for vars in [
        vec![("KOWNIP_PLAYBACK_SUBTITLE_DEFAULT_MODE", "sometimes")],
        vec![("KOWNIP_PLAYBACK_AUDIO_USE_DEFAULT_TRACK", "maybe")],
        vec![("KOWNIP_PLAYBACK_RESUME_MAX_PERCENT", "0")],
        vec![("KOWNIP_PLAYBACK_RESUME_MAX_PERCENT", "101")],
        vec![("KOWNIP_PLAYBACK_RESUME_MIN_PERCENT", "-1")],
    ] {
        assert!(
            load(&vars).is_err(),
            "load({vars:?}) accepted an invalid value"
        );
    }
}

#[test]
fn the_release_limits_and_the_rss_interval_load_and_refuse_bad_values() {
    let home = TempDir::new().unwrap();
    let load = |vars: &[(&str, &str)]| load_with(&test_env(vars, home.path()));

    let cfg = load(&[
        ("KOWNIP_ACQUISITION_MINIMUM_AGE_MINUTES", "30"),
        ("KOWNIP_ACQUISITION_RETENTION_DAYS", "3000"),
        ("KOWNIP_ACQUISITION_MAXIMUM_SIZE_MB", "80000"),
        ("KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES", "10"),
        ("KOWNIP_ACQUISITION_USENET_CACHE_BYTES", "1073741824"),
    ])
    .unwrap();
    assert_eq!(cfg.acquisition_minimum_age_minutes, 30);
    assert_eq!(cfg.acquisition_retention_days, 3000);
    assert_eq!(cfg.acquisition_maximum_size_mb, 80_000);
    assert_eq!(cfg.acquisition_rss_interval_minutes, 10);
    assert_eq!(cfg.acquisition_usenet_cache_bytes, 1 << 30);

    let off = load(&[
        ("KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES", "0"),
        ("KOWNIP_ACQUISITION_USENET_CACHE_BYTES", "0"),
    ])
    .unwrap();
    assert_eq!(off.acquisition_rss_interval_minutes, 0);
    assert_eq!(off.acquisition_usenet_cache_bytes, 0);
    let unset = load(&[]).unwrap();
    assert_eq!(unset.acquisition_usenet_cache_bytes, 8 << 30);

    for (key, bad) in [
        ("KOWNIP_ACQUISITION_MINIMUM_AGE_MINUTES", "-1"),
        ("KOWNIP_ACQUISITION_MINIMUM_AGE_MINUTES", "43201"),
        ("KOWNIP_ACQUISITION_RETENTION_DAYS", "-1"),
        ("KOWNIP_ACQUISITION_RETENTION_DAYS", "ten"),
        ("KOWNIP_ACQUISITION_MAXIMUM_SIZE_MB", "-1"),
        ("KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES", "-1"),
        ("KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES", "1"),
        ("KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES", "9"),
        ("KOWNIP_ACQUISITION_RSS_INTERVAL_MINUTES", "1441"),
        ("KOWNIP_ACQUISITION_USENET_CACHE_BYTES", "-1"),
        ("KOWNIP_ACQUISITION_USENET_CACHE_BYTES", "8G"),
    ] {
        assert!(load(&[(key, bad)]).is_err(), "{key}={bad} was accepted");
    }
}

#[test]
fn the_snapshot_schedule_defaults_to_a_day_and_is_never_manual() {
    let home = TempDir::new().unwrap();
    let load = |vars: &[(&str, &str)]| load_with(&test_env(vars, home.path()));

    assert_eq!(load(&[]).unwrap().snapshot_schedule().text(), "24h0m0s");
    assert_eq!(
        load(&[("KOWNIP_JOBS_SNAPSHOT_SCHEDULE", "0 3 * * *")])
            .unwrap()
            .snapshot_schedule()
            .text(),
        "0 3 * * *"
    );
    assert_eq!(
        load(&[("KOWNIP_JOBS_SNAPSHOT_SCHEDULE", "6h")])
            .unwrap()
            .snapshot_schedule()
            .text(),
        "6h0m0s"
    );
    for bad in ["manual", "never", "10s"] {
        assert!(
            load(&[("KOWNIP_JOBS_SNAPSHOT_SCHEDULE", bad)]).is_err(),
            "{bad:?} was accepted as a snapshot schedule"
        );
    }
}

#[test]
fn public_url_loads_and_validates() {
    let home = TempDir::new().unwrap();
    let load = |vars: &[(&str, &str)]| load_with(&test_env(vars, home.path()));

    let cfg = load(&[("KOWNIP_SERVER_PUBLIC_URL", " https://media.example.com ")]).unwrap();
    assert_eq!(cfg.public_url, "https://media.example.com");
    cfg.validate().expect("valid public URL");
    assert!(cfg.public_url().is_some());

    let cfg = load(&[("KOWNIP_SERVER_PUBLIC_URL", "ftp://x")]).unwrap();
    let err = cfg.validate().unwrap_err().to_string();
    assert!(err.contains("KOWNIP_SERVER_PUBLIC_URL"), "{err}");
    assert!(cfg.public_url().is_none());

    let cfg = load(&[]).unwrap();
    assert_eq!(cfg.public_url, "");
    assert!(cfg.public_url().is_none());
}

#[test]
fn trusted_proxies_load_and_validate() {
    let home = TempDir::new().unwrap();
    let load = |vars: &[(&str, &str)]| load_with(&test_env(vars, home.path()));

    let cfg = load(&[]).unwrap();
    assert_eq!(cfg.trusted_proxies, "127.0.0.0/8, ::1");
    cfg.validate().expect("valid default list");

    let cfg = load(&[("KOWNIP_SERVER_TRUSTED_PROXIES", "10.0.3.100, 127.0.0.1")]).unwrap();
    cfg.validate().expect("valid list");

    let cfg = load(&[("KOWNIP_SERVER_TRUSTED_PROXIES", "traefik.local")]).unwrap();
    let err = cfg.validate().unwrap_err().to_string();
    assert!(err.contains("KOWNIP_SERVER_TRUSTED_PROXIES"), "{err}");
}

#[test]
fn metrics_token_loads_from_the_variable_or_its_file() {
    let home = TempDir::new().unwrap();
    let load = |vars: &[(&str, &str)]| load_with(&test_env(vars, home.path()));

    assert!(!load(&[]).unwrap().metrics_token.is_set());
    let cfg = load(&[("KOWNIP_METRICS_TOKEN", "scrape-token")]).unwrap();
    assert_eq!(cfg.metrics_token.reveal(), "scrape-token");

    let file = home.path().join("metrics-token");
    std::fs::write(&file, "from-file\n").unwrap();
    let path = file.to_str().unwrap();
    let cfg = load(&[("KOWNIP_METRICS_TOKEN_FILE", path)]).unwrap();
    assert_eq!(cfg.metrics_token.reveal(), "from-file");

    let err = load(&[
        ("KOWNIP_METRICS_TOKEN", "scrape-token"),
        ("KOWNIP_METRICS_TOKEN_FILE", path),
    ])
    .unwrap_err()
    .to_string();
    assert!(err.contains("KOWNIP_METRICS_TOKEN"), "{err}");
}

#[test]
fn apps_find_the_server_unless_told_otherwise() {
    let home = TempDir::new().unwrap();
    let load = |vars: &[(&str, &str)]| load_with(&test_env(vars, home.path()));
    let cfg = load(&[]).unwrap();
    assert!(cfg.local_discovery);
    assert_eq!(cfg.local_discovery_port, 0);
    let cfg = load(&[
        ("KOWNIP_LOCAL_DISCOVERY", "false"),
        ("KOWNIP_LOCAL_DISCOVERY_PORT", "23976"),
    ])
    .unwrap();
    assert!(!cfg.local_discovery);
    assert_eq!(cfg.local_discovery_port, 23976);
    assert!(load(&[("KOWNIP_LOCAL_DISCOVERY_PORT", "65536")]).is_err());
    assert!(!Config::default().local_discovery, "tests stay silent");
}
