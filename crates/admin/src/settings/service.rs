//! The settings service: merges stored values, the environment and defaults,
//! and applies changes live. Port of `internal/admin/settings/service.go`.

use std::collections::{BTreeMap, HashMap};

use serde_json::value::RawValue;

use moss_platform::api::{self, Failure};
use moss_platform::config::{
    BoxFuture, Resolved, Setting, SettingType, SettingValue, Settings, SettingsCheck, Source,
};
use moss_platform::secrets::Secret;

use moss_accounts::ways_in::{Fix, Held, Open, Ways};
use moss_platform::config::publicurl::PublicUrl;
use moss_platform::config::SigninMethods;
use moss_platform::db::Db;

use super::mediadir::{check_media_dir, MEDIA_DIR_KEY};
use super::workdir::{prepare_work_dir, WORK_DIR_KEY};
use super::Error;
use moss_platform::paths::{canonical_dir, same_path, LibraryRoots};

/// Reads an environment variable, as `os.LookupEnv` does.
pub type LookupEnv = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The persistence the service needs. [`super::store::Store`] implements it.
pub trait Stored: Send + Sync {
    /// Every stored setting, keyed by environment variable name.
    fn all(&self) -> BoxFuture<'_, Result<BTreeMap<String, String>, Error>>;
    /// Stores `set` and removes `remove` in one transaction.
    fn apply(
        &self,
        set: BTreeMap<String, String>,
        remove: Vec<String>,
    ) -> BoxFuture<'_, Result<(), Error>>;
}

impl Stored for super::store::Store {
    fn all(&self) -> BoxFuture<'_, Result<BTreeMap<String, String>, Error>> {
        Box::pin(super::store::Store::all(self))
    }

    fn apply(
        &self,
        set: BTreeMap<String, String>,
        remove: Vec<String>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move { super::store::Store::apply(self, &set, &remove).await })
    }
}

/// Receives the changes of a patch once they are validated and stored.
pub trait Applier: Send + Sync {
    /// Applies the settings named in `changed`, with their values among
    /// `resolved`, without interrupting work started under the old ones.
    /// `resolved` holds every setting in effect. A changed secret is among
    /// `changed` too, but its value only comes through
    /// [`Applier::set_secret`].
    fn apply(&self, resolved: &[Resolved], changed: &[&str]);
    /// A secret setting after a change: the stored value, or the environment,
    /// key file or built-in one after a reset. Empty means none.
    fn set_secret(&self, key: &str, secret: &Secret);
}

const SIGNIN_METHODS_KEY: &str = "KOWNIP_ACCOUNTS_SIGNIN_METHODS";
const PUBLIC_URL_KEY: &str = "KOWNIP_SERVER_PUBLIC_URL";

/// The caller of the server's own changes. It has no account and so no way to
/// sign in: it cannot change the sign-in settings.
pub const SERVER: &str = "";

/// What a change of the sign-in settings is checked against, so it cannot
/// lock the administrators out ([`moss_accounts::ways_in`]).
pub struct SignInRule {
    /// The ways in that are open, with the lock every removal of one holds.
    pub ways: std::sync::Arc<Ways>,
    /// Where the users and what they sign in with are stored.
    pub db: Db,
}

/// The process facts the service needs beyond the configuration.
#[derive(Default)]
pub struct Options {
    /// The transcode work dir the process started with, after stored values. A
    /// different value in effect means a restart is required.
    pub running_work_dir: String,
    /// The stored work dir that boot found unusable and ignored. Until it is
    /// changed, the settings report the environment or default value in its
    /// place.
    pub ignored_work_dir: String,
    /// The library roots the work dir must stay out of. `None` means there are
    /// no libraries to check against.
    pub libraries: Option<std::sync::Arc<dyn LibraryRoots>>,
    /// The value each start-up setting had when the process started, keyed by
    /// environment name and in canonical text form. A setting with a different
    /// value in effect needs a restart. Empty means nothing to compare.
    pub running: HashMap<String, String>,
    /// The checks; a patch runs each one that covers a changed key.
    /// Empty checks nothing.
    pub checks: Vec<std::sync::Arc<dyn SettingsCheck>>,
    /// The rule that keeps a way in for an administrator. `None` only in tests
    /// with no users.
    pub sign_in: Option<SignInRule>,
}

/// Merges stored values, the environment and defaults, and applies changes
/// live.
pub struct Service {
    settings: std::sync::Arc<dyn Settings>,
    store: std::sync::Arc<dyn Stored>,
    applier: Option<std::sync::Arc<dyn Applier>>,
    lookup_env: LookupEnv,
    running_work_dir: String,
    ignored_work_dir: String,
    libraries: Option<std::sync::Arc<dyn LibraryRoots>>,
    running: HashMap<String, String>,
    checks: Vec<std::sync::Arc<dyn SettingsCheck>>,
    sign_in: Option<SignInRule>,
    /// Serialises patches so a later one sees the earlier one.
    mu: tokio::sync::Mutex<()>,
}

impl Service {
    /// Builds the service over `settings`, the list with the environment and
    /// defaults (before any stored values), and `store`.
    pub fn new(
        settings: std::sync::Arc<dyn Settings>,
        store: std::sync::Arc<dyn Stored>,
        applier: Option<std::sync::Arc<dyn Applier>>,
        opts: Options,
    ) -> Service {
        Service {
            settings,
            store,
            applier,
            lookup_env: Box::new(|key| std::env::var(key).ok()),
            running_work_dir: opts.running_work_dir,
            ignored_work_dir: opts.ignored_work_dir,
            libraries: opts.libraries,
            running: opts.running,
            checks: opts.checks,
            sign_in: opts.sign_in,
            mu: tokio::sync::Mutex::new(()),
        }
    }

    /// Replaces the environment lookup; tests use it to pin a layer without
    /// touching the process environment.
    pub fn with_env_lookup(
        mut self,
        lookup: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Service {
        self.lookup_env = Box::new(lookup);
        self
    }

    /// The settings list.
    pub fn settings(&self) -> &dyn Settings {
        &*self.settings
    }

    /// Every setting with the value in effect and its source.
    pub async fn get(&self) -> Result<Vec<Resolved>, Failure> {
        let _guard = self.mu.lock().await;
        self.get_locked().await
    }

    async fn get_locked(&self) -> Result<Vec<Resolved>, Failure> {
        let mut stored = self.store.all().await.map_err(Failure::internal)?;
        if stored.get(WORK_DIR_KEY).map(String::as_str) == Some(self.ignored_work_dir.as_str()) {
            stored.remove(WORK_DIR_KEY);
        }
        let stored: HashMap<String, String> = stored.into_iter().collect();
        let lookup = &self.lookup_env;
        let mut resolved = self
            .settings
            .resolve(&stored, &|key| lookup(key))
            .map_err(|e| Failure::internal(Error::new(format!("settings: resolve: {e}"))))?;
        for item in &mut resolved {
            if item.key() == WORK_DIR_KEY {
                item.restart_required = !same_path(item.value.text(), &self.running_work_dir);
            } else if item.setting.startup {
                if let Some(running) = self.running.get(item.key()) {
                    item.restart_required = item.setting.format(&item.value) != *running;
                }
            }
        }
        Ok(resolved)
    }

    /// Validates every key and value, stores the whole patch in one
    /// transaction, then applies each changed setting live. Nothing is stored
    /// or applied when any part is rejected. `caller` is the administrator who
    /// asks; they keep a way to sign in.
    pub async fn patch(
        &self,
        caller: &str,
        patch: BTreeMap<String, Box<RawValue>>,
    ) -> Result<Vec<Resolved>, Failure> {
        let _guard = self.mu.lock().await;

        if patch.is_empty() {
            return Err(Failure::Api(
                api::bad_request(
                    crate::codes::INVALID_SETTING,
                    "at least one setting is required",
                )
                .with_details(serde_json::json!({ "keys": Vec::<String>::new() })),
            ));
        }

        let mut changes = Vec::with_capacity(patch.len());
        for (key, raw) in &patch {
            let Some(setting) = self.settings.find(key) else {
                return Err(not_writable(key));
            };
            // One name per setting: the dotted registry name is for search and
            // display, and a patch that could use either would need a rule for
            // the two in one request.
            if *key != setting.key {
                return Err(Failure::Api(
                    api::bad_request(
                        crate::codes::DOTTED_SETTING_NAME,
                        format!("name the setting {}, not {key}", setting.key),
                    )
                    .with_details(serde_json::json!({ "key": key, "use": setting.key })),
                ));
            }
            if !setting.writable {
                return Err(not_writable(key));
            }
            let mut change = parse_change(setting, raw)?;
            if setting.key == WORK_DIR_KEY && !change.remove {
                let raw_value = change
                    .value
                    .as_ref()
                    .map(|value| value.text().to_string())
                    .unwrap_or_default();
                let resolved = self.check_work_dir(&raw_value).await?;
                change.value = Some(SettingValue::Text(resolved));
            }
            if setting.key == MEDIA_DIR_KEY && !change.remove {
                let raw_value = change
                    .value
                    .as_ref()
                    .map(|value| value.text().to_string())
                    .unwrap_or_default();
                let resolved = check_media_dir(&raw_value)
                    .map_err(|reason| Failure::Api(invalid_value(MEDIA_DIR_KEY, &reason)))?;
                change.value = Some(SettingValue::Text(resolved));
            }
            if setting.canonical_dir && !change.remove {
                // Stored canonical, so the folder the checks see is the one
                // the export writes to. The other checks run below.
                let raw_value = change
                    .value
                    .as_ref()
                    .map(|value| value.text().to_string())
                    .unwrap_or_default();
                if !raw_value.is_empty() {
                    let canonical = canonical_dir(&raw_value)
                        .map_err(|reason| Failure::Api(invalid_value(&setting.key, &reason)))?;
                    change.value = Some(SettingValue::Text(canonical));
                }
            }
            changes.push(change);
        }

        let mut set: BTreeMap<String, String> = BTreeMap::new();
        let mut remove: Vec<String> = Vec::new();
        for change in &changes {
            if change.remove {
                remove.push(change.key.clone());
                continue;
            }
            if let Some(value) = &change.value {
                set.insert(change.key.clone(), change.setting.format(value));
            }
        }
        self.run_checks(&changes, &set, &remove).await?;
        // Held until the change is in effect: a passkey or password removed
        // meanwhile would be judged by the old settings.
        let _ways = self.keep_a_way_in(caller, &set, &remove).await?;

        self.store
            .apply(set, remove)
            .await
            .map_err(|e| Failure::internal(Error::new(format!("settings: patch: {e}"))))?;

        // Read the result back so a reset reports the environment or default it
        // fell back to, and each change applies the value in effect.
        let resolved = self.get_locked().await?;
        if let Some(applier) = &self.applier {
            let changed: Vec<&str> = changes.iter().map(|c| c.key.as_str()).collect();
            applier.apply(&resolved, &changed);
            for change in &changes {
                if change.setting.setting_type == SettingType::Secret {
                    applier.set_secret(&change.key, &self.secret(change));
                }
            }
        }
        Ok(resolved)
    }

    /// The value of a changed secret. A resolved secret carries no value, so
    /// it is read from the change itself: the new value, or the
    /// configuration's own after a reset.
    fn secret(&self, change: &Change) -> Secret {
        match &change.value {
            Some(value) => Secret::new(value.text()),
            None => self.settings.secret(&change.key),
        }
    }

    /// Validates a new work dir and returns its resolved path, the one that is
    /// stored. Nothing is stored when it returns an error.
    async fn check_work_dir(&self, raw: &str) -> Result<String, Failure> {
        let roots = self.library_roots().await?;
        match prepare_work_dir(raw, &roots, &self.running_work_dir, false) {
            Ok((resolved, _created)) => Ok(resolved),
            Err(reason) => Err(Failure::Api(invalid_value(WORK_DIR_KEY, &reason))),
        }
    }

    /// Checks the settings the patch (`changes`, as `set` and `remove`) would
    /// put in effect, with each check that covers a changed key. Nothing is stored when it returns an error.
    async fn run_checks(
        &self,
        changes: &[Change],
        set: &BTreeMap<String, String>,
        remove: &[String],
    ) -> Result<(), Failure> {
        let checks: Vec<&std::sync::Arc<dyn SettingsCheck>> = self
            .checks
            .iter()
            .filter(|check| changes.iter().any(|c| check.covers(&c.key)))
            .collect();
        if checks.is_empty() {
            return Ok(());
        }
        let resolved = self.resolved_after(set, remove).await?;
        for check in checks {
            check
                .check(&resolved)
                .await
                .map_err(|(key, reason)| Failure::Api(invalid_value(&key, &reason)))?;
        }
        Ok(())
    }

    /// Every setting as it would be in effect after a patch of `set` and
    /// `remove`, a reset to the environment or default included.
    async fn resolved_after(
        &self,
        set: &BTreeMap<String, String>,
        remove: &[String],
    ) -> Result<Vec<Resolved>, Failure> {
        let mut stored = self.store.all().await.map_err(Failure::internal)?;
        for key in remove {
            stored.remove(key);
        }
        stored.extend(set.iter().map(|(k, v)| (k.clone(), v.clone())));
        let stored: HashMap<String, String> = stored.into_iter().collect();
        let lookup = &self.lookup_env;
        self.settings
            .resolve(&stored, &|key| lookup(key))
            .map_err(|e| Failure::internal(Error::new(format!("settings: resolve: {e}"))))
    }

    /// Refuses a patch of the sign-in settings after which `caller`, or every
    /// administrator, could not sign in. The answer keeps every removal of a
    /// way in waiting; `None` when the patch names no sign-in setting.
    async fn keep_a_way_in(
        &self,
        caller: &str,
        set: &BTreeMap<String, String>,
        remove: &[String],
    ) -> Result<Option<Held<'_>>, Failure> {
        let names = |key: &str| set.contains_key(key) || remove.iter().any(|r| r == key);
        let methods = names(SIGNIN_METHODS_KEY);
        let Some(rule) = &self.sign_in else {
            return Ok(None);
        };
        if !methods && !names(PUBLIC_URL_KEY) {
            return Ok(None);
        }
        let resolved = self.resolved_after(set, remove).await?;
        let text = |key: &str| {
            resolved
                .iter()
                .find(|r| r.key() == key)
                .map(|r| r.value.text().trim())
                .unwrap_or_default()
        };
        let after = Open::of(
            PublicUrl::parse(text(PUBLIC_URL_KEY)).ok().as_ref(),
            SigninMethods::parse(text(SIGNIN_METHODS_KEY)).unwrap_or_default(),
        );
        let held = rule.ways.hold().await;
        let refused = held
            .check_settings(&rule.db, &after, caller, methods)
            .await
            .map_err(Failure::internal)?;
        match refused {
            None => Ok(Some(held)),
            Some(fix) => Err(Failure::Api(lockout(fix, methods))),
        }
    }

    async fn library_roots(&self) -> Result<Vec<String>, Failure> {
        let Some(libraries) = &self.libraries else {
            return Ok(Vec::new());
        };
        libraries
            .root_paths()
            .await
            .map_err(|e| Failure::internal(Error::new(format!("settings: library roots: {e}"))))
    }
}

fn not_writable(key: &str) -> Failure {
    Failure::Api(
        api::bad_request(
            crate::codes::INVALID_SETTING,
            format!("{key} is not a writable setting"),
        )
        .with_details(serde_json::json!({ "key": key })),
    )
}

/// One validated patch entry.
struct Change {
    key: String,
    setting: Setting,
    value: Option<SettingValue>,
    remove: bool,
}

/// Validates one patch entry. A JSON null resets the key.
fn parse_change(setting: &Setting, raw: &RawValue) -> Result<Change, Failure> {
    let text = raw.get().trim();
    if text == "null" {
        return Ok(Change {
            key: setting.key.clone(),
            setting: setting.clone(),
            value: None,
            remove: true,
        });
    }
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
        Failure::internal(Error::new(format!("settings: decode {}: {e}", setting.key)))
    })?;
    let parsed = match setting.setting_type {
        SettingType::Integer => {
            let Some(n) = value.as_i64() else {
                return Err(Failure::Api(invalid_value(
                    &setting.key,
                    "must be a whole number",
                )));
            };
            setting.parse(&n.to_string())
        }
        _ => {
            let Some(text) = value.as_str() else {
                return Err(Failure::Api(invalid_value(&setting.key, "must be a text")));
            };
            setting.parse(text)
        }
    };
    match parsed {
        Ok(value) => Ok(Change {
            key: setting.key.clone(),
            setting: setting.clone(),
            value: Some(value),
            remove: false,
        }),
        Err(e) => Err(Failure::Api(invalid_value(&setting.key, e.message()))),
    }
}

/// The refusal of a change that would lock the administrators out. `methods`
/// tells whether the sign-in methods were changed, not only the public URL.
fn lockout(fix: Fix, methods: bool) -> api::Error {
    let message = match fix {
        Fix::SetPassword => "set a password first: you could not sign in after this change",
        Fix::AddPasskey => {
            "add a passkey to your own account first: you could not sign in after this change"
        }
        Fix::UsePasskey => {
            "sign in once with your passkey first: it is not known to work for the public URL"
        }
        Fix::TurnOnPasswords => {
            "turn password sign-in on first: your passkeys would not work after this change"
        }
        Fix::SetPublicUrl => {
            "set a public URL with a host name first: passkeys do not work without one"
        }
        Fix::GiveAdminAWayIn => "no administrator could sign in after this change",
    };
    let key = if methods {
        SIGNIN_METHODS_KEY
    } else {
        PUBLIC_URL_KEY
    };
    api::conflict(crate::codes::SIGN_IN_LOCKOUT, message)
        .with_details(serde_json::json!({ "key": key, "fix": fix.as_str() }))
}

/// The refusal of the value for `key`. Apps show the message as it is, beside
/// the field, so it does not name the setting: `details.key` does.
pub(crate) fn invalid_value(key: &str, reason: &str) -> api::Error {
    let message = moss_platform::config::setting::sentence(reason);
    api::bad_request(crate::codes::INVALID_VALUE, message)
        .with_details(serde_json::json!({ "key": key, "reason": reason }))
}

/// The layer an effective value came from, for tests.
pub fn source_of(resolved: &[Resolved], key: &str) -> Option<Source> {
    resolved.iter().find(|r| r.key() == key).map(|r| r.source)
}
