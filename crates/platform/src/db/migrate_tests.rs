//! Tests of the migration runner and of the migrations in `migrations/`.
//!
//! They run on SQLite, or on Postgres when `KOWNIP_TEST_POSTGRES_DSN` is set
//! (`dbtest`). A test that needs a migration the repo does not have yet adds
//! one of its own to the list it passes to `migrate_with`, so a new real
//! migration needs no new runner test. What a real migration needs is a test
//! like [`a_pending_migration_runs_on_a_database_with_rows`], written against
//! its own SQL, when it moves or converts data.

use std::path::Path;

use super::dbtest;
use super::migrate::checksum;
use super::{migrate_with, plan_with, Db, MIGRATIONS};

/// The SHA-256 of every migration that has been merged to `main`. A migration
/// is never edited after that: a server that applied it has recorded this
/// checksum and refuses the build otherwise. To change the schema, add the
/// next numbered file and its line here. When a squash replaces migrations
/// with a new baseline, replace their lines with the baseline's.
const FROZEN: &[(&str, &str)] = &[
    (
        "0001_baseline",
        "090b432cc7179d7debb54bc5a6ad66b7117dc1cdaea21aa45b8d2bd9beea6d6d",
    ),
    (
        "0002_match_tried_at",
        "ea7d8963abfdb663f78e793bc290457f63706c5ed8bc412d9246ed19cf8abe54",
    ),
    (
        "0003_lounge_queue",
        "436ac15dd8d3a9f46bb523814c07b6e64071a5e5062dea29d1fd6c1e2aa2e47a",
    ),
    (
        "0004_watch_together",
        "dd850bf0f90fb9eccdc3c09bef8b7b8240e06f5c7c855866271c0eb0db3172f1",
    ),
    (
        "0005_acquisition_defaults",
        "0154160dca03bb4716081f303b3b889585a0f54d70f45b75ed40e29dc7dbee33",
    ),
    (
        "0006_downloader_settings",
        "3c1d8d0ae9bc28a163d90317866157b2a408d5ec690f25c14ac04529b6981886",
    ),
    (
        "0007_history_direct_mode",
        "cc06228481734b075467ac62b33ea9c09ecedb11bdeac077ee44ee1c567d528f",
    ),
    (
        "0008_downloaders",
        "7690196f9e659bdb3f5e4881841388f887c563bf3fa715ccaa1de512acf3d870",
    ),
    (
        "0009_watch_party",
        "d02200c92d320c3edee692093906b169fd6abf07722406e01acf0dbfa59bfb19",
    ),
    (
        "0010_remove_fast_start",
        "42cbb5946f6c4ee671087a52a8bedabb263d450d27fd8b821ad79adf3df1f385",
    ),
    (
        "0011_release_info_url",
        "33910d86d97b4ab6d8b60a4a24d33539cba51c512076e3f896299d095c686bb3",
    ),
    (
        "0012_client_path_mappings",
        "572a94ca7918a48219da9184acd8dd74545b9c49e1abc6169ef900d4db66a9d6",
    ),
    (
        "0013_usenet_password",
        "37f168b32a9fb934a1e0aba9e10956e7878b5582711037baa5275849c84b19c3",
    ),
    (
        "0014_release_delay",
        "4c384dbbde3340850bb9cd1e0075b76cf0272242d3af5dc30ffbcbbe1f63b2e1",
    ),
    (
        "0015_passkey_host",
        "a0787a12e928fa3b7c1c6c262e7ca9e8286fc9f7033fbfd3471a505b2ce5f85d",
    ),
    (
        "0016_rule_origin",
        "eeaf39df81275c288c18ebcc44a4fbb2c55ed9332d9454af56225bee9e575132",
    ),
    (
        "0017_calendar_series",
        "215fbaf9063f8dc26be43f9e98ba47f5b1a7f6bed4ee1f06b94706ada063d37f",
    ),
    (
        "0018_watch_replay",
        "dc41ef895b6706e019b6df0f1c0dcbd4112c56523b903a466b3a7c47a7c3d3bb",
    ),
    (
        "0019_continue_removals",
        "38b53023bda7b05d11b7785184f6ee10063d9ce74d2698db520eab050d5d64c8",
    ),
    (
        "0020_saved_titles",
        "a2ce7fd2bd33d7d133f3ed7cf0b6496616b56042b68975cb7d63a39cdc39eade",
    ),
    (
        "0021_watch_party_removed",
        "6dcd00d942daaa066d047c9b376e8e9e034e50179789182bb6d2e8dda3745539",
    ),
    (
        "0022_double_episodes",
        "e9a672959ba4be0b43887c7fca449a14d5d44d08b599a000d535e7144ea2b2c2",
    ),
    (
        "0023_discover",
        "f418b0cbadaa2c917b63fb7dbc81fc9468408b17d2004d0336203298ed317be7",
    ),
    (
        "0024_discover_topics",
        "fddff62ac83bd4658135c50246ca547b25075b91c17f7c7228a6b6a9a638e079",
    ),
    (
        "0025_home_shown_rows",
        "a106a5693b2bf4aa7652b1f32891354a6bdb8e5d4e2f4311784ef89e07537a93",
    ),
    (
        "0026_grab_removal_owed",
        "38a93cc71efb45d63bca6efa9a3df13b221d0a0a562fb03e07c37022040b8a5c",
    ),
    (
        "0027_indexer_error_code",
        "2fee923e465b7f1af375415bca23e84aad7f842ec862ec947ae443665b71d908",
    ),
    (
        "0028_grab_title_check",
        "094f2bdc066228fee2dc2ee71c6ee33647554d054ad8dc4d197519f2bb488741",
    ),
    (
        "0029_history_tmdb_id",
        "bb24dc559550a5a455b5baf251062c2aceb0985fe0fe7686a597450b867a98df",
    ),
    (
        "0030_title_order_indexes",
        "e0bb58cf513d06556013fef792cb10bb8b1de1e41dbc2f14c217218ec41dbab6",
    ),
];

type Migrations = Vec<(&'static str, &'static str)>;

/// The real migrations followed by `extra`.
fn with(extra: &[(&'static str, &'static str)]) -> Migrations {
    MIGRATIONS
        .iter()
        .copied()
        .chain(extra.iter().copied())
        .collect()
}

async fn exec(db: &Db, query: &str) {
    db.execute(query).await.unwrap();
}

/// A migration that was merged is byte for byte what it was. This is the test
/// that fails when someone edits `0001_baseline.sql` in place, with the next
/// step in its message.
#[test]
fn applied_migrations_never_change() {
    for (version, body) in MIGRATIONS {
        let actual = checksum(body);
        match FROZEN.iter().find(|(v, _)| v == version) {
            Some((_, pinned)) => assert_eq!(
                *pinned, actual,
                "migration {version} changed. A migration that was merged is never edited: \
                 a server that applied it refuses a build whose copy differs. Put the change in \
                 the next numbered file (`migrations/NNNN_<what>.sql`) and register it in \
                 MIGRATIONS."
            ),
            None => panic!(
                "migration {version} is not pinned. Add this line to FROZEN once it is merged: \
                 (\"{version}\", \"{actual}\"),"
            ),
        }
    }
    for (version, _) in FROZEN {
        assert!(
            MIGRATIONS.iter().any(|(v, _)| v == version),
            "FROZEN pins {version}, which MIGRATIONS does not have. After a squash, drop the \
             lines of the migrations it replaced."
        );
    }
}

/// `MIGRATIONS` lists exactly the files in `migrations/`, numbered 0001 upward
/// with no gap, so a file that was added but not registered (it would never
/// run) and a misnumbered one fail here.
#[test]
fn migration_files_match_the_registry() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../migrations");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".sql"))
        .map(|name| name.trim_end_matches(".sql").to_string())
        .collect();
    files.sort();
    let registered: Vec<&str> = MIGRATIONS.iter().map(|(version, _)| *version).collect();
    assert_eq!(
        files, registered,
        "migrations/ and MIGRATIONS differ: register each new file, in order, in migrate.rs"
    );
    for (index, version) in registered.iter().enumerate() {
        let number = version.split('_').next().unwrap();
        assert_eq!(
            number,
            format!("{:04}", index + 1),
            "{version}: migrations are numbered 0001, 0002, ... with no gap"
        );
    }
}

/// A pending migration runs on a database that already holds rows, keeps them
/// and records itself once. It is the pattern for a real data-moving
/// migration: build the database at the previous version, insert rows that
/// the migration must carry over, migrate, and check those rows.
#[tokio::test]
async fn a_pending_migration_runs_on_a_database_with_rows() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, MIGRATIONS).await.unwrap();
    exec(
        db,
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Films', 'movies', '/m', 1)",
    )
    .await;
    exec(
        db,
        "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) VALUES ('mov', 'lib', 'Dune', 'dune', 1, 0)",
    )
    .await;

    // Adds a column, then fills it from the old rows.
    let all = with(&[(
        "0002_test_movie_note",
        "ALTER TABLE movies ADD COLUMN note TEXT NOT NULL DEFAULT 'none';\n\
         UPDATE movies SET note = 'carried over: ' || title;",
    )]);
    let plan = plan_with(db, &all).await.unwrap();
    assert_eq!(plan.applied, MIGRATIONS.len());
    assert_eq!(plan.pending, ["0002_test_movie_note"]);

    migrate_with(db, &all).await.unwrap();
    let row = db
        .query("SELECT title, note FROM movies WHERE id = 'mov'")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(row.get::<String>("title").unwrap(), "Dune");
    assert_eq!(row.get::<String>("note").unwrap(), "carried over: Dune");

    // Recorded once: a second run applies nothing and the plan is empty.
    migrate_with(db, &all).await.unwrap();
    let recorded = db
        .fetch_all("SELECT version FROM schema_migrations")
        .await
        .unwrap();
    assert_eq!(recorded.len(), all.len());
    assert!(plan_with(db, &all).await.unwrap().pending.is_empty());
}

/// `0024_discover_topics` keeps the page each user has as the one of everything,
/// and lets them have others.
#[tokio::test]
async fn the_discover_pages_get_a_topic() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = |version: &str| MIGRATIONS.iter().position(|(v, _)| *v == version).unwrap();
    let topics = at("0024_discover_topics");
    migrate_with(db, &MIGRATIONS[..topics]).await.unwrap();
    exec(
        db,
        "INSERT INTO users (id, username, display_name, is_admin, created_at, updated_at) VALUES ('ann', 'ann', 'Ann', FALSE, 1, 1)",
    )
    .await;
    exec(
        db,
        "INSERT INTO discover_pages (user_id, built_at, page) VALUES ('ann', 7, '{}')",
    )
    .await;
    migrate_with(db, MIGRATIONS).await.unwrap();
    exec(
        db,
        "INSERT INTO discover_pages (user_id, topic, built_at, page) VALUES ('ann', 'films', 8, '{}')",
    )
    .await;
    let rows = db
        .fetch_all(
            "SELECT topic, built_at FROM discover_pages WHERE user_id = 'ann' ORDER BY topic",
        )
        .await
        .unwrap();
    let pages: Vec<(String, i64)> = rows
        .iter()
        .map(|row| (row.get("topic").unwrap(), row.get("built_at").unwrap()))
        .collect();
    assert_eq!(pages, [(String::new(), 7), ("films".to_string(), 8)]);
    // They still go with their user.
    exec(db, "DELETE FROM users WHERE id = 'ann'").await;
    let left = db.fetch_all("SELECT 1 FROM discover_pages").await.unwrap();
    assert!(left.is_empty());
}

/// `0004_watch_together` renames the Lounge tables and columns of a server
/// that holds rooms. Every row comes through under the new names, the library
/// sharing switch keeps its value, the index moves to its new name, and the
/// foreign keys still hold: a new member needs a room that exists, and deleting
/// a room or a user still deletes the rows that hang off it.
#[tokio::test]
async fn the_watch_together_rename_keeps_every_room_row() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0004_watch_together")
        .expect("0004_watch_together is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for statement in [
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES \
         ('u1', 'alice', 'Alice', 1, 1), ('u2', 'bob', 'Bob', 1, 1), ('u3', 'cara', 'Cara', 1, 1)",
        "INSERT INTO libraries (id, name, kind, root_path, created_at, lounge_sharing) VALUES \
         ('private', 'Private', 'movies', '/p', 1, FALSE)",
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES \
         ('shared', 'Shared', 'movies', '/s', 1)",
        "INSERT INTO lounges (id, code, host_user_id, item_id, file_id, duration_ms, settings, \
         phase, position_ms, anchor_ms, rev, created_at, last_active_at) VALUES \
         ('room1', 'ABCD12', 'u1', 'mov1', 'file1', 7200000, '{}', 'playing', 61000, 50, 9, 10, 20), \
         ('room2', 'EFGH34', 'u3', NULL, NULL, 0, '{}', 'idle', 0, 0, 1, 11, 21)",
        "INSERT INTO lounge_members (lounge_id, user_id, name, joined_at) VALUES \
         ('room1', 'u1', 'Alice', 12), ('room1', 'u2', 'Bob', 13)",
        "INSERT INTO lounge_invites (lounge_id, user_id) VALUES ('room1', 'u3')",
        "INSERT INTO lounge_passes (lounge_id, user_id) VALUES ('room1', 'u2')",
        "INSERT INTO lounge_queue (lounge_id, pos, entry_id, item_id, added_by) VALUES \
         ('room1', 0, 7, 'mov2', 'u1'), ('room1', 1, 8, 'mov3', 'u2')",
        "INSERT INTO lounge_history (lounge_id, pos, item_id) VALUES ('room1', 0, 'mov0')",
    ] {
        exec(db, statement).await;
    }

    assert_eq!(
        plan_with(db, MIGRATIONS).await.unwrap().pending[0],
        "0004_watch_together"
    );
    migrate_with(db, &MIGRATIONS[..=at]).await.unwrap();

    // Each row as one line of text: `||` turns numbers into text on both engines.
    let lines = |sql: String| async move {
        db.fetch_all(&sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
            .iter()
            .map(|row| row.get::<String>("line").unwrap())
            .collect::<Vec<_>>()
    };
    let select = |columns: &[&str], rest: &str| {
        format!("SELECT {} AS line {rest}", columns.join(" || ' ' || "))
    };
    assert_eq!(
        lines(select(
            &[
                "id",
                "code",
                "host_user_id",
                "COALESCE(item_id, '-')",
                "COALESCE(file_id, '-')",
                "duration_ms",
                "settings",
                "phase",
                "position_ms",
                "anchor_ms",
                "rev",
                "created_at",
                "last_active_at",
            ],
            "FROM watch_together_rooms ORDER BY id",
        ))
        .await,
        [
            "room1 ABCD12 u1 mov1 file1 7200000 {} playing 61000 50 9 10 20",
            "room2 EFGH34 u3 - - 0 {} idle 0 0 1 11 21",
        ]
    );
    assert_eq!(
        lines(select(
            &["room_id", "user_id", "name", "joined_at"],
            "FROM watch_together_members ORDER BY user_id",
        ))
        .await,
        ["room1 u1 Alice 12", "room1 u2 Bob 13"]
    );
    assert_eq!(
        lines(select(
            &["room_id", "user_id"],
            "FROM watch_together_invites"
        ))
        .await,
        ["room1 u3"]
    );
    assert_eq!(
        lines(select(
            &["room_id", "user_id"],
            "FROM watch_together_passes"
        ))
        .await,
        ["room1 u2"]
    );
    assert_eq!(
        lines(select(
            &["room_id", "pos", "entry_id", "item_id", "added_by"],
            "FROM watch_together_queue ORDER BY pos",
        ))
        .await,
        ["room1 0 7 mov2 u1", "room1 1 8 mov3 u2"]
    );
    assert_eq!(
        lines(select(
            &["room_id", "pos", "item_id"],
            "FROM watch_together_history"
        ))
        .await,
        ["room1 0 mov0"]
    );
    let sharing = db
        .fetch_all("SELECT id, watch_together_sharing FROM libraries ORDER BY id")
        .await
        .unwrap()
        .iter()
        .map(|row| {
            (
                row.get::<String>("id").unwrap(),
                row.get::<bool>("watch_together_sharing").unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sharing,
        [("private".to_string(), false), ("shared".to_string(), true)]
    );

    // The old names are gone, and the index moved to the new one.
    for old in [
        "SELECT id FROM lounges",
        "SELECT lounge_id FROM watch_together_members",
        "SELECT lounge_sharing FROM libraries",
    ] {
        assert!(db.fetch_all(old).await.is_err(), "{old} still works");
    }
    let indexes = schema(db).await;
    assert!(
        indexes
            .iter()
            .any(|line| line.contains("watch_together_rooms_last_active")),
        "no watch_together_rooms_last_active index: {indexes:?}"
    );
    assert!(
        !indexes
            .iter()
            .any(|line| line.contains("lounges_last_active")),
        "the old index is still there: {indexes:?}"
    );

    // The foreign keys point at the renamed tables.
    exec(
        db,
        "INSERT INTO watch_together_members (room_id, user_id, name, joined_at) \
         VALUES ('room2', 'u3', 'Cara', 30)",
    )
    .await;
    assert!(
        db.execute("INSERT INTO watch_together_passes (room_id, user_id) VALUES ('no-room', 'u1')")
            .await
            .is_err(),
        "a pass for a room that does not exist was accepted"
    );
    exec(db, "DELETE FROM users WHERE id = 'u2'").await;
    assert_eq!(
        lines(select(
            &["room_id", "user_id"],
            "FROM watch_together_members ORDER BY room_id, user_id",
        ))
        .await,
        ["room1 u1", "room2 u3"]
    );
    assert!(lines(select(&["user_id"], "FROM watch_together_passes"))
        .await
        .is_empty());
    exec(db, "DELETE FROM watch_together_rooms WHERE id = 'room1'").await;
    for table in [
        "watch_together_members",
        "watch_together_invites",
        "watch_together_passes",
        "watch_together_queue",
        "watch_together_history",
    ] {
        let left = db
            .fetch_all(&format!(
                "SELECT room_id FROM {table} WHERE room_id = 'room1'"
            ))
            .await
            .unwrap();
        assert!(left.is_empty(), "{table} kept rows of a deleted room");
    }
    assert_eq!(
        lines(select(&["room_id"], "FROM watch_together_members")).await,
        ["room2"]
    );
}

/// `0009_watch_party` renames the Watch Together tables and the library sharing
/// column of a server that holds rooms. Every row comes through, the index moves
/// to its new name, and the foreign keys still hold.
#[tokio::test]
async fn the_watch_party_rename_keeps_every_room_row() {
    const TABLES: [(&str, &str); 6] = [
        ("rooms", "id"),
        ("members", "room_id"),
        ("invites", "room_id"),
        ("passes", "room_id"),
        ("queue", "room_id"),
        ("history", "room_id"),
    ];
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0009_watch_party")
        .expect("0009_watch_party is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for statement in [
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES \
         ('u1', 'alice', 'Alice', 1, 1), ('u2', 'bob', 'Bob', 1, 1)",
        "INSERT INTO libraries (id, name, kind, root_path, created_at, watch_together_sharing) \
         VALUES ('private', 'Private', 'movies', '/p', 1, FALSE), \
         ('shared', 'Shared', 'movies', '/s', 1, TRUE)",
        "INSERT INTO watch_together_rooms (id, code, host_user_id, item_id, file_id, duration_ms, \
         settings, phase, position_ms, anchor_ms, rev, created_at, last_active_at) VALUES \
         ('room1', 'ABCD12', 'u1', 'mov1', 'file1', 7200000, '{}', 'playing', 61000, 50, 9, 10, 20)",
        "INSERT INTO watch_together_members (room_id, user_id, name, joined_at) VALUES \
         ('room1', 'u1', 'Alice', 12)",
        "INSERT INTO watch_together_invites (room_id, user_id) VALUES ('room1', 'u2')",
        "INSERT INTO watch_together_passes (room_id, user_id) VALUES ('room1', 'u2')",
        "INSERT INTO watch_together_queue (room_id, pos, entry_id, item_id, added_by) VALUES \
         ('room1', 0, 7, 'mov2', 'u1')",
        "INSERT INTO watch_together_history (room_id, pos, item_id) VALUES ('room1', 0, 'mov0')",
    ] {
        exec(db, statement).await;
    }

    migrate_with(db, &MIGRATIONS[..=at]).await.unwrap();

    let rooms_of = |table: &'static str, column: &'static str| async move {
        db.fetch_all(&format!("SELECT {column} AS room FROM watch_party_{table}"))
            .await
            .unwrap_or_else(|e| panic!("watch_party_{table}: {e}"))
            .iter()
            .map(|row| row.get::<String>("room").unwrap())
            .collect::<Vec<_>>()
    };
    for (table, column) in TABLES {
        assert_eq!(rooms_of(table, column).await, ["room1"], "{table}");
        let old = format!("SELECT {column} FROM watch_together_{table}");
        assert!(db.fetch_all(&old).await.is_err(), "{old} still works");
    }
    let sharing = db
        .fetch_all("SELECT watch_party_sharing FROM libraries ORDER BY id")
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<bool>("watch_party_sharing").unwrap())
        .collect::<Vec<_>>();
    assert_eq!(sharing, [false, true]);
    let indexes = schema(db).await;
    assert!(indexes
        .iter()
        .any(|line| line.contains("watch_party_rooms_last_active")));
    assert!(!indexes
        .iter()
        .any(|line| line.contains("watch_together_rooms_last_active")));

    // The foreign keys point at the renamed tables.
    assert!(
        db.execute("INSERT INTO watch_party_passes (room_id, user_id) VALUES ('no-room', 'u1')")
            .await
            .is_err(),
        "a pass for a room that does not exist was accepted"
    );
    exec(db, "DELETE FROM watch_party_rooms WHERE id = 'room1'").await;
    for (table, column) in TABLES {
        assert!(
            rooms_of(table, column).await.is_empty(),
            "{table} kept rows of a deleted room"
        );
    }
}

/// A migration that fails halfway leaves no trace: not its first statement,
/// not its row in `schema_migrations`. The next start tries it again.
#[tokio::test]
async fn a_failing_migration_changes_nothing() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, MIGRATIONS).await.unwrap();

    let broken = with(&[(
        "0002_test_half_done",
        "CREATE TABLE half_done (id INTEGER);\nINSERT INTO no_such_table VALUES (1);",
    )]);
    let err = migrate_with(db, &broken).await.unwrap_err().to_string();
    assert!(err.contains("0002_test_half_done"), "{err}");

    assert!(
        db.fetch_all("SELECT id FROM half_done").await.is_err(),
        "the first statement of a failed migration was kept"
    );
    let plan = plan_with(db, &broken).await.unwrap();
    assert_eq!(plan.pending, ["0002_test_half_done"]);
    assert_eq!(plan.applied, MIGRATIONS.len());
}

/// A database that applied a migration refuses a build whose copy of it
/// differs, and the message says what to do (not "recreate your data").
#[tokio::test]
async fn an_edited_applied_migration_is_refused() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let applied = with(&[("0002_test_edit", "CREATE TABLE edit_me (id INTEGER)")]);
    migrate_with(db, &applied).await.unwrap();

    let edited = with(&[(
        "0002_test_edit",
        "CREATE TABLE edit_me (id INTEGER, extra TEXT)",
    )]);
    for err in [
        migrate_with(db, &edited).await.unwrap_err().to_string(),
        plan_with(db, &edited).await.unwrap_err().to_string(),
    ] {
        assert!(err.contains("0002_test_edit"), "{err}");
        assert!(err.contains("never edited"), "{err}");
        assert!(err.contains("next numbered migration"), "{err}");
    }
}

/// Upgrading step by step, as a server does across builds, ends at the schema
/// that applying everything at once gives. With a real second migration this
/// compares every split of the real list; today it adds a test migration so
/// the comparison has a step to take.
#[tokio::test]
async fn upgrading_in_steps_matches_applying_all_at_once() {
    let all = with(&[(
        "0002_test_marker",
        "CREATE TABLE step_marker (id INTEGER PRIMARY KEY, n INTEGER NOT NULL DEFAULT 0);\n\
         CREATE INDEX step_marker_n ON step_marker (n);",
    )]);

    let expected = {
        let whole = dbtest::open_empty_db().await;
        migrate_with(whole.db(), &all).await.unwrap();
        schema(whole.db()).await
    };
    assert!(
        expected.iter().any(|line| line.contains("step_marker_n")),
        "the schema listing misses an index: {expected:?}"
    );

    for cut in 1..all.len() {
        let stepped = dbtest::open_empty_db().await;
        migrate_with(stepped.db(), &all[..cut]).await.unwrap();
        migrate_with(stepped.db(), &all).await.unwrap();
        assert_eq!(
            schema(stepped.db()).await,
            expected,
            "upgrading from the first {cut} migration(s) differs from applying all {}",
            all.len()
        );
    }
}

/// The tables, columns and indexes of a database as sorted text lines, the
/// same for two databases that have the same schema.
async fn schema(db: &Db) -> Vec<String> {
    let query = if db.is_postgres() {
        "SELECT (table_name || '.' || column_name || ' ' || data_type || ' ' || is_nullable \
                 || ' ' || COALESCE(column_default, ''))::text AS line \
         FROM information_schema.columns WHERE table_schema = current_schema() \
         UNION ALL \
         SELECT ('index ' || tablename || '.' || indexname)::text AS line \
         FROM pg_indexes WHERE schemaname = current_schema()"
    } else {
        "SELECT (type || ' ' || name || ' ' || COALESCE(sql, '')) AS line \
         FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'"
    };
    let mut lines: Vec<String> = db
        .fetch_all(query)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String>("line").unwrap())
        .collect();
    lines.sort();
    lines
}

/// `0005_acquisition_defaults` keeps what a server used before it: the first
/// profile and the first library of each kind by name become the stored
/// defaults. Open grabs keep their rows, with no category.
#[tokio::test]
async fn the_acquisition_defaults_keep_the_old_first_by_name_choice() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0005_acquisition_defaults")
        .expect("0005_acquisition_defaults is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for statement in [
        "INSERT INTO quality_profiles (id, name_key, body, created_at, updated_at) VALUES \
         ('pz', 'zeta', '{}', 1, 1), ('pa', 'alpha', '{}', 2, 2)",
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES \
         ('m2', 'Zoo films', 'movies', '/z', 1), ('m1', 'films', 'movies', '/f', 1), \
         ('s1', 'Shows', 'shows', '/s', 1)",
        "INSERT INTO grabs (id, client_name, client_item_id, protocol, release_title, guid, state, \
         created_at, updated_at) VALUES ('g1', 'SAB', 'nzo1', 'usenet', 'A.Film', 'guid', 'downloading', 1, 1)",
    ] {
        exec(db, statement).await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();
    let row = db
        .fetch_one("SELECT profile_id, movies_library_id, shows_library_id FROM acquisition_defaults WHERE id = 1")
        .await
        .unwrap();
    assert_eq!(row.get::<String>("profile_id").unwrap(), "pa");
    assert_eq!(row.get::<String>("movies_library_id").unwrap(), "m1");
    assert_eq!(row.get::<String>("shows_library_id").unwrap(), "s1");
    let grab = db
        .fetch_one("SELECT state, category FROM grabs WHERE id = 'g1'")
        .await
        .unwrap();
    assert_eq!(grab.get::<String>("state").unwrap(), "downloading");
    assert_eq!(grab.get::<Option<String>>("category").unwrap(), None);

    // Deleting a default library clears it.
    exec(db, "DELETE FROM libraries WHERE id = 's1'").await;
    let row = db
        .fetch_one("SELECT shows_library_id FROM acquisition_defaults WHERE id = 1")
        .await
        .unwrap();
    assert_eq!(row.get::<Option<String>>("shows_library_id").unwrap(), None);
}

/// A stored download client body as the server wrote it before
/// `0006_downloader_settings`: the engine settings sit in the client's JSON.
fn client_body(kind: &str, priority: u8, enabled: bool, engine: &str) -> String {
    format!(
        r#"{{"name":"n","kind":"{kind}","host":"h","port":563,"use_tls":true,"url_base":"","username":"u","category":"kownip","priority":{priority},"enabled":{enabled},"remove_completed":true,"remove_failed":true,"connections":20,"idle_connections":3,"on_demand":true,"tags":[]{engine}}}"#
    )
}

async fn insert_client(db: &Db, id: &str, body: &str) {
    exec(
        db,
        &format!(
            "INSERT INTO download_clients (id, name_key, body, secret, created_at, updated_at) \
             VALUES ('{id}', '{id}', '{}', 'sealed', 1, 1)",
            body.replace('\'', "''")
        ),
    )
    .await;
}

/// Every migration up to `version`, included.
fn through(version: &str) -> &'static [(&'static str, &'static str)] {
    let at = MIGRATIONS
        .iter()
        .position(|(v, _)| *v == version)
        .unwrap_or_else(|| panic!("{version} is registered"));
    &MIGRATIONS[..=at]
}

async fn migrate_before_downloader_settings(db: &Db) {
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0006_downloader_settings")
        .expect("0006_downloader_settings is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
}

/// The engine settings that `0006_downloader_settings` takes off the client.
const MOVED: [&str; 15] = [
    "verify",
    "repair",
    "on_unhealthy",
    "fast_start",
    "fast_start_bytes",
    "fast_start_head_bytes",
    "fast_start_tail_bytes",
    "fast_start_max_age_days",
    "prefetch_continue",
    "prefetch_next_episode",
    "prefetch_hover",
    "prefetch_title_open",
    "prefetch_connections",
    "prefetch_hover_dwell_ms",
    "prefetch_per_minute",
];

async fn body_of(db: &Db, id: &str) -> serde_json::Value {
    let row = db
        .query("SELECT body FROM download_clients WHERE id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap();
    serde_json::from_str(&row.get::<String>("body").unwrap()).unwrap()
}

/// The downloader settings take the values of the enabled built-in Usenet
/// client that is first (priority 1 first, the lowest id on a tie), and no
/// client keeps them: a disabled client, a client of another priority and a
/// client of another kind do not decide, and the settings that stay per client
/// stay.
#[tokio::test]
async fn the_downloader_settings_come_from_the_first_enabled_usenet_client() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_before_downloader_settings(db).await;
    let engine = |verify: &str,
                  repair: &str,
                  unhealthy: &str,
                  fast: bool,
                  bytes: u64,
                  conns: u32| {
        format!(
            r#","verify":"{verify}","repair":"{repair}","on_unhealthy":"{unhealthy}","fast_start":{fast},"fast_start_bytes":{bytes},"fast_start_head_bytes":8388608,"fast_start_tail_bytes":1048576,"fast_start_max_age_days":30,"prefetch_continue":false,"prefetch_next_episode":true,"prefetch_hover":false,"prefetch_title_open":true,"prefetch_connections":{conns},"prefetch_hover_dwell_ms":900,"prefetch_per_minute":60"#
        )
    };
    // Second by priority.
    insert_client(
        db,
        "a",
        &client_body(
            "usenet",
            2,
            true,
            &engine("full", "off", "nothing", false, 5_000_000_000, 6),
        ),
    )
    .await;
    // First by priority and the lower id of the two.
    insert_client(
        db,
        "b",
        &client_body(
            "usenet",
            1,
            true,
            &engine("header", "on", "remove", true, 7_000_000_000, 4),
        ),
    )
    .await;
    // The same priority, a later id.
    insert_client(
        db,
        "z",
        &client_body(
            "usenet",
            1,
            true,
            &engine("full", "off", "research", false, 9_000_000_000, 3),
        ),
    )
    .await;
    // First of all, but disabled.
    insert_client(
        db,
        "c",
        &client_body(
            "usenet",
            1,
            false,
            &engine("full", "off", "nothing", false, 3_000_000_000, 2),
        ),
    )
    .await;
    // Another kind; its body holds the keys as nulls, as the server wrote them.
    insert_client(
        db,
        "q",
        &client_body(
            "qbittorrent",
            1,
            true,
            r#","verify":null,"repair":null,"on_unhealthy":null,"fast_start":null"#,
        ),
    )
    .await;

    migrate_with(db, through("0006_downloader_settings"))
        .await
        .unwrap();

    let row = db
        .query("SELECT * FROM downloader_settings")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(row.get::<i64>("id").unwrap(), 1);
    assert_eq!(row.get::<Option<i64>>("speed_limit").unwrap(), None);
    assert_eq!(row.get::<String>("verify").unwrap(), "header");
    assert_eq!(row.get::<String>("repair").unwrap(), "on");
    assert_eq!(row.get::<String>("on_unhealthy").unwrap(), "remove");
    assert!(row.get::<bool>("fast_start").unwrap());
    assert_eq!(row.get::<i64>("fast_start_bytes").unwrap(), 7_000_000_000);
    assert_eq!(row.get::<i64>("fast_start_head_bytes").unwrap(), 8_388_608);
    assert_eq!(row.get::<i64>("fast_start_tail_bytes").unwrap(), 1_048_576);
    assert_eq!(row.get::<i64>("fast_start_max_age_days").unwrap(), 30);
    assert!(!row.get::<bool>("prefetch_continue").unwrap());
    assert!(row.get::<bool>("prefetch_next_episode").unwrap());
    assert!(!row.get::<bool>("prefetch_hover").unwrap());
    assert!(row.get::<bool>("prefetch_title_open").unwrap());
    assert_eq!(row.get::<i64>("prefetch_connections").unwrap(), 4);
    assert_eq!(row.get::<i64>("prefetch_hover_dwell_ms").unwrap(), 900);
    assert_eq!(row.get::<i64>("prefetch_per_minute").unwrap(), 60);
    assert!(!row.get::<bool>("paused").unwrap());
    assert_eq!(row.get::<Option<i64>>("resume_at").unwrap(), None);

    for id in ["a", "b", "c", "z", "q"] {
        let body = body_of(db, id).await;
        for key in MOVED {
            assert!(body.get(key).is_none(), "client {id} still holds {key}");
        }
    }
    let usenet = body_of(db, "b").await;
    assert_eq!(usenet["connections"], 20);
    assert_eq!(usenet["idle_connections"], 3);
    assert_eq!(usenet["on_demand"], true);
    assert_eq!(usenet["priority"], 1);
    assert_eq!(usenet["host"], "h");
    let other = body_of(db, "q").await;
    assert_eq!(other["kind"], "qbittorrent");
    assert_eq!(other["connections"], 20);
    assert_eq!(other["username"], "u");
}

/// Without an enabled built-in Usenet client the row holds the defaults, and a
/// client saved before a setting existed leaves that setting at its default.
#[tokio::test]
async fn the_downloader_settings_start_at_the_defaults() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_before_downloader_settings(db).await;
    insert_client(
        db,
        "off",
        &client_body("usenet", 1, false, r#","verify":"full""#),
    )
    .await;
    migrate_with(db, through("0006_downloader_settings"))
        .await
        .unwrap();
    let row = db
        .query(
            "SELECT verify, repair, fast_start_bytes, prefetch_per_minute FROM downloader_settings",
        )
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(row.get::<String>("verify").unwrap(), "header");
    assert_eq!(row.get::<String>("repair").unwrap(), "on");
    assert_eq!(row.get::<i64>("fast_start_bytes").unwrap(), 20_000_000_000);
    assert_eq!(row.get::<i64>("prefetch_per_minute").unwrap(), 30);
    assert!(body_of(db, "off").await.get("verify").is_none());
    drop(test);

    let sparse = dbtest::open_empty_db().await;
    let db = sparse.db();
    migrate_before_downloader_settings(db).await;
    insert_client(
        db,
        "old",
        &client_body("usenet", 1, true, r#","verify":"full""#),
    )
    .await;
    migrate_with(db, through("0006_downloader_settings"))
        .await
        .unwrap();
    let row = db
        .query("SELECT verify, repair, on_unhealthy FROM downloader_settings")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(row.get::<String>("verify").unwrap(), "full");
    assert_eq!(row.get::<String>("repair").unwrap(), "on");
    assert_eq!(row.get::<String>("on_unhealthy").unwrap(), "research");
}

/// A block marked for one engine runs on that engine only, and the lines
/// outside a block on both.
#[test]
fn a_dialect_block_runs_on_its_engine_only() {
    let body = "A;\n-- @sqlite\nB;\n-- @end\nC;\n-- @postgres\nD;\n-- @end\nE;\n";
    let sqlite = super::migrate::for_dialect(body, false);
    let postgres = super::migrate::for_dialect(body, true);
    let statements = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| !l.starts_with("--"))
            .map(str::to_string)
            .collect()
    };
    assert_eq!(statements(&sqlite), ["A;", "B;", "C;", "E;"]);
    assert_eq!(statements(&postgres), ["A;", "C;", "D;", "E;"]);
}

/// The columns of `playback_history`, in the baseline's order.
const HISTORY_COLUMNS: [&str; 42] = [
    "session_id",
    "user_id",
    "owner_kind",
    "owner_id",
    "series_id",
    "library_id",
    "file_id",
    "client_name",
    "mode",
    "transcode_reason",
    "video_codec",
    "video_width",
    "video_height",
    "duration_ms",
    "started_at",
    "last_seen_at",
    "ended_at",
    "start_position_ms",
    "end_position_ms",
    "watch_ms",
    "completed",
    "bytes",
    "end_reason",
    "play_method",
    "client_version",
    "client_ip",
    "remote",
    "encoder_kind",
    "encoder",
    "tone_mapped",
    "subtitle_delivery",
    "burned_subtitle_format",
    "out_video_codec",
    "out_width",
    "out_height",
    "audio_language",
    "audio_action",
    "audio_channels",
    "start_saved_at",
    "start_saved_position_ms",
    "start_saved_duration_ms",
    "start_saved_watched",
];

/// Every `playback_history` row as one line of text, by session id.
async fn history_rows(db: &Db) -> Vec<String> {
    let line = HISTORY_COLUMNS
        .iter()
        .map(|column| format!("COALESCE(CAST({column} AS TEXT), '-')"))
        .collect::<Vec<_>>()
        .join(" || ' ' || ");
    db.fetch_all(&format!(
        "SELECT {line} AS line FROM playback_history ORDER BY session_id"
    ))
    .await
    .unwrap()
    .iter()
    .map(|row| row.get::<String>("line").unwrap())
    .collect()
}

/// The columns of `playback_history` with their types, defaults and keys, and
/// its indexes.
async fn history_shape(db: &Db) -> Vec<String> {
    let query = if db.is_postgres() {
        "SELECT (column_name || ' ' || data_type || ' ' || is_nullable || ' ' \
                 || COALESCE(column_default, ''))::text AS line \
         FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = 'playback_history' \
         UNION ALL \
         SELECT ('index ' || indexname || ' ' || indexdef)::text AS line \
         FROM pg_indexes WHERE schemaname = current_schema() AND tablename = 'playback_history'"
    } else {
        "SELECT (name || ' ' || type || ' ' || \"notnull\" || ' ' || COALESCE(dflt_value, '') \
                 || ' ' || pk) AS line FROM pragma_table_info('playback_history') \
         UNION ALL \
         SELECT ('index ' || name || ' ' || sql) AS line FROM sqlite_master \
         WHERE type = 'index' AND tbl_name = 'playback_history' AND sql IS NOT NULL"
    };
    let mut lines: Vec<String> = db
        .fetch_all(query)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String>("line").unwrap())
        .collect();
    lines.sort();
    lines
}

/// `0007_history_direct_mode` lets a history row hold the mode `direct`. A
/// server's rows come through with every value, the columns and indexes stay as
/// they were, a direct row can be written, and a mode that is none of the three
/// is still refused.
#[tokio::test]
async fn the_history_direct_mode_keeps_every_history_row() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0007_history_direct_mode")
        .expect("0007_history_direct_mode is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    let columns = HISTORY_COLUMNS.join(", ");
    exec(
        db,
        &format!(
            "INSERT INTO playback_history ({columns}) VALUES \
             ('s1', 'u1', 'movie', 'm1', NULL, 'l1', 'f1', 'tv', 'remux', '', 'h264', 1920, 1080, \
              7200000, 100, 200, 300, 0, 3600000, 3500000, TRUE, 123456789, 'stopped', \
              'direct_stream', '1.2', '10.0.0.2', TRUE, '', '', FALSE, 'stream', '', 'h264', \
              1920, 1080, 'en', 'copy', 6, 90, 60000, 7200000, FALSE), \
             ('s2', 'u2', 'episode', 'e1', 'sr1', 'l2', 'f2', 'phone', 'transcode', \
              'video codec', 'hevc', 3840, 2160, 2400000, 400, 500, NULL, 1000, 2000, 1000, \
              FALSE, 42, '', 'transcode', '', '', FALSE, 'hardware', 'h264_videotoolbox', \
              TRUE, 'burned', 'ass', 'h264', 1280, 720, 'ja', 'transcode', 2, NULL, 0, 0, TRUE)"
        ),
    )
    .await;
    let rows = history_rows(db).await;
    let shape = history_shape(db).await;
    assert_eq!(rows.len(), 2);
    for index in [
        "playback_history_started",
        "playback_history_user_started",
        "playback_history_owner",
        "playback_history_series",
    ] {
        assert!(
            shape
                .iter()
                .any(|line| line.starts_with(&format!("index {index} "))),
            "{index} is missing: {shape:?}"
        );
    }

    assert_eq!(
        plan_with(db, MIGRATIONS).await.unwrap().pending[0],
        "0007_history_direct_mode"
    );
    migrate_with(db, &MIGRATIONS[..=at]).await.unwrap();

    assert_eq!(history_rows(db).await, rows);
    assert_eq!(history_shape(db).await, shape);
    exec(
        db,
        "INSERT INTO playback_history (session_id, user_id, owner_kind, owner_id, library_id, \
         file_id, client_name, mode, transcode_reason, video_codec, video_width, video_height, \
         duration_ms, started_at, last_seen_at, start_position_ms, end_position_ms, watch_ms, \
         bytes) VALUES ('s3', 'u1', 'movie', 'm2', 'l1', 'f3', 'tv', 'direct', '', 'h264', \
         1920, 1080, 100, 600, 600, 0, 0, 0, 0)",
    )
    .await;
    assert!(
        db.execute(
            "INSERT INTO playback_history (session_id, user_id, owner_kind, owner_id, library_id, \
             file_id, client_name, mode, transcode_reason, video_codec, video_width, \
             video_height, duration_ms, started_at, last_seen_at, start_position_ms, \
             end_position_ms, watch_ms, bytes) VALUES ('s4', 'u1', 'movie', 'm2', 'l1', 'f3', \
             'tv', 'copy', '', 'h264', 1920, 1080, 100, 600, 600, 0, 0, 0, 0)",
        )
        .await
        .is_err(),
        "a mode that is not direct, remux or transcode was accepted"
    );
}

/// A download client body as the server wrote it between
/// `0006_downloader_settings` and `0008_downloaders`.
fn client_body_0007(kind: &str, fields: &str) -> String {
    format!(
        r#"{{"name":"{kind} client","kind":"{kind}","host":"news.example","port":563,"use_tls":true,"url_base":"","username":"u","category":"kownip","priority":1,"enabled":true,"remove_completed":true,"remove_failed":true,"tags":[]{fields}}}"#
    )
}

async fn insert_stream_file(db: &Db, id: &str, kind: &str) {
    exec(
        db,
        &format!(
            "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) \
             VALUES ('{id}', 'movie', 'm', 'lib', '{id}.mkv', 1, 1, 'v', 1)"
        ),
    )
    .await;
    let (layout, hash, file) = match kind {
        "usenet" => ("'lk'", "NULL", "NULL"),
        _ => ("NULL", "'hash'", "0"),
    };
    exec(
        db,
        &format!(
            "INSERT INTO stream_sources (file_id, kind, source_key, name, size, layout_key, torrent_hash, torrent_file, updated_at) \
             VALUES ('{id}', '{kind}', 'k', 'n', 1, {layout}, {hash}, {file}, 1)"
        ),
    )
    .await;
}

async fn stream_client(db: &Db, id: &str) -> Option<String> {
    db.query("SELECT client_id FROM stream_sources WHERE file_id = ?")
        .bind(id)
        .fetch_one(db)
        .await
        .unwrap()
        .get("client_id")
        .unwrap()
}

/// `0008_downloaders` makes each built-in client a downloader of its own: a
/// Usenet client's connection becomes its one account, its mode comes from
/// `on_demand`, and the downloader-wide settings land on every built-in Usenet
/// client, split by mode. Stream files name the downloader that serves them, and
/// every other client loses the keys only built-in clients had.
#[tokio::test]
async fn the_downloaders_migration_moves_each_client_onto_its_own_downloader() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, through("0007_history_direct_mode"))
        .await
        .unwrap();
    exec(
        db,
        "UPDATE downloader_settings SET speed_limit = 5000000, verify = 'full', repair = 'off', \
         on_unhealthy = 'nothing', fast_start = FALSE, fast_start_bytes = 7000000000, \
         prefetch_connections = 4, prefetch_hover = FALSE, paused = TRUE, resume_at = 99",
    )
    .await;
    insert_client(
        db,
        "od",
        &client_body_0007(
            "usenet",
            r#","on_demand":true,"connections":20,"idle_connections":3,"priority":2"#,
        )
        .replace(r#""priority":1,"#, ""),
    )
    .await;
    insert_client(
        db,
        "dl",
        &client_body_0007("usenet", r#","on_demand":false,"connections":null"#).replace(
            r#""port":563,"use_tls":true"#,
            r#""port":0,"use_tls":false"#,
        ),
    )
    .await;
    insert_client(
        db,
        "tor",
        &client_body_0007("torrent", r#","on_demand":true"#),
    )
    .await;
    insert_client(
        db,
        "sab",
        &client_body_0007(
            "sabnzbd",
            r#","on_demand":false,"connections":null,"idle_connections":null"#,
        ),
    )
    .await;
    exec(
        db,
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Films', 'movies', '/m', 1)",
    )
    .await;
    insert_stream_file(db, "fu", "usenet").await;
    insert_stream_file(db, "ft", "torrent").await;

    migrate_with(db, through("0008_downloaders")).await.unwrap();

    let gone = ["on_demand", "connections", "idle_connections"];
    let od = body_of(db, "od").await;
    assert_eq!(od["mode"], "on_demand");
    assert_eq!(od["priority"], 2);
    assert_eq!(
        (od["host"].as_str(), od["port"].as_i64()),
        (Some(""), Some(0))
    );
    let account = &od["accounts"][0];
    assert_eq!(od["accounts"].as_array().unwrap().len(), 1);
    assert_eq!(account["name"], "usenet client");
    assert_eq!(account["host"], "news.example");
    assert_eq!(account["port"], 563);
    assert_eq!(account["use_tls"], true);
    assert_eq!(account["username"], "u");
    assert_eq!(account["connections"], 20);
    assert_eq!(account["idle_connections"], 3);
    assert_eq!(account["priority"], 0);
    assert_eq!(account["enabled"], true);
    assert_eq!(od["verify"], "full");
    assert_eq!(od["repair"], "off");
    assert_eq!(od["on_unhealthy"], "nothing");
    assert_eq!(od["fast_start"]["fast_start"], false);
    assert_eq!(od["fast_start"]["fast_start_bytes"], 7_000_000_000_i64);
    assert_eq!(od["prefetch"]["prefetch_connections"], 4);
    assert_eq!(od["prefetch"]["prefetch_hover"], false);
    assert_eq!(od["prefetch"]["prefetch_continue"], true);
    for key in gone
        .iter()
        .chain(&["speed_limit_bytes_per_second", "paused", "resume_at"])
    {
        assert!(od.get(*key).is_none(), "the on-demand client holds {key}");
    }

    let dl = body_of(db, "dl").await;
    assert_eq!(dl["mode"], "download");
    let account = &dl["accounts"][0];
    assert_eq!(account["port"], 119, "a port of 0 was the plain default");
    assert_eq!(account["use_tls"], false);
    assert_eq!(account["connections"], 8, "no connections was the default");
    assert!(account.get("idle_connections").is_none());
    assert_eq!(dl["verify"], "full");
    assert_eq!(dl["speed_limit_bytes_per_second"], 5_000_000);
    assert_eq!(dl["paused"], true);
    assert_eq!(dl["resume_at"], 99);
    for key in gone
        .iter()
        .chain(&["repair", "on_unhealthy", "fast_start", "prefetch"])
    {
        assert!(dl.get(*key).is_none(), "the download client holds {key}");
    }
    let (a, b) = (
        od["accounts"][0]["id"].as_str().unwrap(),
        dl["accounts"][0]["id"].as_str().unwrap(),
    );
    assert_ne!(a, b);
    for id in [a, b] {
        let parts: Vec<_> = id.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12], "{id} is not a uuid");
        assert!(id
            .chars()
            .all(|c| c == '-' || c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    let tor = body_of(db, "tor").await;
    assert_eq!(tor["mode"], "on_demand");
    let sab = body_of(db, "sab").await;
    assert_eq!(sab["host"], "news.example");
    assert!(sab.get("mode").is_none());
    for body in [&tor, &sab] {
        for key in gone {
            assert!(body.get(key).is_none(), "{body} holds {key}");
        }
    }

    assert_eq!(
        stream_client(db, "fu").await.as_deref(),
        Some("od"),
        "the on-demand Usenet client serves Usenet files, before a client of a lower priority"
    );
    assert_eq!(stream_client(db, "ft").await.as_deref(), Some("tor"));
    assert!(db
        .fetch_all("SELECT * FROM downloader_settings")
        .await
        .is_err());
}

/// Without an on-demand Usenet client, a Usenet stream file goes to the first
/// built-in Usenet client by priority; without a built-in torrent client a
/// torrent stream file names none.
#[tokio::test]
async fn a_stream_file_without_an_on_demand_client_goes_to_the_first_usenet_client() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, through("0007_history_direct_mode"))
        .await
        .unwrap();
    for (id, priority) in [("second", 2), ("first", 1)] {
        insert_client(
            db,
            id,
            &client_body_0007("usenet", r#","on_demand":false"#)
                .replace(r#""priority":1"#, &format!(r#""priority":{priority}"#)),
        )
        .await;
    }
    exec(
        db,
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Films', 'movies', '/m', 1)",
    )
    .await;
    insert_stream_file(db, "fu", "usenet").await;
    insert_stream_file(db, "ft", "torrent").await;
    migrate_with(db, MIGRATIONS).await.unwrap();
    assert_eq!(stream_client(db, "fu").await.as_deref(), Some("first"));
    assert_eq!(stream_client(db, "ft").await, None);
}

/// `0010_remove_fast_start` takes the fast start and download ahead settings out
/// of the built-in Usenet clients and deletes the `fast-start` jobs with their
/// tasks and log lines. Every other key of a client, every other client and
/// every other job, task and log line stay as they were.
#[tokio::test]
async fn removing_fast_start_strips_its_settings_and_jobs_and_keeps_the_rest() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, through("0009_watch_party")).await.unwrap();
    let on_demand = serde_json::json!({
        "name": "News", "kind": "usenet", "host": "", "port": 0, "use_tls": false,
        "url_base": "", "username": "", "category": "kownip", "priority": 1,
        "enabled": true, "remove_completed": true, "remove_failed": true,
        "mode": "on_demand",
        "accounts": [{"id": "a1", "name": "News", "host": "news.example", "port": 563,
            "use_tls": true, "username": "u", "connections": 20, "idle_connections": 3,
            "priority": 0, "enabled": true}],
        "verify": "full", "repair": "off", "on_unhealthy": "nothing",
        "fast_start": {"fast_start": false, "fast_start_bytes": 7000000000_i64,
            "fast_start_head_bytes": 33554432, "fast_start_tail_bytes": 2097152,
            "fast_start_max_age_days": 0},
        "prefetch": {"prefetch_continue": true, "prefetch_next_episode": true,
            "prefetch_hover": false, "prefetch_title_open": true, "prefetch_connections": 4,
            "prefetch_hover_dwell_ms": 500, "prefetch_per_minute": 30},
        "tags": []
    });
    insert_client(db, "od", &on_demand.to_string()).await;
    let download = client_body_0007("usenet", r#","mode":"download","verify":"full""#);
    insert_client(db, "dl", &download).await;
    let sab = client_body_0007("sabnzbd", "");
    insert_client(db, "sab", &sab).await;
    for (job, kind) in [("j-fast", "fast-start"), ("j-scan", "scan")] {
        exec(
            db,
            &format!(
                "INSERT INTO jobs (id, kind, key, priority, state, created_at) \
                 VALUES ('{job}', '{kind}', '{kind}', 1, 'failed', 1)"
            ),
        )
        .await;
        exec(
            db,
            &format!(
                "INSERT INTO job_logs (job_id, seq, at, level, message) \
                 VALUES ('{job}', 1, 1, 'info', 'started')"
            ),
        )
        .await;
    }
    for (task, job, kind) in [
        ("t-fill", "'j-fast'", "fast_start.prefetch"),
        ("t-warm", "NULL", "fast_start.warm"),
        ("t-scan", "'j-scan'", "scan.walk"),
    ] {
        exec(
            db,
            &format!(
                "INSERT INTO tasks (id, job_id, kind, key, payload, priority, state, run_after, created_at) \
                 VALUES ('{task}', {job}, '{kind}', '{task}', '{{}}', 1, 'failed', 1, 1)"
            ),
        )
        .await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    let mut kept = on_demand.clone();
    let fields = kept.as_object_mut().unwrap();
    fields.remove("fast_start");
    fields.remove("prefetch");
    assert_eq!(body_of(db, "od").await, kept);
    let unchanged = |body: &str| serde_json::from_str::<serde_json::Value>(body).unwrap();
    assert_eq!(body_of(db, "dl").await, unchanged(&download));
    assert_eq!(body_of(db, "sab").await, unchanged(&sab));
    let ids = |query: &'static str| async move {
        let mut ids: Vec<String> = db
            .fetch_all(query)
            .await
            .unwrap()
            .iter()
            .map(|row| row.get::<String>("id").unwrap())
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(ids("SELECT id FROM jobs").await, ["j-scan"]);
    assert_eq!(ids("SELECT id FROM tasks").await, ["t-scan"]);
    assert_eq!(ids("SELECT job_id AS id FROM job_logs").await, ["j-scan"]);
}

/// `0011_release_info_url` adds the indexer page link to grabs and blocklist
/// entries. Every row stays as it was, with no link: it is not guessed from
/// the guid.
#[tokio::test]
async fn the_release_info_url_keeps_every_grab_and_blocklist_row() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, through("0010_remove_fast_start"))
        .await
        .unwrap();
    for statement in [
        "INSERT INTO grabs (id, client_name, client_item_id, protocol, indexer_id, release_title, \
         guid, state, created_at, updated_at, category) VALUES \
         ('g1', 'SAB', 'nzo1', 'usenet', 'ix', 'A.Film', 'https://indexer.example/details/1', \
         'imported', 1, 2, 'kownip'), \
         ('g2', 'qBit', 'abc', 'torrent', NULL, 'A.Show.S01', 'guid2', 'failed', 3, 4, NULL)",
        "INSERT INTO blocklist (id, release_title, info_hash, protocol, indexer_id, grab_id, \
         reason, created_at) VALUES \
         ('b1', 'A.Show.S01', 'abc', 'torrent', NULL, 'g2', 'the download failed', 5), \
         ('b2', 'Other', NULL, 'usenet', 'ix', NULL, 'added by hand', 6)",
    ] {
        exec(db, statement).await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    // Each row as `column=value` pairs, NULL as `-`.
    let rows = |query: &'static str, columns: &'static [&'static str]| async move {
        db.fetch_all(query)
            .await
            .unwrap()
            .iter()
            .map(|r| {
                columns
                    .iter()
                    .map(|c| {
                        let v: Option<String> = r.get(c).unwrap();
                        format!("{c}={}", v.as_deref().unwrap_or("-"))
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows(
            "SELECT id, guid, state, category, info_url FROM grabs ORDER BY id",
            &["id", "guid", "state", "category", "info_url"],
        )
        .await,
        [
            "id=g1 guid=https://indexer.example/details/1 state=imported category=kownip info_url=-",
            "id=g2 guid=guid2 state=failed category=- info_url=-",
        ]
    );
    assert_eq!(
        rows(
            "SELECT id, grab_id, reason, info_url FROM blocklist ORDER BY id",
            &["id", "grab_id", "reason", "info_url"],
        )
        .await,
        [
            "id=b1 grab_id=g2 reason=the download failed info_url=-",
            "id=b2 grab_id=- reason=added by hand info_url=-",
        ]
    );
}

/// `0012_client_path_mappings` puts each remote path mapping on every outside
/// client with its host (case and spaces at the ends do not count), in the old
/// list's order (`match_key`, then `id`), and drops the table. A client of
/// another host, a built-in client and a blackhole keep their bodies, and every
/// other key of a body stays.
#[tokio::test]
async fn path_mappings_move_onto_the_clients_of_their_host() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, through("0011_release_info_url"))
        .await
        .unwrap();
    let outside = |kind: &str, host: &str| {
        serde_json::json!({
            "name": format!("{kind} on {host}"), "kind": kind, "host": host, "port": 8080,
            "use_tls": false, "url_base": "", "username": "u", "category": "kownip",
            "priority": 1, "enabled": true, "remove_completed": true, "remove_failed": true,
            "watch_folder": "", "completed_folder": "", "seed_ratio": null,
            "seed_minutes": null, "on_import_failure": "wait", "redownload_failed": true,
            "tags": ["anime"]
        })
    };
    let sab = outside("sabnzbd", "nas.lan");
    let qbit = outside("qbittorrent", " NAS.lan ");
    let other = outside("nzbget", "box.lan");
    let mut hole = outside("usenet_blackhole", "nas.lan");
    hole["watch_folder"] = "/watch".into();
    hole["completed_folder"] = "/done".into();
    let builtin = serde_json::json!({
        "name": "Torrents", "kind": "torrent", "host": "", "port": 0, "use_tls": false,
        "url_base": "", "username": "", "category": "kownip", "priority": 1,
        "enabled": true, "remove_completed": true, "remove_failed": true,
        "mode": "download", "tags": []
    });
    for (id, body) in [
        ("sab", &sab),
        ("qbit", &qbit),
        ("other", &other),
        ("hole", &hole),
        ("builtin", &builtin),
    ] {
        insert_client(db, id, &body.to_string()).await;
    }
    // Ids against key order: the list follows `match_key`, not the id.
    for (id, key, host, remote, local) in [
        (
            "m1",
            "nas.lan\n/downloads/tv",
            "nas.lan",
            "/downloads/tv/",
            "/mnt/tv",
        ),
        (
            "m2",
            "nas.lan\n/downloads",
            "NAS.lan",
            "/downloads",
            "/mnt/dl",
        ),
        ("m3", "elsewhere\n/data", "elsewhere", "/data", "/mnt/data"),
    ] {
        exec(
            db,
            &format!(
                "INSERT INTO remote_path_mappings \
                 (id, match_key, host, remote_path, local_path, created_at, updated_at) \
                 VALUES ('{id}', '{key}', '{host}', '{remote}', '{local}', 1, 1)"
            ),
        )
        .await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    let nas = serde_json::json!([
        {"remote_path": "/downloads", "local_path": "/mnt/dl"},
        {"remote_path": "/downloads/tv/", "local_path": "/mnt/tv"},
    ]);
    for (id, before) in [("sab", &sab), ("qbit", &qbit)] {
        let mut want = before.clone();
        want["path_mappings"] = nas.clone();
        assert_eq!(body_of(db, id).await, want, "{id}");
    }
    for (id, before) in [("other", &other), ("hole", &hole), ("builtin", &builtin)] {
        assert_eq!(&body_of(db, id).await, before, "{id}");
    }
    assert!(
        !schema(db)
            .await
            .iter()
            .any(|t| t.contains("remote_path_mappings")),
        "remote_path_mappings is gone"
    );
}

/// `0014_release_delay` on a server that already downloads: the stored rows
/// stay, the default delay profile waits for nothing, and nothing is held.
#[tokio::test]
async fn the_release_delay_changes_nothing_on_a_server_in_use() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0014_release_delay")
        .expect("0014_release_delay is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    exec(
        db,
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Films', 'movies', '/m', 1)",
    )
    .await;
    exec(
        db,
        "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) VALUES ('mov', 'lib', 'Dune', 'dune', 1, 0)",
    )
    .await;
    insert_client(db, "sab", r#"{"name":"SAB"}"#).await;

    migrate_with(db, MIGRATIONS).await.unwrap();

    let row = db
        .query("SELECT title FROM movies WHERE id = 'mov'")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(row.get::<String>("title").unwrap(), "Dune");
    assert_eq!(body_of(db, "sab").await, serde_json::json!({"name": "SAB"}));
    let profiles = db
        .fetch_all(
            "SELECT id, enable_usenet, enable_torrent, preferred_protocol, usenet_delay, \
             torrent_delay, bypass_if_highest_quality, bypass_if_above_score, tags \
             FROM delay_profiles",
        )
        .await
        .unwrap();
    assert_eq!(profiles.len(), 1);
    let only = &profiles[0];
    assert_eq!(only.get::<String>("id").unwrap(), "default");
    assert!(only.get::<bool>("enable_usenet").unwrap());
    assert!(only.get::<bool>("enable_torrent").unwrap());
    assert_eq!(
        only.get::<Option<String>>("preferred_protocol").unwrap(),
        None
    );
    assert_eq!(only.get::<i64>("usenet_delay").unwrap(), 0);
    assert_eq!(only.get::<i64>("torrent_delay").unwrap(), 0);
    assert!(!only.get::<bool>("bypass_if_highest_quality").unwrap());
    assert!(!only.get::<bool>("bypass_if_above_score").unwrap());
    assert_eq!(only.get::<String>("tags").unwrap(), "[]");
    assert!(db
        .fetch_all("SELECT id FROM held_releases")
        .await
        .unwrap()
        .is_empty());
}

/// `0015_passkey_host` on a server with a passkey: the row stays as it was and
/// its host is unknown, so nothing is claimed about a passkey that may belong to
/// an older public URL.
#[tokio::test]
async fn a_passkey_from_before_its_host_was_stored_keeps_its_row_and_has_no_host() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0015_passkey_host")
        .expect("0015_passkey_host is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    exec(
        db,
        "INSERT INTO passkeys (id, user_id, name, credential_id, passkey, created_at, last_used_at) \
         VALUES ('p1', 'u1', 'Laptop', 'cred', '{}', 1, 2)",
    )
    .await;

    migrate_with(db, MIGRATIONS).await.unwrap();

    let row = db
        .query("SELECT name, credential_id, last_used_at, rp_id FROM passkeys WHERE id = 'p1'")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(row.get::<String>("name").unwrap(), "Laptop");
    assert_eq!(row.get::<String>("credential_id").unwrap(), "cred");
    assert_eq!(row.get::<Option<i64>>("last_used_at").unwrap(), Some(2));
    assert_eq!(row.get::<Option<String>>("rp_id").unwrap(), None);
}

/// `0016_rule_origin` on a server with its own rules: each format and profile
/// stays as it was, and none is said to come from a guide.
#[tokio::test]
async fn rules_from_before_their_origin_was_stored_keep_their_rows_and_have_none() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0016_rule_origin")
        .expect("0016_rule_origin is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for table in ["custom_formats", "quality_profiles"] {
        exec(
            db,
            &format!(
                "INSERT INTO {table} (id, name_key, body, created_at, updated_at) \
                 VALUES ('r1', 'web', '{{\"name\":\"WEB\"}}', 1, 2)"
            ),
        )
        .await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    for table in ["custom_formats", "quality_profiles"] {
        let rows = db
            .fetch_all(&format!(
                "SELECT id, name_key, body, origin, updated_at FROM {table}"
            ))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "{table}");
        assert_eq!(rows[0].get::<String>("name_key").unwrap(), "web");
        assert_eq!(rows[0].get::<String>("body").unwrap(), "{\"name\":\"WEB\"}");
        assert_eq!(rows[0].get::<i64>("updated_at").unwrap(), 2);
        assert_eq!(rows[0].get::<Option<String>>("origin").unwrap(), None);
    }
}

/// `0017_calendar_series` on a server with series: the rows stay, and every
/// calendar starts empty.
#[tokio::test]
async fn the_calendar_migration_keeps_the_series_and_episodes_it_indexes() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0017_calendar_series")
        .expect("0017_calendar_series is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Shows', 'shows', '/s', 1)",
        "INSERT INTO series (id, library_id, title, sort_title, added_at, updated_at) VALUES ('s1', 'lib', 'Show', 'show', 1, 1)",
        "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES ('se1', 's1', 1, 1, 1)",
        "INSERT INTO episodes (id, season_id, series_id, number, title, air_date, added_at, updated_at) VALUES ('e1', 'se1', 's1', 1, 'Dated', '2026-12-20', 1, 1)",
        "INSERT INTO episodes (id, season_id, series_id, number, title, added_at, updated_at) VALUES ('e2', 'se1', 's1', 2, 'Undated', 1, 1)",
    ] {
        exec(db, sql).await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    let episodes = db
        .fetch_all("SELECT title, air_date FROM episodes ORDER BY number")
        .await
        .unwrap();
    let dates: Vec<Option<String>> = episodes
        .iter()
        .map(|row| row.get("air_date").unwrap())
        .collect();
    assert_eq!(dates, [Some("2026-12-20".to_string()), None]);
    let calendar = db
        .fetch_all("SELECT user_id, series_id, added_at FROM calendar_series")
        .await
        .unwrap();
    assert!(calendar.is_empty());
}

/// `0019_continue_removals` on a server where people watch: the progress
/// stays, and nothing is off Continue watching.
#[tokio::test]
async fn the_continue_removals_migration_keeps_the_watch_progress() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0019_continue_removals")
        .expect("0019_continue_removals is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for sql in [
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u1', 'ann', 'Ann', 1, 1)",
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Films', 'movies', '/f', 1)",
        "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) VALUES ('m1', 'lib', 'Film', 'film', 1, 1)",
        "INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, duration_ms, watched, replay, updated_at) VALUES ('u1', 'movie', 'm1', 40, 100, TRUE, TRUE, 7)",
    ] {
        exec(db, sql).await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    let rows = db
        .fetch_all("SELECT position_ms, watched, replay, updated_at FROM watch_progress")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get::<i64>("position_ms").unwrap(), 40);
    assert!(rows[0].get::<bool>("watched").unwrap());
    assert!(rows[0].get::<bool>("replay").unwrap());
    assert_eq!(rows[0].get::<i64>("updated_at").unwrap(), 7);
    let removed = db
        .fetch_all("SELECT user_id FROM continue_removals")
        .await
        .unwrap();
    assert!(removed.is_empty());
}

/// `0021_watch_party_removed` on a server with a room: the room and who is in
/// it stay, and nobody counts as removed.
#[tokio::test]
async fn the_watch_party_removed_migration_keeps_the_rooms() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0021_watch_party_removed")
        .expect("0021_watch_party_removed is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for sql in [
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u1', 'ann', 'Ann', 1, 1)",
        "INSERT INTO watch_party_rooms (id, code, host_user_id, item_id, file_id, duration_ms, settings, \
         phase, position_ms, anchor_ms, rev, created_at, last_active_at) \
         VALUES ('r1', 'ABC', 'u1', NULL, NULL, 0, '{}', 'idle', 0, 1, 1, 1, 1)",
        "INSERT INTO watch_party_members (room_id, user_id, name, joined_at) VALUES ('r1', 'u1', 'Ann', 1)",
    ] {
        exec(db, sql).await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    for (table, rows) in [
        ("watch_party_rooms", 1),
        ("watch_party_members", 1),
        ("watch_party_removed", 0),
    ] {
        let found = db
            .fetch_all(&format!("SELECT * FROM {table}"))
            .await
            .unwrap();
        assert_eq!(found.len(), rows, "{table}");
    }
}

/// `0022_double_episodes` on a server with files: every row stays, and the
/// files of episodes are on the list the server reads at its start.
#[tokio::test]
async fn the_double_episodes_migration_keeps_the_files() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0022_double_episodes")
        .expect("0022_double_episodes is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Shows', 'shows', '/s', 1)",
        "INSERT INTO series (id, library_id, title, sort_title, added_at, updated_at) VALUES ('s1', 'lib', 'Show', 'show', 1, 1)",
        "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES ('se1', 's1', 1, 1, 1)",
        "INSERT INTO episodes (id, season_id, series_id, number, title, has_file, added_at, updated_at) VALUES ('e1', 'se1', 's1', 1, '', TRUE, 1, 1)",
        "INSERT INTO episodes (id, season_id, series_id, number, title, added_at, updated_at) VALUES ('e2', 'se1', 's1', 2, '', 1, 1)",
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) VALUES ('f1', 'episode', 'e1', 'lib', 'Show/S01E01E02.mkv', 1, 1, 'v', 1)",
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) VALUES ('f2', 'movie', 'm1', 'lib', 'Film.mkv', 1, 1, 'v', 1)",
    ] {
        exec(db, sql).await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    let ids = |sql: &'static str| async move {
        let rows = db.fetch_all(sql).await.unwrap();
        let ids = rows.iter().map(|row| row.get::<String>("id").unwrap());
        ids.collect::<Vec<_>>()
    };
    assert_eq!(
        ids("SELECT id FROM video_files ORDER BY id").await,
        ["f1", "f2"]
    );
    assert_eq!(
        ids("SELECT id FROM owned_files ORDER BY id").await,
        ["f1", "f2"]
    );
    assert_eq!(ids("SELECT id FROM episodes WHERE has_file").await, ["e1"]);
    assert_eq!(
        ids("SELECT file_id AS id FROM video_file_episodes_unread").await,
        ["f1"]
    );
}

/// `0025_home_shown_rows` keeps what each person sees on Home: a row that was
/// off stays off, an order that was in use stays, and one that was not in use
/// does not come back. Nothing else of the preferences changes.
#[tokio::test]
async fn the_home_rows_migration_keeps_what_each_person_sees() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    migrate_with(db, through("0024_discover_topics"))
        .await
        .unwrap();
    let order = serde_json::json!(["library:l1", "row:continue"]);
    let cases = [
        (
            "custom",
            "home",
            serde_json::json!({"version": 1, "heroBanner": false, "continueWatching": false, "rowOrder": "custom", "customOrder": order}),
            serde_json::json!({"version": 1, "heroBanner": false, "customOrder": order, "shownRows": {"row:continue": false}}),
        ),
        (
            "left-order",
            "home",
            serde_json::json!({"version": 1, "rowOrder": "default", "customOrder": order}),
            serde_json::json!({"version": 1}),
        ),
        (
            "no-choice-of-order",
            "home",
            serde_json::json!({"version": 1, "continueWatching": false, "customOrder": order}),
            serde_json::json!({"version": 1, "shownRows": {"row:continue": false}}),
        ),
        (
            "continue-on",
            "home",
            serde_json::json!({"version": 1, "continueWatching": true, "rowOrder": "custom", "customOrder": order}),
            serde_json::json!({"version": 1, "customOrder": order}),
        ),
        (
            "banner-only",
            "home",
            serde_json::json!({"version": 1, "heroBanner": true}),
            serde_json::json!({"version": 1, "heroBanner": true}),
        ),
        (
            "other-key",
            "badges",
            serde_json::json!({"version": 1, "continueWatching": false, "rowOrder": "default", "customOrder": []}),
            serde_json::json!({"version": 1, "continueWatching": false, "rowOrder": "default", "customOrder": []}),
        ),
    ];
    for (user, key, before, _) in &cases {
        exec(
            db,
            &format!(
                "INSERT INTO user_preferences (user_id, key, value, updated_at) \
                 VALUES ('{user}', '{key}', '{before}', 7)"
            ),
        )
        .await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    for (user, key, _, after) in &cases {
        let row = db
            .query("SELECT value, updated_at FROM user_preferences WHERE user_id = ? AND key = ?")
            .bind(user.to_string())
            .bind(key.to_string())
            .fetch_one(db)
            .await
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&row.get::<String>("value").unwrap()).unwrap();
        assert_eq!(&value, after, "{user}");
        assert_eq!(row.get::<i64>("updated_at").unwrap(), 7, "{user}");
    }
}

/// `0029_history_tmdb_id` gives each history row the TMDB id of its film or
/// series, from the library row or from its metadata, and keeps a row whose
/// title is gone.
#[tokio::test]
async fn the_history_gets_the_tmdb_id_of_what_was_played() {
    let test = dbtest::open_empty_db().await;
    let db = test.db();
    let at = MIGRATIONS
        .iter()
        .position(|(version, _)| *version == "0029_history_tmdb_id")
        .expect("0029_history_tmdb_id is registered");
    migrate_with(db, &MIGRATIONS[..at]).await.unwrap();
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at, updated_at) VALUES ('l', 'L', 'movies', '/l', 1, 1)",
        "INSERT INTO titles_metadata (id, kind, provider, provider_id, title, fetched_at) \
         VALUES ('t1', 'movie', 'tmdb', '11', 'A', 1)",
        "INSERT INTO movies (id, library_id, title, sort_title, metadata_id, added_at, updated_at) \
         VALUES ('m1', 'l', 'A', 'a', 't1', 1, 1)",
        "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) \
         VALUES ('series', 's1', 'tmdb', '22'), ('movie', 's1', 'tmdb', '99')",
    ] {
        exec(db, sql).await;
    }
    for (id, kind, owner, series) in [
        ("h1", "movie", "m1", "NULL"),
        ("h2", "episode", "e1", "'s1'"),
        ("h3", "movie", "gone", "NULL"),
    ] {
        exec(
            db,
            &format!(
                "INSERT INTO playback_history (session_id, user_id, owner_kind, owner_id, \
                 series_id, library_id, file_id, client_name, mode, transcode_reason, video_codec, \
                 video_width, video_height, duration_ms, started_at, last_seen_at, \
                 start_position_ms, end_position_ms, watch_ms, bytes) VALUES ('{id}', 'u', \
                 '{kind}', '{owner}', {series}, 'l', 'f', '', 'direct', '', '', 0, 0, 0, 1, 1, 0, \
                 0, 0, 0)"
            ),
        )
        .await;
    }

    migrate_with(db, MIGRATIONS).await.unwrap();

    let rows = db
        .query("SELECT tmdb_id FROM playback_history ORDER BY session_id")
        .fetch_all(db)
        .await
        .unwrap();
    let ids: Vec<Option<String>> = rows.iter().map(|r| r.get("tmdb_id").unwrap()).collect();
    assert_eq!(ids, [Some("11".to_string()), Some("22".to_string()), None]);
}
