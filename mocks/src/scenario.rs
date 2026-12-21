//! Named scenarios: how the mock indexer and the mock SABnzbd behave
//! together, as TOML files in `mocks/scenarios/`.
//!
//! A scenario file has a one-line `description`, an `[indexer]` table (an
//! [`IndexerBehaviour`]) and a `[downloads]` table (a [`DownloadBehaviour`]).
//! A table left out is the happy path; an unknown field anywhere is an
//! error. The files are built into the library, so a name works from any
//! folder; [`Scenario::load`] also takes the path of a file of one's own.
//!
//! The speed of the binary's clock (`--speed`) is not part of a scenario:
//! the clock is fixed when the mock starts, and a scenario can be switched
//! while it runs.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::indexer::IndexerBehaviour;
use crate::sabnzbd::DownloadBehaviour;

/// The scenario the binary starts with when none is named.
pub const DEFAULT: &str = "realistic";

/// The built-in scenarios: name and TOML text.
const BUILT_IN: &[(&str, &str)] = &[
    ("happy", include_str!("../scenarios/happy.toml")),
    ("realistic", include_str!("../scenarios/realistic.toml")),
    (
        "flaky-network",
        include_str!("../scenarios/flaky-network.toml"),
    ),
    (
        "broken-downloads",
        include_str!("../scenarios/broken-downloads.toml"),
    ),
    (
        "slow-indexer",
        include_str!("../scenarios/slow-indexer.toml"),
    ),
    (
        "rate-limited",
        include_str!("../scenarios/rate-limited.toml"),
    ),
    ("empty", include_str!("../scenarios/empty.toml")),
];

/// How the mock indexer and the mock SABnzbd behave.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scenario {
    /// Its name: a built-in name, a file's stem, or `custom` for TOML text.
    pub name: String,
    /// One line on what it is for.
    pub description: String,
    /// How the indexer answers.
    pub indexer: IndexerBehaviour,
    /// How downloads go.
    pub downloads: DownloadBehaviour,
}

/// The file's shape.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    description: String,
    #[serde(default)]
    indexer: IndexerBehaviour,
    #[serde(default)]
    downloads: DownloadBehaviour,
}

/// Why a scenario cannot be used: which one, and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScenarioError {
    /// The name or path asked for.
    pub scenario: String,
    /// What is wrong (TOML errors give line and column).
    pub message: String,
}

impl std::fmt::Display for ScenarioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "scenario {}: {}", self.scenario, self.message)
    }
}

impl std::error::Error for ScenarioError {}

impl Scenario {
    /// The names of the built-in scenarios.
    pub fn names() -> impl Iterator<Item = &'static str> {
        BUILT_IN.iter().map(|(name, _)| *name)
    }

    /// The built-in scenario `name`.
    pub fn named(name: &str) -> Result<Scenario, ScenarioError> {
        match BUILT_IN.iter().find(|(n, _)| *n == name) {
            Some((name, text)) => Scenario::parse(name, text),
            None => Err(ScenarioError {
                scenario: name.to_string(),
                message: format!(
                    "no such scenario; the built-in ones are {}",
                    Scenario::names().collect::<Vec<_>>().join(", ")
                ),
            }),
        }
    }

    /// The happy path: [`Scenario::named`] `happy`.
    pub fn happy() -> Scenario {
        Scenario::named("happy").expect("the built-in happy scenario parses")
    }

    /// A built-in name, or the path of a TOML file (anything with a `/` or
    /// ending in `.toml`), named by the file's stem.
    pub fn load(spec: &str) -> Result<Scenario, ScenarioError> {
        let spec = spec.trim();
        let is_path = spec.ends_with(".toml") || spec.contains(['/', '\\']);
        if !is_path {
            return Scenario::named(spec);
        }
        let path = Path::new(spec);
        let text = std::fs::read_to_string(path).map_err(|e| ScenarioError {
            scenario: spec.to_string(),
            message: e.to_string(),
        })?;
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("custom");
        Scenario::parse(name, &text).map_err(|e| ScenarioError {
            scenario: spec.to_string(),
            message: e.message,
        })
    }

    /// What `PUT /__mocks/scenario` takes: a built-in name (one word), or
    /// the TOML text of a scenario, named `custom`.
    pub fn from_body(body: &str) -> Result<Scenario, ScenarioError> {
        let body = body.trim();
        let word = !body.is_empty()
            && body
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if word {
            Scenario::named(body)
        } else {
            Scenario::parse("custom", body)
        }
    }

    /// Reads the TOML text of a scenario called `name`.
    pub fn parse(name: &str, text: &str) -> Result<Scenario, ScenarioError> {
        let file: File = toml::from_str(text).map_err(|e| ScenarioError {
            scenario: name.to_string(),
            message: e.to_string().trim_end().to_string(),
        })?;
        Ok(Scenario {
            name: name.to_string(),
            description: file.description,
            indexer: file.indexer,
            downloads: file.downloads,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scenario_file_loads_and_is_built_in() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios");
        let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .map(|p| {
                let scenario =
                    Scenario::load(p.to_str().unwrap()).unwrap_or_else(|e| panic!("{e}"));
                assert!(
                    !scenario.description.is_empty() && !scenario.description.contains('\n'),
                    "{}: needs a one-line description",
                    p.display()
                );
                assert_eq!(
                    Scenario::named(&scenario.name).unwrap(),
                    scenario,
                    "{} is built in as it is on disk",
                    p.display()
                );
                scenario.name
            })
            .collect();
        on_disk.sort();
        let mut built_in: Vec<String> = Scenario::names().map(str::to_string).collect();
        built_in.sort();
        assert_eq!(on_disk, built_in, "every file in scenarios/ is built in");
        for name in [
            "happy",
            "realistic",
            "flaky-network",
            "broken-downloads",
            "slow-indexer",
            "rate-limited",
            "empty",
        ] {
            assert!(built_in.iter().any(|n| n == name), "{name} is missing");
        }
        assert!(Scenario::names().any(|n| n == DEFAULT));
    }

    #[test]
    fn the_scenarios_do_what_their_names_say() {
        let happy = Scenario::happy();
        assert_eq!(happy.indexer, IndexerBehaviour::default());
        assert_eq!(happy.downloads.shares.ok, 1.0);
        let rate = Scenario::named("rate-limited").unwrap();
        assert!(rate.indexer.rate_limit.is_some() && rate.indexer.request_limit.is_some());
        assert!(Scenario::named("empty").unwrap().indexer.empty);
        let broken = Scenario::named("broken-downloads")
            .unwrap()
            .downloads
            .shares;
        assert_eq!(broken.ok, 0.0);
        assert_eq!(broken.stall, 0.0);
        for (kind, share) in [
            ("not_on_server", broken.not_on_server),
            ("verify_failed", broken.verify_failed),
            ("repair_failed", broken.repair_failed),
            ("unpack_failed", broken.unpack_failed),
            ("password", broken.password),
            ("truncated", broken.truncated),
            ("wrong_extension", broken.wrong_extension),
            ("sample_only", broken.sample_only),
            ("different_title", broken.different_title),
            ("garbage", broken.garbage),
        ] {
            assert!(share > 0.0, "broken-downloads never picks {kind}");
        }
        let flaky = Scenario::named("flaky-network").unwrap();
        assert!(flaky.indexer.timeout_share > 0.0 && flaky.indexer.server_error_share > 0.0);
        assert!(flaky.downloads.shares.stall > 0.0);
        let slow = Scenario::named("slow-indexer").unwrap().indexer;
        assert!(
            u128::from(slow.latency_ms + slow.jitter_ms) < crate::indexer::TIMEOUT_HOLD.as_millis(),
            "a slow answer still comes before the timeout"
        );
    }

    #[test]
    fn a_bad_scenario_names_itself_and_the_problem() {
        let unknown = Scenario::named("sunny").unwrap_err();
        assert_eq!(unknown.scenario, "sunny");
        assert!(unknown.message.contains("happy"), "{unknown}");

        let typo = Scenario::parse("typo", "[indexer]\nlatency = 5\n").unwrap_err();
        assert_eq!(typo.scenario, "typo");
        assert!(
            typo.message.contains("latency") && typo.message.contains("line 2"),
            "{typo}"
        );

        let missing = Scenario::load("/no/such/dir/x.toml").unwrap_err();
        assert_eq!(missing.scenario, "/no/such/dir/x.toml");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mine.toml");
        std::fs::write(
            &path,
            "description = \"mine\"\n[downloads]\nspeed_bytes_per_sec = 1\n",
        )
        .unwrap();
        let mine = Scenario::load(path.to_str().unwrap()).unwrap();
        assert_eq!(mine.name, "mine");
        assert_eq!(mine.downloads.speed_bytes_per_sec, 1);
    }

    #[test]
    fn a_body_is_a_name_or_toml() {
        assert_eq!(Scenario::from_body(" empty\n").unwrap().name, "empty");
        let custom = Scenario::from_body("[indexer]\nempty = true").unwrap();
        assert_eq!(custom.name, "custom");
        assert!(custom.indexer.empty);
        assert!(Scenario::from_body("nope").is_err());
        assert!(Scenario::from_body("[indexer]\nwhat = 1").is_err());
    }
}
