//! Property tests (verify-acquisition-renames): the acquisition settings
//! refer to each other by id, so a rename never changes a decision, and a
//! delete never leaves a reference that points at nothing.
//!
//! - `prop_renames_and_deletes_keep_every_reference`: random sequences of
//!   profile, format, library and naming edits on the real stores and a real
//!   database, against a model that keeps references by id.
//! - `prop_client_order_ignores_names`: the client a grab goes to.
//! - `prop_a_grab_keeps_its_category`: where the poller looks for a grab.

use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use serde_json::json;

use crate::clients::model::ClientSettings;
use crate::clients::store::{Store as ClientStore, Stored};
use crate::grab::{client_order, state, GrabRecord};
use crate::naming::{Error as NamingError, Store as NamingStore};
use crate::quality::{Batch, New, Store as QualityStore};
use moss_platform::db::{dbtest, Db};
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;
use moss_release::naming::nameable;
use moss_release::{CustomFormat, Profile, Protocol};

/// Profile names: two differ only in case, so a rename can collide.
const PROFILE_NAMES: [&str; 5] = ["HD", "hd", "4K", "Any", "UHD Remux"];
/// Format names: some a naming pattern cannot hold (`-bad`, `a,b`).
const FORMAT_NAMES: [&str; 8] = [
    "HDR", "hdr", "DV", "x265 Big", "Remux+", "-bad", "a,b", "Atmos",
];
/// Two film libraries; `l0` is the default film library.
const LIBRARIES: [&str; 2] = ["l0", "l1"];

#[derive(Debug, Clone)]
enum Op {
    CreateProfile(usize),
    RenameProfile(usize, usize),
    DeleteProfile(usize, Option<usize>),
    SetDefault(usize),
    AssignLibrary(usize, usize),
    RenameLibrary(usize, usize),
    CreateFormat(usize),
    RenameFormat(usize, usize),
    DeleteFormat(usize),
    /// Name these formats (an include or exclude list), written in this case.
    NameFormats(Vec<usize>, bool, Vec<bool>),
    /// Save a pattern that names no existing format.
    NameUnknown,
    /// Import these formats and a profile that scores them, and, when the
    /// flag is set, also a format that does not exist.
    Import(Vec<usize>, usize, bool),
}

fn op() -> impl Strategy<Value = Op> {
    let i = || 0..8usize;
    prop_oneof![
        3 => (0..PROFILE_NAMES.len()).prop_map(Op::CreateProfile),
        2 => (i(), 0..PROFILE_NAMES.len()).prop_map(|(a, n)| Op::RenameProfile(a, n)),
        2 => (i(), prop::option::of(i())).prop_map(|(a, r)| Op::DeleteProfile(a, r)),
        1 => i().prop_map(Op::SetDefault),
        2 => (0..LIBRARIES.len(), i()).prop_map(|(l, p)| Op::AssignLibrary(l, p)),
        1 => (0..LIBRARIES.len(), 0..PROFILE_NAMES.len()).prop_map(|(l, n)| Op::RenameLibrary(l, n)),
        3 => (0..FORMAT_NAMES.len()).prop_map(Op::CreateFormat),
        3 => (i(), 0..FORMAT_NAMES.len()).prop_map(|(a, n)| Op::RenameFormat(a, n)),
        2 => i().prop_map(Op::DeleteFormat),
        3 => (prop::collection::vec(i(), 0..4), any::<bool>(), prop::collection::vec(any::<bool>(), 1..4))
            .prop_map(|(f, ex, up)| Op::NameFormats(f, ex, up)),
        1 => Just(Op::NameUnknown),
        3 => (
            prop::collection::vec(0..FORMAT_NAMES.len(), 0..3),
            0..PROFILE_NAMES.len(),
            prop::bool::weighted(0.2),
        )
            .prop_map(|(f, p, bad)| Op::Import(f, p, bad)),
    ]
}

/// The model: what each reference points at, by id.
#[derive(Debug, Default)]
struct Model {
    next: usize,
    /// Profile id to name, in creation order.
    profiles: Vec<(String, String)>,
    default: Option<String>,
    libraries: BTreeMap<String, String>,
    /// Format id to name, in creation order.
    formats: Vec<(String, String)>,
    /// The formats the naming config names.
    named: BTreeSet<String>,
}

impl Model {
    fn id(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn profile(name: &str) -> Profile {
    serde_json::from_value(json!({
        "name": name,
        "items": [{"qualities": ["webdl-1080p"], "allowed": true}],
        "cutoff": 0,
        "upgrade_allowed": false,
    }))
    .unwrap()
}

fn format(name: &str) -> CustomFormat {
    serde_json::from_value(json!({
        "name": name,
        "conditions": [{"type": "group", "pattern": "GRP"}],
    }))
    .unwrap()
}

fn cased(name: &str, upper: &[bool]) -> String {
    name.chars()
        .zip(upper.iter().cycle())
        .map(|(c, up)| {
            if *up {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

/// A short name for a store answer, to compare with the model's.
fn outcome<E: std::fmt::Debug>(r: Result<(), E>) -> String {
    match r {
        Ok(()) => "ok".into(),
        Err(e) => {
            let text = format!("{e:?}");
            text.split(['(', ' ', '{'])
                .next()
                .unwrap_or_default()
                .to_string()
        }
    }
}

struct Stores {
    db: Db,
    quality: QualityStore,
    naming: NamingStore,
    clients: ClientStore,
}

/// Applies `op` to the stores and the model. Returns (got, want).
async fn apply(s: &Stores, m: &mut Model, op: &Op) -> Option<(String, String)> {
    let now = Timestamp::now();
    let pick = |list: &Vec<(String, String)>, i: usize| list.get(i % list.len().max(1)).cloned();
    Some(match op {
        Op::CreateProfile(n) => {
            let name = PROFILE_NAMES[*n];
            let id = m.id("p");
            let got = outcome(
                s.quality
                    .create_profile(&id, &profile(name), now)
                    .await
                    .map(|_| ()),
            );
            let want = if m.profiles.iter().any(|(_, x)| key(x) == key(name)) {
                "NameTaken"
            } else {
                m.profiles.push((id.clone(), name.into()));
                m.default.get_or_insert(id);
                "ok"
            };
            (got, want.into())
        }
        Op::RenameProfile(i, n) => {
            let (id, _) = pick(&m.profiles, *i)?;
            let name = PROFILE_NAMES[*n];
            let got = outcome(
                s.quality
                    .update_profile(&id, &profile(name), now)
                    .await
                    .map(|_| ()),
            );
            let want = if m
                .profiles
                .iter()
                .any(|(x, y)| *x != id && key(y) == key(name))
            {
                "NameTaken"
            } else {
                m.profiles.iter_mut().find(|(x, _)| *x == id).unwrap().1 = name.into();
                "ok"
            };
            (got, want.into())
        }
        Op::DeleteProfile(i, r) => {
            let (id, _) = pick(&m.profiles, *i)?;
            let to = r.and_then(|r| pick(&m.profiles, r)).map(|(x, _)| x);
            let got = outcome(s.quality.delete_profile(&id, to.as_deref()).await);
            let want = match to {
                Some(to) if to == id => "BadReplacement",
                Some(to) => {
                    if m.default.as_deref() == Some(id.as_str()) {
                        m.default = Some(to.clone());
                    }
                    for p in m.libraries.values_mut().filter(|p| **p == id) {
                        *p = to.clone();
                    }
                    m.profiles.retain(|(x, _)| *x != id);
                    "ok"
                }
                None => {
                    let is_default = m.default.as_deref() == Some(id.as_str());
                    let in_use = (is_default && m.profiles.len() > 1)
                        || m.libraries.values().any(|p| *p == id);
                    if in_use {
                        "InUse"
                    } else {
                        if is_default {
                            m.default = None;
                        }
                        m.profiles.retain(|(x, _)| *x != id);
                        "ok"
                    }
                }
            };
            (got, want.into())
        }
        Op::SetDefault(i) => {
            let (id, _) = pick(&m.profiles, *i)?;
            m.default = Some(id.clone());
            (
                outcome(s.quality.set_default_profile(&id).await),
                "ok".into(),
            )
        }
        Op::AssignLibrary(l, i) => {
            let (id, _) = pick(&m.profiles, *i)?;
            let lib = LIBRARIES[*l];
            s.db.query(
                "INSERT INTO library_profiles (library_id, profile_id) VALUES (?, ?) \
                 ON CONFLICT (library_id) DO UPDATE SET profile_id = excluded.profile_id",
            )
            .bind(lib)
            .bind(id.as_str())
            .execute(&s.db)
            .await
            .unwrap();
            m.libraries.insert(lib.into(), id);
            return None;
        }
        Op::RenameLibrary(l, n) => {
            s.db.query("UPDATE libraries SET name = ? WHERE id = ?")
                .bind(PROFILE_NAMES[*n])
                .bind(LIBRARIES[*l])
                .execute(&s.db)
                .await
                .unwrap();
            return None;
        }
        Op::CreateFormat(n) => {
            let name = FORMAT_NAMES[*n];
            let id = m.id("f");
            let got = outcome(
                s.quality
                    .create_format(&id, &format(name), now)
                    .await
                    .map(|_| ()),
            );
            let want = if m.formats.iter().any(|(_, x)| key(x) == key(name)) {
                "FormatNameTaken"
            } else {
                m.formats.push((id, name.into()));
                "ok"
            };
            (got, want.into())
        }
        Op::RenameFormat(i, n) => {
            let (id, old) = pick(&m.formats, *i)?;
            let name = FORMAT_NAMES[*n];
            let got = outcome(
                s.quality
                    .update_format(&id, &format(name), now)
                    .await
                    .map(|_| ()),
            );
            let renamed = old != name && m.named.contains(&id);
            let want = if renamed && !nameable(name) {
                "FormatNotNameable"
            } else if m
                .formats
                .iter()
                .any(|(x, y)| *x != id && key(y) == key(name))
            {
                "FormatNameTaken"
            } else {
                m.formats.iter_mut().find(|(x, _)| *x == id).unwrap().1 = name.into();
                "ok"
            };
            (got, want.into())
        }
        Op::DeleteFormat(i) => {
            let (id, _) = pick(&m.formats, *i)?;
            let got = outcome(s.quality.delete_format(&id, now).await);
            let want = if m.named.contains(&id) {
                "FormatInNaming"
            } else {
                m.formats.retain(|(x, _)| *x != id);
                "ok"
            };
            (got, want.into())
        }
        Op::NameFormats(picks, exclude, upper) => {
            let chosen: BTreeMap<String, String> = picks
                .iter()
                .filter_map(|i| pick(&m.formats, *i))
                .filter(|(_, name)| nameable(name))
                .collect();
            let mut config = s.naming.get().await.unwrap();
            config.movie_file = if chosen.is_empty() {
                "{Movie Title} ({Release Year})".into()
            } else {
                let list: Vec<String> = chosen.values().map(|n| cased(n, upper)).collect();
                let sign = if *exclude { "-" } else { "" };
                format!(
                    "{{Movie Title}} ({{Release Year}}) {{Custom Formats:{sign}{}}}",
                    list.join(",")
                )
            };
            let got = outcome(s.naming.put(&config, now).await);
            m.named = chosen.into_keys().collect();
            (got, "ok".into())
        }
        Op::NameUnknown => {
            let mut config = s.naming.get().await.unwrap();
            config.movie_file = "{Movie Title} ({Release Year}) {Custom Format:Nope}".into();
            let got = match s.naming.put(&config, now).await {
                Err(NamingError::UnknownFormats(_)) => "UnknownFormats".to_string(),
                other => outcome(other),
            };
            (got, "UnknownFormats".into())
        }
        Op::Import(names, n, unknown) => {
            let formats: Vec<(String, String)> = names
                .iter()
                .map(|i| (m.id("f"), FORMAT_NAMES[*i].to_string()))
                .collect();
            let id = m.id("p");
            let name = PROFILE_NAMES[*n];
            let mut scored = profile(name);
            scored.scores = formats
                .iter()
                .map(|(id, _)| id.as_str())
                .chain(unknown.then_some("gone"))
                .map(|format| moss_release::FormatScore {
                    format: format.into(),
                    score: 10,
                })
                .collect();
            let batch = Batch {
                formats: formats
                    .iter()
                    .map(|(id, name)| New {
                        id: id.clone(),
                        item: format(name),
                        origin: None,
                    })
                    .collect(),
                profiles: vec![New {
                    id: id.clone(),
                    item: scored,
                    origin: None,
                }],
                ..Batch::default()
            };
            let got = outcome(
                s.quality
                    .import_rules(&batch, now)
                    .await
                    .map_err(|e| e.error),
            );
            let mut keys: BTreeSet<String> = m.formats.iter().map(|(_, n)| key(n)).collect();
            let want = if formats.iter().any(|(_, n)| !keys.insert(key(n))) {
                "FormatNameTaken"
            } else if *unknown {
                "UnknownFormat"
            } else if m.profiles.iter().any(|(_, x)| key(x) == key(name)) {
                "NameTaken"
            } else {
                // All of it. After a refusal `check` sees that nothing of the
                // import is stored.
                m.formats.extend(formats);
                m.profiles.push((id.clone(), name.into()));
                m.default.get_or_insert(id);
                "ok"
            };
            (got, want.into())
        }
    })
}

/// Every reference in the database equals the model's, by id.
async fn check(s: &Stores, m: &Model) -> Result<(), String> {
    let profiles = s.quality.list_profiles().await.map_err(|e| e.to_string())?;
    if let Some(score) = profiles
        .iter()
        .flat_map(|p| &p.profile.scores)
        .find(|score| m.formats.iter().all(|(id, _)| *id != score.format))
    {
        return Err(format!("a profile scores {score:?}, which no format is"));
    }
    let mut got: Vec<(String, String)> = profiles
        .into_iter()
        .map(|p| (p.id, p.profile.name))
        .collect();
    got.sort();
    let mut want = m.profiles.clone();
    want.sort();
    if got != want {
        return Err(format!("profiles {got:?}, want {want:?}"));
    }
    let default = s
        .quality
        .default_profile()
        .await
        .map_err(|e| e.to_string())?;
    if default != m.default {
        return Err(format!("default profile {default:?}, want {:?}", m.default));
    }
    if !m.profiles.is_empty() && default.is_none() {
        return Err("profiles exist and there is no default".into());
    }
    let rows =
        s.db.query("SELECT library_id, profile_id FROM library_profiles")
            .fetch_all(&s.db)
            .await
            .map_err(|e| e.to_string())?;
    let mut libraries = BTreeMap::new();
    for row in &rows {
        libraries.insert(
            row.get::<String>("library_id").unwrap(),
            row.get::<String>("profile_id").unwrap(),
        );
    }
    if libraries != m.libraries {
        return Err(format!(
            "library profiles {libraries:?}, want {:?}",
            m.libraries
        ));
    }
    let lib = s
        .clients
        .default_library("movies")
        .await
        .map_err(|e| e.to_string())?;
    if lib.as_deref() != Some("l0") {
        return Err(format!("default film library {lib:?}, want l0"));
    }
    let mut formats: Vec<(String, String)> = s
        .quality
        .list_formats()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|f| (f.id, f.format.name))
        .collect();
    formats.sort();
    let mut want = m.formats.clone();
    want.sort();
    if formats != want {
        return Err(format!("formats {formats:?}, want {want:?}"));
    }
    let config = s.naming.get().await.map_err(|e| e.to_string())?;
    let mut named = BTreeSet::new();
    for r in config.format_refs() {
        match m
            .formats
            .iter()
            .find(|(_, n)| n.eq_ignore_ascii_case(&r.name))
        {
            Some((id, _)) => {
                named.insert(id.clone());
            }
            None => return Err(format!("naming names {:?}, which no format has", r.name)),
        }
    }
    if named != m.named {
        return Err(format!("naming names {named:?}, want {:?}", m.named));
    }
    Ok(())
}

async fn run(ops: Vec<Op>) -> Result<(), String> {
    let test_db = dbtest::open_test_db().await;
    let db = test_db.db().clone();
    for lib in LIBRARIES {
        db.query(
            "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES (?, 'Films', 'movies', '/films', 0)",
        )
        .bind(lib)
        .execute(&db)
        .await
        .unwrap();
    }
    let s = Stores {
        quality: QualityStore::new(db.clone()),
        naming: NamingStore::new(db.clone()),
        clients: ClientStore::new(db.clone()),
        db,
    };
    s.clients
        .set_default_library("movies", Some("l0"))
        .await
        .unwrap();
    let mut m = Model::default();
    for (n, op) in ops.iter().enumerate() {
        if let Some((got, want)) = apply(&s, &mut m, op).await {
            if got != want {
                return Err(format!("step {n} {op:?}: got {got}, want {want}"));
            }
        }
        check(&s, &m)
            .await
            .map_err(|e| format!("after step {n} {op:?}: {e}"))?;
    }
    Ok(())
}

fn client(
    id: &str,
    name: &str,
    priority: i64,
    created: i64,
    category: &str,
) -> Stored<ClientSettings> {
    let settings: ClientSettings = serde_json::from_value(json!({
        "name": name,
        "kind": "sabnzbd",
        "host": "127.0.0.1",
        "port": 8085,
        "use_tls": false,
        "url_base": "",
        "username": "",
        "category": category,
        "priority": priority,
        "enabled": true,
        "remove_completed": true,
        "remove_failed": true,
        "watch_folder": "",
        "completed_folder": "",
        "on_demand": false,
        "tags": [],
    }))
    .unwrap();
    Stored {
        id: id.into(),
        settings,
        secret: Secret::new("key"),
        secret_unreadable: false,
        created_at: Timestamp(created),
        updated_at: Timestamp(created),
    }
}

fn grab(category: Option<String>) -> GrabRecord {
    let now = Timestamp(0);
    GrabRecord {
        title_check: None,
        custom_formats: Vec::new(),
        languages: Vec::new(),
        id: "g1".into(),
        client_id: Some("c1".into()),
        client_name: "SAB".into(),
        client_item_id: "nzo1".into(),
        protocol: Protocol::Usenet,
        indexer_id: None,
        release_title: "Film".into(),
        guid: "Film".into(),
        info_hash: None,
        info_url: None,
        size: None,
        quality: None,
        target: None,
        state: state::GRABBED.into(),
        message: None,
        created_at: now,
        updated_at: now,
        request_id: None,
        category,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn prop_renames_and_deletes_keep_every_reference(ops in prop::collection::vec(op(), 1..40)) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        if let Err(e) = rt.block_on(run(ops)) {
            prop_assert!(false, "{}", e);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// The order the grabber tries clients in never depends on their names.
    #[test]
    fn prop_client_order_ignores_names(
        clients in prop::collection::vec((0..4i64, 0..4i64), 1..8),
        names in prop::collection::vec("[a-zA-Z ]{0,6}", 8),
        renamed in prop::collection::vec("[a-zA-Z ]{0,6}", 8),
    ) {
        let make = |names: &[String]| -> Vec<Stored<ClientSettings>> {
            clients
                .iter()
                .enumerate()
                .map(|(i, (p, c))| client(&format!("c{i}"), &names[i], *p, *c, "kownip"))
                .collect()
        };
        let order = |mut list: Vec<Stored<ClientSettings>>| -> Vec<String> {
            list.sort_by(client_order);
            list.into_iter().map(|c| c.id).collect()
        };
        prop_assert_eq!(order(make(&names)), order(make(&renamed)));
    }

    /// A grab is looked for in the category it was sent with, whatever the
    /// client's name or category is now. A grab from before grabs kept it
    /// follows the client's category.
    #[test]
    fn prop_a_grab_keeps_its_category(
        sent in prop::option::of("[a-z]{1,6}"),
        name in "[a-zA-Z ]{0,6}",
        category in "[a-z]{0,6}",
    ) {
        let now = client("c1", &name, 1, 0, &category);
        let got = grab(sent.clone()).connection(&now).category;
        prop_assert_eq!(got, sent.unwrap_or(category));
    }
}
