use std::collections::HashMap;

use super::chapters::{self, kind_of};
use super::eval::{self, Harness};
use super::introdb::{self, Index};
use super::plex::{self, Item, ItemKind, Marker, MossFile, PathMap};
use super::{store, Candidate, Kind, Segment, Source};
use moss_platform::db::dbtest::open_test_db;

pub(super) const DUR: i64 = 2_700_000;

fn cand(source: Source, kind: Kind, start: i64, end: Option<i64>, conf: f64) -> Candidate {
    Candidate::new(source, kind, start, end, conf)
}

fn of_kind(segs: &[Segment], kind: Kind) -> Vec<&Segment> {
    segs.iter().filter(|s| s.kind == kind).collect()
}

// ---- resolver order ----

// ---- file check ----

// ---- chapters ----

#[test]
fn the_chapter_list_is_what_a_player_shows() {
    let list = |duration_ms: i64| {
        let chapters = serde_json::json!([
            { "edition": 1, "start_ms": 60_000, "title": "Part A" },
            { "edition": 1, "start_ms": 0, "end_ms": 50_000, "title": "Opening" },
            { "edition": 1, "start_ms": 30_000, "title": "Secret", "hidden": true },
            { "edition": 1, "start_ms": 90_000, "end_ms": 90_000 },
            { "edition": 2, "start_ms": 10_000, "title": "The other cut" },
            { "edition": 1, "start_ms": 100_000, "title": "After the end" },
        ]);
        let info = serde_json::json!({
            "duration_ms": duration_ms, "extra": { "chapters": chapters },
        });
        let found = chapters::list(&info.to_string()).into_iter();
        found
            .map(|c| (c.start_ms, c.end_ms, c.title))
            .collect::<Vec<_>>()
    };
    let opening = (0, Some(50_000), "Opening".to_string());
    let part = (60_000, Some(90_000), "Part A".to_string());
    assert_eq!(
        list(100_000),
        [opening, part, (90_000, None, String::new())]
    );
    // Without a duration every start is possible.
    assert_eq!(list(0).len(), 4);
    for none in ["", "null", "{}", r#"{"extra":{"chapters":[]}}"#] {
        assert!(chapters::list(none).is_empty(), "{none}");
    }
}

#[test]
fn chapter_names_map_to_kinds() {
    let cases: &[(&str, Option<Kind>)] = &[
        ("Intro", Some(Kind::Intro)),
        ("Opening Credits", Some(Kind::Intro)),
        ("OP", Some(Kind::Intro)),
        ("OP2", Some(Kind::Intro)),
        ("Opening 1", Some(Kind::Intro)),
        ("Chapter 2: Opening", Some(Kind::Intro)),
        ("Previously on Breaking Bad", Some(Kind::Recap)),
        ("Recap", Some(Kind::Recap)),
        ("End Credits", Some(Kind::Credits)),
        ("ED", Some(Kind::Credits)),
        ("Ending", Some(Kind::Credits)),
        ("Post-Credits Scene", Some(Kind::PostCredits)),
        ("Next Episode Preview", Some(Kind::Preview)),
        ("Preview", Some(Kind::Preview)),
        ("Chapter 3", None),
        ("Opening Night", None),
        ("Editorial", None),
        ("00:07:18.438", None),
        ("", None),
    ];
    for (title, want) in cases {
        assert_eq!(kind_of(title), *want, "{title:?}");
    }
}

// ---- IntroDB export ----

const EXPORT: &str =
    "imdb_id,is_movie,season,episode,segment,start_ms,end_ms,confidence,submission_count,updated_at
tt0944947,f,1,1,outro,3631500,3699500,1.000,2,2026-09-24T12:12:20Z
tt0944947,f,1,1,intro,436000,536000,0.900,3,2026-09-24T12:12:20Z
tt0944947,f,1,2,post-credits,3500000,,0.500,1,2026-09-24T12:12:20Z
tt0020821,t,0,0,outro,4341718,4348576,1.000,1,2026-09-24T12:12:20Z
tt0944947,f,1,3,something_new,1,2,1.000,1,2026-09-24T12:12:20Z
";

// ---- Plex database ----

fn plex_fixture() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        r#"
CREATE TABLE metadata_items (id INTEGER PRIMARY KEY, parent_id INTEGER, metadata_type INTEGER, "index" INTEGER);
CREATE TABLE tags (id INTEGER PRIMARY KEY, tag TEXT, tag_type INTEGER);
CREATE TABLE taggings (id INTEGER PRIMARY KEY, metadata_item_id INTEGER, tag_id INTEGER, text TEXT,
  time_offset INTEGER, end_time_offset INTEGER, extra_data TEXT);
CREATE TABLE media_items (id INTEGER PRIMARY KEY, metadata_item_id INTEGER, duration INTEGER, deleted_at INTEGER);
CREATE TABLE media_parts (id INTEGER PRIMARY KEY, media_item_id INTEGER, file TEXT, size INTEGER,
  duration INTEGER, deleted_at INTEGER);

INSERT INTO metadata_items VALUES (1, NULL, 2, 1), (2, 1, 3, 1),
  (3, 2, 4, 1), (4, 2, 4, 2), (5, 2, 4, 3), (6, 2, 4, 4), (7, 2, 4, 5), (8, 2, 4, 6),
  (10, NULL, 1, NULL);
INSERT INTO tags VALUES (100, 'imdb://tt0944947', 314), (101, '', 12), (102, 'imdb://tt0133093', 314);
INSERT INTO taggings (metadata_item_id, tag_id, text, time_offset, end_time_offset, extra_data) VALUES
  (1, 100, NULL, NULL, NULL, NULL),
  (1, 100, NULL, NULL, NULL, NULL),
  (10, 102, NULL, NULL, NULL, NULL),
  (3, 101, 'intro', 10000, 70000, '{"pv:version":"5"}'),
  (3, 101, 'intro', 10000, 70000, '{"pv:version":"5"}'),
  (3, 101, 'credits', 2500000, 2550000, '{"pv:version":"4"}'),
  (3, 101, 'credits', 2600000, 2640000, '{"pv:final":"1","pv:version":"4"}'),
  (4, 101, 'intro', 5000, 60000, NULL),
  (5, 101, 'credits', 1000, 2000, 'pv%3Afinal=1&pv%3Aversion=4'),
  (6, 101, 'intro', 1, 2, NULL),
  (7, 101, 'intro', 3000, 33000, NULL),
  (8, 101, 'intro', 3000, 33000, NULL),
  (10, 101, 'credits', 6000000, 6300000, '{"pv:final":"1"}');
INSERT INTO media_items VALUES (1, 3, 2700000, NULL), (2, 4, 2700000, NULL), (3, 5, 2700000, NULL),
  (4, 6, 2700000, NULL), (5, 7, 2700000, NULL), (6, 8, 2700000, NULL), (7, 10, 6400000, NULL);
INSERT INTO media_parts (media_item_id, file, size, duration, deleted_at) VALUES
  (1, '/data/tv/Show/S01E01.mkv', 1000, 2700000, NULL),
  (1, '/data/tv/Show/old.mkv', 1000, 2700000, 12345),
  (2, '/data/tv/Show/S01E02.mkv', 2000, 2700000, NULL),
  (3, '', 3000, 2700000, NULL),
  (4, '/data/tv/Show/S01E04.mkv', 4000, 2700000, NULL),
  (5, '/data/tv/Show/Cafe' || char(769) || '.mkv', 5000, NULL, NULL),
  (6, '/data/tv/Show/missing.mkv', 6000, 2700000, NULL),
  (7, '/data/tv/Show/S01E04.mkv', 4000, 6400000, NULL);
"#,
    )
    .unwrap();
    conn
}

#[test]
fn plex_importer_matches_by_path_size_and_duration() {
    let items = plex::read_conn(&plex_fixture()).unwrap();
    let moss = |id: &str, path: &str, size: i64, dur: i64| MossFile {
        file_id: id.into(),
        path: path.into(),
        size,
        duration_ms: Some(dur),
    };
    let files = vec![
        moss("f1", "/mnt/media/tv/Show/S01E01.mkv", 1000, 2_700_400),
        moss("f2", "/mnt/media/tv/Show/S01E02.mkv", 2001, 2_700_000),
        moss("f4", "/mnt/media/tv/Show/S01E04.mkv", 4000, 2_700_000),
        moss("f5", "/mnt/media/tv/Show/Caf\u{e9}.mkv", 5000, 2_700_000),
    ];
    let maps = vec![PathMap::parse("/data/tv=/mnt/media/tv").unwrap()];
    let (found, stats) = plex::match_files(&items, &files, &maps);
    assert_eq!(
        stats,
        plex::Stats {
            parts: 7,
            empty_path: 1,
            duplicate_path: 2,
            unmatched: 1,
            matched: 2,
            stale: 1,
        }
    );
    let f1 = found.iter().find(|f| f.file_id == "f1").unwrap();
    assert_eq!(f1.candidates.len(), 3);
    assert!(f1.candidates.iter().all(
        |c| c.source == Source::Plex && (c.confidence - plex::MATCHED_CONFIDENCE).abs() < 1e-9
    ));
    assert!(f1.candidates[2].is_final);
    let f2 = found.iter().find(|f| f.file_id == "f2").unwrap();
    assert!((f2.candidates[0].confidence - plex::STALE_CONFIDENCE).abs() < 1e-9);
    assert!(
        found.iter().any(|f| f.file_id == "f5"),
        "NFD path matches NFC"
    );
    assert!(
        !found.iter().any(|f| f.file_id == "f4"),
        "a path two items claim is skipped"
    );
}

// ---- harness ----

fn item(id: i64, imdb: &[&str], ep: i64, markers: Vec<Marker>) -> Item {
    Item {
        id,
        kind: ItemKind::Episode,
        imdb_ids: imdb.iter().map(|s| s.to_string()).collect(),
        season: Some(1),
        episode: Some(ep),
        markers,
        parts: Vec::new(),
    }
}

fn marker(kind: Kind, start: i64, end: i64, is_final: bool) -> Marker {
    Marker {
        kind,
        start_ms: start,
        end_ms: Some(end),
        is_final,
    }
}

fn harness() -> Harness {
    let items = vec![
        item(
            1,
            &["tt1"],
            1,
            vec![
                marker(Kind::Intro, 10_000, 70_000, false),
                marker(Kind::Credits, 2_500_000, 2_550_000, false),
                marker(Kind::Credits, 2_600_000, 2_640_000, true),
            ],
        ),
        item(2, &["tt1"], 2, vec![]),
        item(3, &["tt1"], 3, vec![marker(Kind::Intro, 0, 30_000, false)]),
        item(4, &[], 4, vec![marker(Kind::Intro, 0, 30_000, false)]),
        Item {
            kind: ItemKind::Movie,
            ..item(5, &["tt9"], 0, vec![marker(Kind::Credits, 1, 2, true)])
        },
    ];
    let csv = "imdb_id,is_movie,season,episode,segment,start_ms,end_ms,confidence,submission_count,updated_at
tt1,f,1,1,intro,12000,71000,1,1,x
tt1,f,1,1,outro,2640000,2700000,1,1,x
tt1,f,1,2,intro,5000,50000,1,1,x
";
    Harness::new(&items, &Index::new(introdb::parse_csv(csv).unwrap()))
}

#[test]
fn harness_coverage_pairs_and_gold() {
    let h = harness();
    assert_eq!(h.episodes, 3);
    let intro = &h.coverage[&Kind::Intro];
    assert_eq!((intro.plex, intro.introdb, intro.either), (2, 2, 3));
    let credits = &h.coverage[&Kind::Credits];
    assert_eq!((credits.plex, credits.introdb, credits.either), (1, 1, 1));
    assert_eq!(h.pairs.len(), 2, "intro, and the final credits block only");
    let key = ("tt1".to_string(), 1, 1);
    assert_eq!(
        h.gold.get(&(key.clone(), Kind::Intro)),
        Some(&(11_000, Some(70_500)))
    );
    assert!(
        !h.gold.contains_key(&(key, Kind::Credits)),
        "40 s apart is not gold"
    );
    let (start, _) = h.agreement(Kind::Intro);
    let start = start.unwrap();
    assert_eq!(start.n, 1);
    assert!((start.median_s - 2.0).abs() < 1e-9);
    assert!((start.within_2s - 1.0).abs() < 1e-9);

    let report = eval::report(&h);
    assert!(
        report.contains("| Episodes with an intro | 2 (66.7%) | 2 (66.7%) | 3 (100.0%) |"),
        "{report}"
    );
}

#[test]
fn harness_scores_a_source() {
    let h = harness();
    let k = |e: i64| ("tt1".to_string(), 1, e);
    let cands = vec![
        (
            k(1),
            cand(Source::Fingerprint, Kind::Intro, 11_500, Some(70_000), 1.0),
        ),
        (
            k(3),
            cand(Source::Fingerprint, Kind::Intro, 0, Some(30_000), 1.0),
        ),
        (
            k(2),
            cand(Source::Fingerprint, Kind::Credits, 1_000, Some(2_000), 1.0),
        ),
    ];
    let scores = h.score(&cands);
    let intro = &scores[&Kind::Intro];
    assert_eq!((intro.gold, intro.missed, intro.unknown), (1, 0, 0));
    assert!((intro.start.as_ref().unwrap().within_2s - 1.0).abs() < 1e-9);
    let credits = &scores[&Kind::Credits];
    assert_eq!((credits.gold, credits.missed, credits.unknown), (0, 0, 1));

    let d = eval::disagreements(&h, &[("native".into(), cands)], 10);
    assert!(d.starts_with("Disagreements over 5 s: 1 "), "{d}");
    assert!(
        d.contains("| tt1 S01E01 | Credits | 2600.0-2640.0 s | 2640.0-2700.0 s | - |"),
        "{d}"
    );
}

#[test]
fn score_skips_gold_from_another_release() {
    let mut first = item(
        1,
        &["tt1"],
        1,
        vec![marker(Kind::Intro, 10_000, 70_000, false)],
    );
    first.parts = vec![plex::Part {
        path: "/a.mkv".into(),
        size: 1,
        duration_ms: Some(1_300_000),
    }];
    let csv = "imdb_id,is_movie,season,episode,segment,start_ms,end_ms,confidence,submission_count,updated_at
tt1,f,1,1,intro,11000,71000,1,1,x
";
    let h = Harness::new(&[first], &Index::new(introdb::parse_csv(csv).unwrap()));
    let k = ("tt1".to_string(), 1, 1);
    let cands = vec![(
        k.clone(),
        cand(Source::Fingerprint, Kind::Intro, 75_000, Some(130_000), 1.0),
    )];
    let text =
        eval::candidates_csv_with_durations(&cands, &HashMap::from([(k.clone(), 1_365_000)]));
    let durations = eval::parse_durations(&text);
    assert_eq!(durations.get(&k), Some(&1_365_000));
    assert_eq!(
        eval::parse_candidates_csv(&text, Source::Fingerprint).unwrap(),
        cands
    );
    let other = &h.score_files(&cands, &durations)[&Kind::Intro];
    assert_eq!((other.gold, other.other_release), (0, 1));
    let same = &h.score_files(&cands, &HashMap::from([(k, 1_301_000)]))[&Kind::Intro];
    assert_eq!((same.gold, same.other_release), (1, 0));
}

// ---- store ----

pub(super) async fn seed(db: &moss_platform::db::Db, media_info: &str) {
    for sql in [
        "INSERT INTO libraries (id, name, kind, root_path, created_at) VALUES ('lib', 'TV', 'shows', '/media/tv', 0)",
        "INSERT INTO series (id, library_id, title, sort_title, added_at, updated_at) VALUES ('ser', 'lib', 'Show', 'show', 0, 0)",
        "INSERT INTO seasons (id, series_id, number, added_at, updated_at) VALUES ('sea', 'ser', 1, 0, 0)",
        "INSERT INTO episodes (id, season_id, series_id, number, title, added_at, updated_at) VALUES ('ep', 'sea', 'ser', 1, 'One', 0, 0)",
        "INSERT INTO external_ids (owner_kind, owner_id, provider, external_id) VALUES ('series', 'ser', 'imdb', 'tt0944947')",
    ] {
        db.execute(sql).await.unwrap();
    }
    db.query(
        "INSERT INTO video_files (id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, \
         duration_ms, added_at) VALUES ('f1', 'episode', 'ep', 'lib', 'Show/S01E01.mkv', 1000, 0, 'v1', ?, 0)",
    )
    .bind(DUR)
    .execute(db)
    .await
    .unwrap();
    db.query("INSERT INTO video_file_media (file_id, media_info) VALUES ('f1', ?)")
        .bind(media_info)
        .execute(db)
        .await
        .unwrap();
}

#[tokio::test]
async fn store_imports_resolves_and_drops_stale_rows() {
    let db = open_test_db().await;
    let info = serde_json::json!({ "extra": { "chapters": [
        { "start_ms": 0, "end_ms": 60_000, "title": "Intro" },
        { "start_ms": 60_000, "title": "Part A" }
    ]}})
    .to_string();
    seed(&db, &info).await;

    assert_eq!(store::import_chapters(&db).await.unwrap(), 1);
    let index = Index::new(introdb::parse_csv(EXPORT).unwrap());
    assert_eq!(store::import_introdb(&db, &index).await.unwrap(), 1);

    let files = store::episode_files(&db).await.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].file.path, "/media/tv/Show/S01E01.mkv");
    assert_eq!(files[0].key, ("tt0944947".to_string(), 1, 1));

    let segs = store::resolve_file(&db, "f1").await.unwrap();
    let intro = of_kind(&segs, Kind::Intro);
    assert_eq!(intro.len(), 1);
    assert_eq!(
        intro[0].source,
        Source::Chapter,
        "chapter beats a community intro"
    );
    // IntroDB's outro (3631.5 s) is past this 2700 s file: rejected.
    assert!(of_kind(&segs, Kind::Credits).is_empty());
    assert_eq!(store::segments(&db, "f1").await.unwrap().len(), segs.len());

    let exported = store::export_episode_candidates(&db, Source::Introdb)
        .await
        .unwrap();
    assert_eq!(exported.len(), 2);

    // A locked row of the current key survives a re-resolve.
    db.query(
        "INSERT INTO media_segments (id, file_id, content_key, kind, start_ms, end_ms, is_final, source, \
         confidence, locked, updated_at) VALUES ('m1', 'f1', ?, 'recap', 0, 5000, ?, 'manual', 1, ?, 0)",
    )
    .bind(super::content_key(1000, DUR))
    .bind(false)
    .bind(true)
    .execute(&db)
    .await
    .unwrap();
    let segs = store::resolve_file(&db, "f1").await.unwrap();
    assert!(segs.iter().any(|s| s.kind == Kind::Recap && s.locked));
    assert_eq!(store::segments(&db, "f1").await.unwrap().len(), segs.len());

    // A new file at the same path (other size) makes every row stale.
    db.execute("UPDATE video_files SET size = 2000 WHERE id = 'f1'")
        .await
        .unwrap();
    assert!(store::resolve_file(&db, "f1").await.unwrap().is_empty());
    assert!(store::segments(&db, "f1").await.unwrap().is_empty());
    assert!(store::export_episode_candidates(&db, Source::Introdb)
        .await
        .unwrap()
        .is_empty());
}
