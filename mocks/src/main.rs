//! Command kownip-mocks serves kownip's stand-ins for outside services to a
//! local moss, so `./dev offline` runs with no network and no keys.
//!
//! Today it serves one service: the fake TMDB and TVDB API, from a small
//! built-in catalogue, on its own port (`--tmdb-addr`, 127.0.0.1:18090 by
//! default). Point moss at it with `KOWNIP_METADATA_TMDB_BASE_URL=<printed
//! URL>/3` (as with the real API, the base URL ends in `/3`) and any non-empty
//! `KOWNIP_METADATA_TMDB_API_KEY`; the TVDB API is under `/tvdb/v4`. Its control
//! routes are under `/3/__stub/`.
//!
//! `--catalogue <dir>` (repeatable, one per seed layer, applied in order) loads
//! `<dir>/titles.json` and its `images/` over the built-in titles: a record
//! with a known kind and id replaces the title. A layer that cannot be loaded
//! stops the start with the file and what is wrong.
//!
//! `--mocks-addr` (127.0.0.1:18091 by default) is reserved for the other
//! services, one server with a path per service: the indexers (`/newznab/api`,
//! `/torznab/api`), the download clients (`/sabnzbd/api`) and their `/__mocks/`
//! control routes. Nothing listens there yet.
//!
//! Flags use the Go syntax of the old tmdb-stub (`-name X`, `--name X`,
//! `-name=X`); its `-addr` is still accepted for `--tmdb-addr`.

use std::net::SocketAddr;
use std::process::ExitCode;

const NAME: &str = "kownip-mocks";
const USAGE: &str =
    "usage: kownip-mocks [--tmdb-addr host:port] [--mocks-addr host:port] [--catalogue dir]...";

/// Where each service listens.
#[derive(Debug)]
struct Config {
    /// The fake TMDB and TVDB API, on a port of its own.
    tmdb: SocketAddr,
    /// The indexer and download-client mocks, on one port.
    mocks: SocketAddr,
    /// The seed catalogue layers for the TMDB and TVDB fake, in order.
    catalogues: Vec<std::path::PathBuf>,
}

impl Config {
    const DEFAULT_TMDB: &'static str = "127.0.0.1:18090";
    const DEFAULT_MOCKS: &'static str = "127.0.0.1:18091";

    /// Reads the flags (the program name already skipped).
    fn parse(args: impl Iterator<Item = String>) -> Result<Config, String> {
        let mut tmdb = Self::DEFAULT_TMDB.to_string();
        let mut mocks = Self::DEFAULT_MOCKS.to_string();
        let mut catalogues = Vec::new();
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
                "catalogue" => catalogues.push(std::path::PathBuf::from(value()?)),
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
            mocks: parse("mocks-addr", &mocks)?,
            catalogues,
        })
    }
}

async fn bind(service: &str, addr: SocketAddr) -> Result<tokio::net::TcpListener, String> {
    tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("{service}: listen on {addr}: {e}"))
}

/// Binds every service, then serves them until one fails.
async fn run(config: Config) -> Result<(), String> {
    let catalogue = kownip_mocks::tmdb::Catalogue::with_layers(&config.catalogues)
        .map_err(|e| format!("tmdb: catalogue: {e}"))?;
    let tmdb = bind("tmdb", config.tmdb).await?;
    println!("{NAME}: tmdb: serving on http://{}", config.tmdb);
    println!(
        "{NAME}: tmdb: KOWNIP_METADATA_TMDB_BASE_URL=http://{}/3",
        config.tmdb
    );
    for dir in &config.catalogues {
        println!("{NAME}: tmdb: catalogue {}", dir.display());
    }
    println!("{NAME}: tmdb: {} titles", catalogue.titles().len());
    println!(
        "{NAME}: indexers and download clients: none yet ({} is reserved for them)",
        config.mocks
    );
    // The services on `config.mocks` will be bound above and joined here with
    // `tokio::try_join!`.
    kownip_mocks::tmdb::serve(tmdb, catalogue.into_titles())
        .await
        .map_err(|e| format!("tmdb: {e}"))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let config = match Config::parse(std::env::args().skip(1)) {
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
