//! Ports of `internal/platform/db/db_test.go` and `rebind_test.go`, plus the
//! evidence tests for the `sqlx::Any` decision (handoff O2).

use super::dbtest;
use super::{open, Db};

async fn exec(db: &Db, query: &str) -> Result<(), super::Error> {
    db.execute(query).await.map(|_| ())
}

/// The O2 evidence: every column type moss uses round-trips on both databases,
/// with bound parameters in and typed values out.
#[tokio::test]
async fn reads_and_writes_every_column_type() {
    let test = dbtest::open_test_db().await;
    let db = test.db();

    db.query("INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES (?, ?, 'movies', '/m', ?)")
        .bind("lib")
        .bind("Films")
        .bind(1i64)
        .execute(db)
        .await
        .unwrap();

    // TEXT, BIGINT, INTEGER, BOOLEAN, NULL and JSON stored as TEXT.
    db.query(
        "INSERT INTO movies (id, library_id, title, sort_title, year, runtime_s, adult, overview, genres, added_at, updated_at) \
         VALUES (?, ?, ?, 'dune', ?, NULL, ?, NULL, ?, ?, ?)",
    )
    .bind("mov")
    .bind("lib")
    .bind("Dune")
    .bind(2021i64)
    .bind(true)
    .bind(r#"["science fiction"]"#)
    .bind(1_700_000_000_000i64)
    .bind(1_700_000_000_000i64)
    .execute(db)
    .await
    .unwrap();

    let row = db
        .query("SELECT title, year, runtime_s, adult, overview, genres, added_at FROM movies WHERE id = 'mov'")
        .fetch_one(db)
        .await
        .unwrap();
    assert_eq!(row.get::<String>("title").unwrap(), "Dune");
    assert_eq!(row.get::<i64>("year").unwrap(), 2021);
    assert_eq!(row.get::<Option<i64>>("runtime_s").unwrap(), None);
    assert!(row.get::<bool>("adult").unwrap());
    assert_eq!(row.get::<Option<String>>("overview").unwrap(), None);
    assert_eq!(
        row.get::<String>("genres").unwrap(),
        r#"["science fiction"]"#
    );
    assert_eq!(row.get::<i64>("added_at").unwrap(), 1_700_000_000_000);

    // A NULL written as a bound parameter.
    db.query("UPDATE movies SET overview = ? WHERE id = ?")
        .bind(Option::<String>::None)
        .bind("mov")
        .execute(db)
        .await
        .unwrap();
    let overview = db
        .query("SELECT overview FROM movies WHERE id = 'mov'")
        .fetch_one(db)
        .await
        .unwrap()
        .get::<Option<String>>("overview")
        .unwrap();
    assert_eq!(overview, None);

    // A second boolean column and an INTEGER through the tracks table.
    exec(
        db,
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, added_at) \
         VALUES ('vf', 'movie', 'mov', 'lib', 'Dune.mkv', 1, 1, 'v1', 1)",
    )
    .await
    .unwrap();
    db.query(
        "INSERT INTO tracks (id, video_file_id, type, number, is_default, is_forced, channels) VALUES (?, ?, 'audio', 1, ?, ?, ?)",
    )
    .bind("t1")
    .bind("vf")
    .bind(true)
    .bind(false)
    .bind(6i64)
    .execute(db)
    .await
    .unwrap();
    let track = db
        .query("SELECT is_default, is_forced, channels, codec FROM tracks WHERE id = 't1'")
        .fetch_one(db)
        .await
        .unwrap();
    assert!(track.get::<bool>("is_default").unwrap());
    assert!(!track.get::<bool>("is_forced").unwrap());
    assert_eq!(track.get::<i64>("channels").unwrap(), 6);
    assert_eq!(track.get::<Option<String>>("codec").unwrap(), None);
}

#[tokio::test]
async fn refuses_a_schema_with_unknown_migrations() {
    let db = open("sqlite", ":memory:").await.unwrap();
    db.migrate().await.unwrap();
    db.query(
        "INSERT INTO schema_migrations (version, applied_at, checksum) \
         VALUES (?, CURRENT_TIMESTAMP, '')",
    )
    .bind("9999_from_the_future")
    .execute(&db)
    .await
    .unwrap();

    let err = db.migrate().await.unwrap_err().to_string();
    assert!(err.contains("9999_from_the_future"), "{err}");
    assert!(err.contains("different kownip build"), "{err}");
    let err = super::plan(&db).await.unwrap_err().to_string();
    assert!(err.contains("9999_from_the_future"), "{err}");
}

/// Replaces `schema_migrations` with the shape older builds made (no
/// `checksum` column), holding `rows`, and checks that `migrate` and `plan`
/// refuse the database as another build's.
async fn assert_refuses_an_old_shape(db: &Db, rows: &[&str]) {
    exec(db, "DROP TABLE IF EXISTS schema_migrations")
        .await
        .unwrap();
    exec(
        db,
        "CREATE TABLE schema_migrations (version TEXT PRIMARY KEY, applied_at TEXT NOT NULL)",
    )
    .await
    .unwrap();
    for version in rows {
        db.query(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (?, CURRENT_TIMESTAMP)",
        )
        .bind(*version)
        .execute(db)
        .await
        .unwrap();
    }
    for err in [
        db.migrate().await.unwrap_err().to_string(),
        super::plan(db).await.unwrap_err().to_string(),
    ] {
        assert!(err.contains("different kownip build"), "{rows:?}: {err}");
        assert!(err.contains("./dev reset"), "{rows:?}: {err}");
        for version in rows {
            assert!(err.contains(version), "{rows:?}: {err}");
        }
        if rows.is_empty() {
            assert!(
                err.contains("schema_migrations has no checksum column"),
                "{err}"
            );
        }
    }
}

/// A database from before the baseline (its `schema_migrations` records
/// `0001_init` and has no checksum column) is refused with the reset
/// message, and so is an empty table of that shape, rather than failing on
/// the missing column.
#[tokio::test]
async fn refuses_a_database_from_before_the_checksum_column() {
    for rows in [&["0001_init"][..], &[][..]] {
        let db = open("sqlite", ":memory:").await.unwrap();
        assert_refuses_an_old_shape(&db, rows).await;

        // On Postgres when the suite runs against it.
        if !std::env::var(dbtest::ENV_POSTGRES_DSN)
            .unwrap_or_default()
            .is_empty()
        {
            let db = dbtest::open_test_db().await;
            assert_refuses_an_old_shape(&db, rows).await;
        }
    }
}

/// `optimize` gives SQLite's planner statistics (nothing else analyses), and
/// the lookups that had no index have one.
#[tokio::test]
async fn optimize_writes_planner_statistics() {
    let test = dbtest::open_test_db().await;
    let db = test.db();
    if db.is_postgres() {
        db.optimize().await.unwrap();
        return;
    }
    exec(
        db,
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'Films', 'movies', '/m', 1)",
    )
    .await
    .unwrap();
    for i in 0..20 {
        db.query(
            "INSERT INTO movies (id, library_id, title, sort_title, added_at, updated_at) VALUES (?, 'lib', 'T', 't', ?, 0)",
        )
        .bind(format!("m{i}"))
        .bind(i64::from(i))
        .execute(db)
        .await
        .unwrap();
    }
    db.optimize().await.unwrap();
    let stats = db
        .fetch_all("SELECT 1 FROM sqlite_stat1 WHERE tbl = 'movies'")
        .await
        .unwrap();
    assert!(!stats.is_empty(), "no statistics for movies");

    for (query, index) in [
        (
            "SELECT data FROM title_history WHERE grab_id = 'g' AND event = 'imported'",
            "title_history_grab",
        ),
        (
            "SELECT id FROM seasons WHERE metadata_id = 'm'",
            "seasons_metadata",
        ),
    ] {
        let plan = db
            .fetch_all(&format!("EXPLAIN QUERY PLAN {query}"))
            .await
            .unwrap();
        let detail: String = plan[0].get("detail").unwrap();
        assert!(detail.contains(index), "{query}: {detail}");
    }
}

/// Test databases that are made and dropped at the same time all open, on a
/// default Postgres server too. Each one is a schema that its migration and
/// its `DROP SCHEMA` lock object by object, from one lock table the whole
/// server shares; unbounded, they filled it and a test failed at random with
/// "out of shared memory" (a property test reported that as a counterexample,
/// U13). The second wave opens while the first one's schemas are dropped.
#[tokio::test(flavor = "multi_thread")]
async fn test_databases_made_and_dropped_together_all_open() {
    const AT_ONCE: usize = 12;
    let mut previous = Vec::new();
    for _wave in 0..2 {
        let mut opening = tokio::task::JoinSet::new();
        for _ in 0..AT_ONCE {
            opening.spawn(dbtest::open_test_db());
        }
        drop(std::mem::take(&mut previous));
        while let Some(test) = opening.join_next().await {
            let test = test.expect("a test database opens");
            exec(test.db(), "SELECT 1 FROM libraries").await.unwrap();
            previous.push(test);
        }
    }
}

#[test]
fn rebind_keeps_the_text_of_the_query() {
    let query = "SELECT 'amélie 日本' WHERE a = ? AND b = ?";
    assert_eq!(super::rebind(false, query), query);
    assert_eq!(
        super::rebind(true, query),
        "SELECT 'amélie 日本' WHERE a = $1 AND b = $2"
    );
}
