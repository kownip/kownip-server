//! Command kownip-mocks serves kownip's stand-ins for outside services to a
//! local moss, so `./dev offline` runs with no network and no keys.
//!
//! Two listeners:
//!
//! - `--tmdb-addr` (127.0.0.1:18090): the fake TMDB and TVDB API. Point moss
//!   at it with `KOWNIP_METADATA_TMDB_BASE_URL=<printed URL>/3` (as with the
//!   real API, the base URL ends in `/3`) and any non-empty
//!   `KOWNIP_METADATA_TMDB_API_KEY`; the TVDB API is under `/tvdb/v4`. Its
//!   control routes are under `/3/__stub/`.
//! - `--mocks-addr` (127.0.0.1:18091): the mock indexer (`/newznab/api`,
//!   `/torznab/api`; moss's base URL is `<addr>/newznab` or `<addr>/torznab`),
//!   the mock SABnzbd (`/sabnzbd/api`; moss's URL base `/sabnzbd`) and their
//!   control routes `GET /__mocks/state`, `PUT /__mocks/scenario` and
//!   `POST /__mocks/downloads/next` (see `kownip_mocks::services`).
//!
//! Flags (Go syntax as the old tmdb-stub: `-name X`, `--name X`, `-name=X`;
//! its `-addr` is still accepted for `--tmdb-addr`):
//!
//! - `--tmdb-only`: no indexer, no SABnzbd and no `--mocks-addr` listener
//!   (`./dev offline`, where a download would land in real library folders);
//!   the flags about them have no effect.
//! - `--catalogue <dir>` (repeatable, one per seed layer, in order): loads
//!   `<dir>/titles.json` and its `images/` over the built-in titles, for the
//!   TMDB fake and as the titles the indexer lists releases for.
//! - `--scenario <name|file.toml>`: how the indexer and SABnzbd behave
//!   (`mocks/scenarios/`, built in); default `$KOWNIP_MOCKS_SCENARIO`, else
//!   `realistic`.
//! - `--seed <n>` (1): every random choice, so a run repeats.
//! - `--speed <x>` (1): download time runs `x` times as fast.
//! - `--api-key <key>`: the key of the indexer and SABnzbd. The default,
//!   `0123456789abcdef0123456789abcdef`, is printed at start: it is no secret.
//! - `--complete-dir <dir>`: SABnzbd's complete folder, made if missing;
//!   default `<OS temp dir>/kownip-mocks/complete`.
//! - `--media-cache <dir>`: the seed media cache whose `library/` tree gives
//!   a finished download its film or episode; default
//!   `$KOWNIP_SEED_MEDIA_CACHE`, else `.seed-cache` in the main checkout (as
//!   `scripts/dev/seed-media.mjs`). A release the cache has no file for, or
//!   every release when there is no cache, gets a bundled 15 KB clip
//!   (`tests/fixtures/media/two-audio.mp4`).
//!
//! A scenario or catalogue that cannot be loaded stops the start (exit 1)
//! with its name or path and what is wrong; a bad flag exits 2.
//! `KOWNIP_MOCKS_LOG` sets the log level (`info`: one line per job change;
//! `debug`: also one line per request, the API key hidden).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use kownip_mocks::sabnzbd::{Clock, JobState, JobView, MediaSource};
use kownip_mocks::scenario::{self, Scenario};
use kownip_mocks::services::{Mocks, Setup, DEFAULT_API_KEY, DEFAULT_SEED};

const NAME: &str = "kownip-mocks";
const USAGE: &str =
    "usage: kownip-mocks [--tmdb-addr host:port] [--mocks-addr host:port | --tmdb-only] \
[--catalogue dir]... [--scenario name|file.toml] [--seed n] [--speed x] [--api-key key] \
[--complete-dir dir] [--media-cache dir]";

/// The clip a download gets when the seed media has no file for it.
const FALLBACK_CLIP: &[u8] = include_bytes!("../../tests/fixtures/media/two-audio.mp4");

/// What the flags and the environment ask for.
#[derive(Debug)]
struct Config {
    /// The fake TMDB and TVDB API, on a port of its own.
    tmdb: SocketAddr,
    /// The indexer and download-client mocks, on one port; none with
    /// `--tmdb-only`.
    mocks: Option<SocketAddr>,
    /// The seed catalogue layers, in order.
    catalogues: Vec<PathBuf>,
    /// A scenario name or file.
    scenario: String,
    seed: u64,
    speed: f64,
    api_key: String,
    complete_dir: Option<PathBuf>,
    media_cache: Option<PathBuf>,
}

impl Config {
    const DEFAULT_TMDB: &'static str = "127.0.0.1:18090";
    const DEFAULT_MOCKS: &'static str = "127.0.0.1:18091";

    /// Reads the flags (the program name already skipped); `scenario_env`
    /// is `KOWNIP_MOCKS_SCENARIO`.
    fn parse(
        args: impl Iterator<Item = String>,
        scenario_env: Option<String>,
    ) -> Result<Config, String> {
        let mut tmdb = Self::DEFAULT_TMDB.to_string();
        let mut mocks = Self::DEFAULT_MOCKS.to_string();
        let mut tmdb_only = false;
        let mut catalogues = Vec::new();
        let mut scenario = scenario_env
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| scenario::DEFAULT.to_string());
        let mut seed = DEFAULT_SEED;
        let mut speed = 1.0;
        let mut api_key = DEFAULT_API_KEY.to_string();
        let mut complete_dir = None;
        let mut media_cache = None;
        let mut args = args;
        while let Some(arg) = args.next() {
            if !arg.starts_with('-') {
                return Err(format!("unexpected argument {arg:?}; {USAGE}"));
            }
            let flag = arg.trim_start_matches('-');
            let (name, inline) = match flag.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (flag, None),
            };
            let mut value = || match inline.clone() {
                Some(value) => Ok(value),
                None => args
                    .next()
                    .ok_or_else(|| format!("flag needs an argument: -{name}")),
            };
            match name {
                // `addr` is the old tmdb-stub flag.
                "tmdb-addr" | "addr" => tmdb = value()?,
                "mocks-addr" => mocks = value()?,
                "tmdb-only" if inline.is_none() => tmdb_only = true,
                "catalogue" => catalogues.push(PathBuf::from(value()?)),
                "scenario" => scenario = value()?,
                "seed" => {
                    let v = value()?;
                    seed = v.parse().map_err(|e| format!("invalid -seed {v:?}: {e}"))?;
                }
                "speed" => {
                    let v = value()?;
                    speed = v
                        .parse::<f64>()
                        .ok()
                        .filter(|s| s.is_finite() && *s > 0.0)
                        .ok_or_else(|| format!("invalid -speed {v:?}: a number above 0"))?;
                }
                "api-key" => {
                    api_key = value()?;
                    if api_key.is_empty() {
                        return Err("invalid -api-key: empty".into());
                    }
                }
                "complete-dir" => complete_dir = Some(PathBuf::from(value()?)),
                "media-cache" => media_cache = Some(PathBuf::from(value()?)),
                _ => return Err(format!("unknown flag {arg:?}; {USAGE}")),
            }
        }
        let parse = |flag: &str, value: &str| {
            value
                .parse::<SocketAddr>()
                .map_err(|e| format!("invalid -{flag} {value:?}: {e}"))
        };
        Ok(Config {
            tmdb: parse("tmdb-addr", &tmdb)?,
            mocks: match tmdb_only {
                true => None,
                false => Some(parse("mocks-addr", &mocks)?),
            },
            catalogues,
            scenario,
            seed,
            speed,
            api_key,
            complete_dir,
            media_cache,
        })
    }
}

async fn bind(service: &str, addr: SocketAddr) -> Result<tokio::net::TcpListener, String> {
    tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("{service}: listen on {addr}: {e}"))
}

/// Writes the bundled clip into `dir` (written whole, then renamed, so two
/// instances never read half a file); its path.
fn write_fallback(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join("fallback-clip.mp4");
    let partial = dir.join(format!("fallback-clip.mp4.{}", std::process::id()));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&partial, FALLBACK_CLIP))
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|e| format!("write the fallback clip in {}: {e}", dir.display()))?;
    Ok(path)
}

/// Loads everything, binds every service, then serves them until one fails.
async fn run(config: Config) -> Result<(), String> {
    let catalogue = kownip_mocks::tmdb::Catalogue::with_layers(&config.catalogues)
        .map_err(|e| format!("catalogue: {e}"))?;
    let downloads = match config.mocks {
        Some(addr) => Some((load_mocks(&config, &catalogue)?, addr)),
        None => None,
    };

    let tmdb = bind("tmdb", config.tmdb).await?;
    let services = match downloads {
        Some((loaded, addr)) => Some((loaded, addr, bind("mocks", addr).await?)),
        None => None,
    };

    println!("{NAME}: tmdb: serving on http://{}", config.tmdb);
    println!(
        "{NAME}: tmdb: KOWNIP_METADATA_TMDB_BASE_URL=http://{}/3",
        config.tmdb
    );
    for dir in &config.catalogues {
        println!("{NAME}: tmdb: catalogue {}", dir.display());
    }
    println!("{NAME}: tmdb: {} titles", catalogue.titles().len());

    let serve_mocks = async {
        let Some((loaded, addr, listener)) = services else {
            return Ok(());
        };
        loaded.describe(&config, addr);
        tokio::spawn(watch_jobs(loaded.mocks.clone(), loaded.media));
        let app = loaded
            .mocks
            .router()
            .layer(axum::middleware::from_fn(log_request));
        axum::serve(listener, app)
            .await
            .map_err(|e| format!("mocks: {e}"))
    };
    let serve_tmdb = async {
        kownip_mocks::tmdb::serve(tmdb, catalogue.into_titles())
            .await
            .map_err(|e| format!("tmdb: {e}"))
    };
    tokio::try_join!(serve_mocks, serve_tmdb).map(|_| ())
}

/// The indexer and SABnzbd, and what they were loaded from.
struct Loaded {
    mocks: Mocks,
    media: MediaSource,
    complete_dir: PathBuf,
    /// The `library/` tree of the seed media cache, when there is a cache.
    library: Option<PathBuf>,
    films: usize,
    episodes: usize,
}

/// Loads the scenario and the seed media for the indexer and SABnzbd.
fn load_mocks(
    config: &Config,
    catalogue: &kownip_mocks::tmdb::Catalogue,
) -> Result<Loaded, String> {
    let scenario = Scenario::load(&config.scenario).map_err(|e| e.to_string())?;
    let work = std::env::temp_dir().join(NAME);
    let complete_dir = config
        .complete_dir
        .clone()
        .unwrap_or_else(|| work.join("complete"));
    std::fs::create_dir_all(&complete_dir)
        .map_err(|e| format!("complete folder {}: {e}", complete_dir.display()))?;
    let complete_dir = complete_dir.canonicalize().unwrap_or(complete_dir);
    let fallback = write_fallback(&work)?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cache = config.media_cache.clone().or_else(|| {
        let env = std::env::var("KOWNIP_SEED_MEDIA_CACHE").ok();
        kownip_mocks::seed::seed_cache(env.as_deref(), &cwd)
    });
    let library = cache.as_ref().map(|c| c.join("library"));
    let (media, found) = match library.as_ref().filter(|l| l.is_dir()) {
        Some(library) => {
            kownip_mocks::seed::media_from_library(library, catalogue.titles(), fallback.clone())
        }
        None => (MediaSource::new(fallback.clone()), Default::default()),
    };

    let mut setup = Setup::new(&complete_dir, media.clone());
    setup.api_key = config.api_key.clone();
    setup.titles = kownip_mocks::seed::indexer_titles(catalogue.titles());
    setup.seed = config.seed;
    setup.clock = Clock::tokio_with_speed(config.speed);
    setup.scenario = scenario;
    Ok(Loaded {
        mocks: Mocks::new(setup),
        media,
        complete_dir,
        library,
        films: found.films,
        episodes: found.episodes,
    })
}

impl Loaded {
    /// Prints what is served on `addr`.
    fn describe(&self, config: &Config, addr: SocketAddr) {
        let s = self.mocks.scenario();
        println!("{NAME}: mocks: serving on http://{addr}");
        println!(
            "{NAME}: mocks: newznab http://{addr}/newznab, torznab http://{addr}/torznab ({} releases), sabnzbd http://{addr}/sabnzbd",
            self.mocks.indexer().releases().len()
        );
        println!(
            "{NAME}: mocks: api key {} (indexer and sabnzbd; a dev key, not a secret)",
            config.api_key
        );
        println!(
            "{NAME}: mocks: scenario {}: {} (seed {}, speed x{})",
            s.name, s.description, config.seed, config.speed
        );
        println!(
            "{NAME}: mocks: complete folder {}",
            self.complete_dir.display()
        );
        match &self.library {
            Some(library) if self.films + self.episodes > 0 => println!(
                "{NAME}: mocks: media: {} films and {} episode files from {}; other releases get the bundled clip",
                self.films,
                self.episodes,
                library.display()
            ),
            Some(library) => println!(
                "{NAME}: mocks: media: no films in {} (run `node scripts/dev/seed-media.mjs fetch`); every download gets the bundled 15 KB clip",
                library.display()
            ),
            None => println!(
                "{NAME}: mocks: media: no seed media cache found; every download gets the bundled 15 KB clip"
            ),
        }
        println!(
            "{NAME}: mocks: control: GET http://{addr}/__mocks/state, PUT /__mocks/scenario, POST /__mocks/downloads/next"
        );
    }
}

/// `query`, decoded, with every API key hidden: the `apikey` parameter and
/// any `apikey=` inside a value (the NZB link `addurl` is given).
fn redacted(query: &str) -> String {
    url::form_urlencoded::parse(query.as_bytes())
        .map(|(k, v)| {
            if k.eq_ignore_ascii_case("apikey") {
                format!("{k}=***")
            } else {
                format!("{k}={}", hide_keys(&v))
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// `text` with what follows each `apikey=` (up to `&`) replaced by `***`.
fn hide_keys(text: &str) -> String {
    const KEY: &str = "apikey=";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.to_ascii_lowercase().find(KEY) {
        out.push_str(&rest[..at + KEY.len()]);
        out.push_str("***");
        rest = &rest[at + KEY.len()..];
        rest = rest.find('&').map_or("", |end| &rest[end..]);
    }
    out.push_str(rest);
    out
}

/// One debug line per request: method, path, query (key hidden), status
/// and time.
async fn log_request(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();
    let query = request.uri().query().map(redacted);
    let start = std::time::Instant::now();
    let response = next.run(request).await;
    tracing::debug!(
        "{method} {path}{} -> {} in {} ms",
        query.map(|q| format!("?{q}")).unwrap_or_default(),
        response.status().as_u16(),
        start.elapsed().as_millis()
    );
    response
}

/// What a job looks like, to tell when it changes.
fn phase(job: &JobView) -> (JobState, bool) {
    (job.state, job.stalled && job.state == JobState::Downloading)
}

/// Logs a short line each time a job is added or changes state, checking
/// once a second (reading the jobs also writes the files of the ones that
/// completed, so they land without a client asking).
async fn watch_jobs(mocks: Mocks, media: MediaSource) {
    let mut seen: HashMap<String, (JobState, bool)> = HashMap::new();
    let complete = mocks.sabnzbd().complete_dir().to_path_buf();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tick.tick().await;
        for job in mocks.sabnzbd().jobs().await {
            let now = phase(&job);
            let before = seen.insert(job.nzo_id.clone(), now);
            if before == Some(now) {
                continue;
            }
            let (state, stalled) = now;
            let what = if stalled {
                "Downloading (stalled)".to_string()
            } else {
                format!("{state:?}")
            };
            let detail = match state {
                JobState::Completed => {
                    let files: Vec<String> = job
                        .files
                        .iter()
                        .map(|f| f.strip_prefix(&complete).unwrap_or(f).display().to_string())
                        .collect();
                    let source = if media.file_for(&job.name) == media.fallback() {
                        "the bundled clip: no seed media matched"
                    } else {
                        "seed media"
                    };
                    format!(": {} ({source})", files.join(", "))
                }
                JobState::Failed => format!(": {}", job.fail_message.unwrap_or_default()),
                _ => String::new(),
            };
            match before {
                None => tracing::info!(
                    "job {} added: {} [{}], will end {:?}; {what}{detail}",
                    job.nzo_id,
                    job.name,
                    job.category,
                    job.outcome
                ),
                Some(_) => tracing::info!("job {} {}: {what}{detail}", job.nzo_id, job.name),
            }
        }
    }
}

/// Logs to stderr at `KOWNIP_MOCKS_LOG` (default `info`) for this program,
/// warnings only for the libraries under it.
fn init_logging() -> Result<(), String> {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    let level = match std::env::var("KOWNIP_MOCKS_LOG") {
        Ok(v) if !v.trim().is_empty() => v.trim().parse::<tracing::Level>().map_err(|_| {
            format!("invalid KOWNIP_MOCKS_LOG {v:?}: error, warn, info, debug or trace")
        })?,
        _ => tracing::Level::INFO,
    };
    let filter = tracing_subscriber::filter::Targets::new()
        .with_target("kownip_mocks", level)
        .with_default(tracing::Level::WARN);
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
                .with_target(false),
        )
        .with(filter)
        .init();
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let parsed = Config::parse(
        std::env::args().skip(1),
        std::env::var("KOWNIP_MOCKS_SCENARIO").ok(),
    )
    .and_then(|config| init_logging().map(|()| config));
    let config = match parsed {
        Ok(config) => config,
        Err(message) => {
            eprintln!("{NAME}: {message}");
            return ExitCode::from(2);
        }
    };
    match run(config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{NAME}: {message}");
            ExitCode::FAILURE
        }
    }
}
