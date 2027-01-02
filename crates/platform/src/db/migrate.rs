//! The migration runner and the embedded migrations.
//!
//! `migrations/` holds numbered SQL files, applied in order. `0001_baseline.sql`
//! is the whole schema as it was when numbered migrations started; it is
//! frozen. A schema change adds the next file (`0002_<what>.sql`) and registers
//! it in [`MIGRATIONS`]. An applied migration is never edited, because a
//! running server (one that updates itself on every build, for example) has
//! already recorded it. `migrate_tests::applied_migrations_never_change` pins
//! each one's checksum and fails when a file changes.
//!
//! `schema_migrations` records each applied migration with the SHA-256 of its
//! body. A database whose recorded body differs from the embedded one was made
//! from another version of that migration, and is refused: running on it
//! would mean running on a schema this build does not match.
//!
//! One body runs on SQLite and on Postgres, so it uses the SQL both accept
//! (`CREATE TABLE`, `ALTER TABLE ... ADD COLUMN`, `DROP COLUMN` on a plain
//! column, `ALTER TABLE ... RENAME TO`, `ALTER TABLE ... RENAME COLUMN`,
//! `INSERT ... SELECT`, `CREATE INDEX`, `DROP INDEX`). A table rename keeps the
//! foreign keys that point at the table, on both engines. An index keeps its
//! name, and SQLite cannot rename one: drop it and create it again under the
//! new name. Postgres keeps the constraint names a renamed table had
//! (`<old table>_pkey`, `<old table>_<column>_key`). SQLite cannot change a
//! column type or drop a primary key in place; rebuild the table (create the new one,
//! copy, drop the old, rename) and recreate its indexes. Never drop a table
//! that other tables reference: SQLite's drop deletes their rows through the
//! foreign keys. Each migration runs in one transaction.
//!
//! SQLite and Postgres share no JSON functions (`json_extract` against
//! `jsonb`), so a migration that reads or rewrites a JSON column keeps the
//! two spellings in one file: the lines between `-- @sqlite` and `-- @end` run
//! on SQLite only, and the lines between `-- @postgres` and `-- @end` on
//! Postgres only ([`for_dialect`]). Everything outside a block runs on both.
//!
//! **Squashing.** Folding old migrations into a new baseline is allowed only
//! when every database that matters is already at the latest migration, and is
//! meant for a release boundary, at most once per release. A database from
//! before the squash records versions the new build does not have and is
//! refused with a message that says so; it has to upgrade through the last
//! build that still had the old migrations. Write that build's version in the
//! release notes. Pin the new baseline's checksum in the test, and drop the
//! checksums of the migrations it replaced.

use std::collections::{HashMap, HashSet};

use sha2::{Digest as _, Sha256};

use super::{Db, Error};

/// Every migration, in version order: the version (the file name without
/// `.sql`) and its body.
pub const MIGRATIONS: &[(&str, &str)] = &[
    (
        "0001_baseline",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0001_baseline.sql"
        )),
    ),
    (
        "0002_match_tried_at",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0002_match_tried_at.sql"
        )),
    ),
    (
        "0003_lounge_queue",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0003_lounge_queue.sql"
        )),
    ),
    (
        "0004_watch_together",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0004_watch_together.sql"
        )),
    ),
    (
        "0005_acquisition_defaults",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0005_acquisition_defaults.sql"
        )),
    ),
    (
        "0006_downloader_settings",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0006_downloader_settings.sql"
        )),
    ),
    (
        "0007_history_direct_mode",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0007_history_direct_mode.sql"
        )),
    ),
    (
        "0008_downloaders",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0008_downloaders.sql"
        )),
    ),
    (
        "0009_watch_party",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0009_watch_party.sql"
        )),
    ),
    (
        "0010_remove_fast_start",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0010_remove_fast_start.sql"
        )),
    ),
    (
        "0011_release_info_url",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0011_release_info_url.sql"
        )),
    ),
    (
        "0012_client_path_mappings",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0012_client_path_mappings.sql"
        )),
    ),
    (
        "0013_usenet_password",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0013_usenet_password.sql"
        )),
    ),
    (
        "0014_release_delay",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0014_release_delay.sql"
        )),
    ),
    (
        "0015_passkey_host",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0015_passkey_host.sql"
        )),
    ),
    (
        "0016_rule_origin",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0016_rule_origin.sql"
        )),
    ),
    (
        "0017_calendar_series",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0017_calendar_series.sql"
        )),
    ),
    (
        "0018_watch_replay",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0018_watch_replay.sql"
        )),
    ),
    (
        "0019_continue_removals",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0019_continue_removals.sql"
        )),
    ),
    (
        "0020_saved_titles",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0020_saved_titles.sql"
        )),
    ),
    (
        "0021_watch_party_removed",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0021_watch_party_removed.sql"
        )),
    ),
    (
        "0022_double_episodes",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0022_double_episodes.sql"
        )),
    ),
    (
        "0023_discover",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0023_discover.sql"
        )),
    ),
    (
        "0024_discover_topics",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0024_discover_topics.sql"
        )),
    ),
    (
        "0025_home_shown_rows",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0025_home_shown_rows.sql"
        )),
    ),
    (
        "0026_grab_removal_owed",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0026_grab_removal_owed.sql"
        )),
    ),
    (
        "0027_indexer_error_code",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0027_indexer_error_code.sql"
        )),
    ),
    (
        "0028_grab_title_check",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0028_grab_title_check.sql"
        )),
    ),
    (
        "0029_history_tmdb_id",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0029_history_tmdb_id.sql"
        )),
    ),
    (
        "0030_title_order_indexes",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../migrations/0030_title_order_indexes.sql"
        )),
    ),
];

const CREATE_MIGRATIONS_TABLE: &str = "CREATE TABLE IF NOT EXISTS schema_migrations (\n\tversion    TEXT PRIMARY KEY,\n\tapplied_at TEXT NOT NULL,\n\tchecksum   TEXT NOT NULL\n)";

/// What [`migrate`] would do to a database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// How many migrations the database records as applied.
    pub applied: usize,
    /// The versions still to apply, in order.
    pub pending: Vec<&'static str>,
}

/// Reads which migrations are still to apply. It fails where [`migrate`]
/// would refuse the database.
pub async fn plan(db: &Db) -> Result<Plan, Error> {
    plan_with(db, MIGRATIONS).await
}

/// [`plan`] against `migrations` instead of [`MIGRATIONS`].
pub async fn plan_with(
    db: &Db,
    migrations: &[(&'static str, &'static str)],
) -> Result<Plan, Error> {
    let applied = check_applied(db, migrations).await?;
    Ok(Plan {
        applied: applied.len(),
        pending: migrations
            .iter()
            .filter(|(version, _)| !applied.contains(*version))
            .map(|(version, _)| *version)
            .collect(),
    })
}

/// Applies every embedded migration not yet recorded in `schema_migrations`.
/// Each migration runs in its own transaction; running it twice applies
/// nothing new. It refuses a database that records a migration this build
/// does not have, or one whose recorded body differs from the embedded one.
pub async fn migrate(db: &Db) -> Result<(), Error> {
    migrate_with(db, MIGRATIONS).await
}

/// [`migrate`] with `migrations` instead of [`MIGRATIONS`].
pub async fn migrate_with(
    db: &Db,
    migrations: &[(&'static str, &'static str)],
) -> Result<(), Error> {
    let applied = check_applied(db, migrations).await?;
    for (version, body) in migrations {
        if applied.contains(*version) {
            continue;
        }
        apply_migration(db, version, body).await?;
    }
    Ok(())
}

/// Creates the version-tracking table, then checks what the database records
/// against `migrations` and returns the applied versions.
async fn check_applied(
    db: &Db,
    migrations: &[(&'static str, &'static str)],
) -> Result<HashSet<String>, Error> {
    db.execute(CREATE_MIGRATIONS_TABLE)
        .await
        .map_err(|e| Error::query("create schema_migrations", e))?;
    let applied = applied_versions(db).await?;
    // check_known runs first: a database from before the checksum column
    // records versions this build does not have (`0001_init` and on), and its
    // table has no `checksum` column to read. Checking the versions first
    // refuses it as another build's database instead of failing on the
    // missing column.
    check_known(&applied, migrations)?;
    if !has_checksum_column(db).await? {
        // An empty table from before the checksum column: no versions to
        // refuse, but the same older build made it.
        return Err(other_build(
            "schema_migrations has no checksum column",
            REMEDY_RECREATE,
        ));
    }
    check_checksums(db, migrations).await?;
    Ok(applied)
}

/// Whether `schema_migrations` has the `checksum` column. `CREATE TABLE IF
/// NOT EXISTS` leaves a table from an older build as it was.
async fn has_checksum_column(db: &Db) -> Result<bool, Error> {
    let query = if db.is_postgres() {
        "SELECT 1 FROM information_schema.columns \
         WHERE table_schema = current_schema() \
         AND table_name = 'schema_migrations' AND column_name = 'checksum'"
    } else {
        "SELECT 1 FROM pragma_table_info('schema_migrations') WHERE name = 'checksum'"
    };
    let row = db
        .fetch_optional(query)
        .await
        .map_err(|e| Error::query("read schema_migrations columns", e))?;
    Ok(row.is_some())
}

/// The refusal for a database another moss build wrote; `detail` says how
/// this one can tell and `remedy` what to do about it.
fn other_build(detail: &str, remedy: &str) -> Error {
    Error::Message(format!(
        "{detail}: a different kownip build wrote the database; {remedy}"
    ))
}

/// The remedy for a database that this build's migrations cannot reach: it
/// predates the numbered migrations, so only a new data folder works.
const REMEDY_RECREATE: &str = "recreate the data folder (`./dev reset`), or restore a snapshot \
     from the backups folder";

/// The SHA-256 of a migration body, in lowercase hex.
pub(super) fn checksum(body: &str) -> String {
    hex::encode(Sha256::digest(body.as_bytes()))
}

/// Fails when `applied` holds a version that is not in `migrations`: another
/// build wrote the schema, and this build would run against tables it does
/// not know.
fn check_known(
    applied: &HashSet<String>,
    migrations: &[(&'static str, &'static str)],
) -> Result<(), Error> {
    let known: HashSet<&str> = migrations.iter().map(|(version, _)| *version).collect();
    let mut unknown: Vec<&str> = applied
        .iter()
        .map(String::as_str)
        .filter(|version| !known.contains(version))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort_unstable();
    Err(other_build(
        &format!(
            "the database records migrations this build does not have ({})",
            unknown.join(", ")
        ),
        "it is newer than this build (run a build that has them), or it was made before the \
         current baseline (upgrade it through the last build that has its migrations, or \
         recreate the data folder with `./dev reset`). A snapshot from the backups folder \
         restores the state before the last migration",
    ))
}

/// Fails when an applied migration's recorded checksum differs from the
/// embedded body's. Runs after [`check_known`], so every recorded version is
/// one of `migrations`.
async fn check_checksums(
    db: &Db,
    migrations: &[(&'static str, &'static str)],
) -> Result<(), Error> {
    let rows = db
        .fetch_all("SELECT version, checksum FROM schema_migrations")
        .await
        .map_err(|e| Error::query("read schema_migrations", e))?;
    let mut recorded = HashMap::with_capacity(rows.len());
    for row in rows {
        let version: String = row
            .get("version")
            .map_err(|e| Error::query("scan schema_migrations", e))?;
        let sum: String = row
            .get("checksum")
            .map_err(|e| Error::query("scan schema_migrations", e))?;
        recorded.insert(version, sum);
    }
    for (version, body) in migrations {
        if let Some(sum) = recorded.get(*version) {
            if *sum != checksum(body) {
                return Err(Error::Message(format!(
                    "the database was made from a different version of migration {version}: \
                     an applied migration is never edited, so either this build changed the \
                     file (add the next numbered migration instead) or the database came from \
                     a build with another version of it; restore a snapshot from the backups \
                     folder, or recreate the data folder (`./dev reset`)"
                )));
            }
        }
    }
    Ok(())
}

async fn applied_versions(db: &Db) -> Result<HashSet<String>, Error> {
    let rows = db
        .fetch_all("SELECT version FROM schema_migrations")
        .await
        .map_err(|e| Error::query("read schema_migrations", e))?;
    let mut applied = HashSet::with_capacity(rows.len());
    for row in rows {
        let version: String = row
            .get("version")
            .map_err(|e| Error::query("scan schema_migrations", e))?;
        applied.insert(version);
    }
    Ok(applied)
}

/// `body` for one engine: the lines of the other engine's `-- @sqlite` or
/// `-- @postgres` block are dropped. The marker lines are SQL comments and stay.
/// The checksum is of the whole file, so both engines record the same one.
pub(super) fn for_dialect(body: &str, postgres: bool) -> String {
    let (mine, other) = if postgres {
        ("-- @postgres", "-- @sqlite")
    } else {
        ("-- @sqlite", "-- @postgres")
    };
    let mut out = String::with_capacity(body.len());
    let mut skipping = false;
    for line in body.split_inclusive('\n') {
        let marker = line.trim();
        if marker == other {
            skipping = true;
        } else if marker == mine || marker == "-- @end" {
            skipping = false;
        } else if skipping {
            continue;
        }
        out.push_str(line);
    }
    out
}

/// Applies one migration in its own transaction and records it with its
/// checksum.
async fn apply_migration(db: &Db, version: &str, body: &str) -> Result<(), Error> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| Error::query(format!("begin migration {version}"), e))?;

    // Migrations hold several statements, so they need the raw multi-statement
    // executor rather than a prepared query.
    tx.execute_raw(&for_dialect(body, db.is_postgres()))
        .await
        .map_err(|e| Error::query(format!("apply migration {version}"), e))?;

    let insert = tx
        .query(
            "INSERT INTO schema_migrations (version, applied_at, checksum) \
             VALUES (?, CURRENT_TIMESTAMP, ?)",
        )
        .bind(version)
        .bind(checksum(body));
    tx.execute(insert)
        .await
        .map_err(|e| Error::query(format!("record migration {version}"), e))?;

    tx.commit()
        .await
        .map_err(|e| Error::query(format!("commit migration {version}"), e))?;
    Ok(())
}
