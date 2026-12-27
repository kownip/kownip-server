//! One file with more than one episode counts for each of them.

use crate::read_double_episodes;
use crate::testing::*;
use moss_catalog::{Error, VideoFile, OWNER_EPISODE};
use moss_platform::timestamp::{Duration, HOUR};

const DOUBLE: &str = "Show (2020)/Season 01/Show - S01E01E02.mkv";

/// The episodes of the show: number, has a file, the paths of its files.
async fn episodes(f: &Fixture) -> Vec<(i64, bool, Vec<String>)> {
    let show = f.store.find_series(&f.lib.id, "Show", 2020).await.unwrap();
    let season = f.store.find_season(&show.id, 1).await.unwrap();
    let mut out = Vec::new();
    for e in f.store.list_episodes(&season.id).await.unwrap() {
        let files = f.store.list_episode_files(&e.id).await.unwrap();
        assert!(files.iter().all(|file| file.owner_id == e.id));
        assert_eq!(
            f.store.has_live_file(OWNER_EPISODE, &e.id).await.unwrap(),
            e.has_file
        );
        let paths = files.into_iter().map(|file| file.rel_path).collect();
        out.push((e.number, e.has_file, paths));
    }
    out
}

fn held(rel: &str) -> (bool, Vec<String>) {
    (true, vec![rel.to_string()])
}

async fn episode_id(f: &Fixture, number: i64) -> String {
    let show = f.store.find_series(&f.lib.id, "Show", 2020).await.unwrap();
    let season = f.store.find_season(&show.id, 1).await.unwrap();
    f.store.find_episode(&season.id, number).await.unwrap().id
}

async fn count(f: &Fixture, sql: &str) -> i64 {
    let row = f.db.query(sql).fetch_one(f.db.db()).await.unwrap();
    row.get("n").unwrap()
}

#[tokio::test]
async fn a_file_with_two_episodes_is_the_file_of_both() {
    let f = Fixture::shows().await;
    f.write(DOUBLE, "aa");
    f.write("Show (2020)/Season 01/Show - 1x03x04x05.mkv", "bb");
    let (result, _) = f.scan().await;
    assert_eq!(result.added, 2, "two files");
    let triple = held("Show (2020)/Season 01/Show - 1x03x04x05.mkv");
    let want: Vec<(i64, bool, Vec<String>)> = [
        (1, held(DOUBLE)),
        (2, held(DOUBLE)),
        (3, triple.clone()),
        (4, triple.clone()),
        (5, triple),
    ]
    .into_iter()
    .map(|(n, (has, files))| (n, has, files))
    .collect();
    assert_eq!(episodes(&f).await, want);
    // The probe saved the files again, and a second scan saw them again.
    f.scan().await;
    assert_eq!(episodes(&f).await, want);
    let (one, two) = (episode_id(&f, 1).await, episode_id(&f, 2).await);
    assert_eq!(
        f.store.twins(&one).await.unwrap(),
        std::slice::from_ref(&two)
    );
    assert_eq!(
        f.store.twins(&two).await.unwrap(),
        std::slice::from_ref(&one)
    );

    // A file of its own makes the second one an episode of its own.
    f.write("Show (2020)/Season 01/Show - S01E02.mkv", "cc");
    f.scan().await;
    assert!(f.store.twins(&one).await.unwrap().is_empty());
    assert!(f.store.twins(&two).await.unwrap().is_empty());
    f.stop().await;
}

#[tokio::test]
async fn the_file_goes_and_comes_back_for_both_episodes() {
    let f = Fixture::with_grace(moss_catalog::KIND_SHOWS, "Shows", Some(HOUR)).await;
    f.write(DOUBLE, "aa");
    f.scan().await;
    let file = f.file(DOUBLE).await;
    std::fs::remove_file(f.root.join(DOUBLE)).unwrap();
    f.scan().await;
    let gone = vec![(1, false, vec![]), (2, false, vec![])];
    assert_eq!(episodes(&f).await, gone);
    f.write(DOUBLE, "aa");
    f.scan().await;
    assert!(episodes(&f).await.iter().all(|(_, has, _)| *has));

    // A save by the second episode does not change whose file it is.
    let two = episode_id(&f, 2).await;
    let mut read: VideoFile = f.store.list_episode_files(&two).await.unwrap().remove(0);
    f.store.save_video_file(&mut read, &mut []).await.unwrap();
    assert_eq!(f.file(DOUBLE).await.owner_id, file.owner_id);
    assert!(episodes(&f).await.iter().all(|(_, has, _)| *has));

    // An administrator deletes it: neither has a file, neither is wanted.
    f.store
        .mark_files_deleted(std::slice::from_ref(&file.id), "ann", true)
        .await
        .unwrap();
    assert_eq!(episodes(&f).await, gone);
    assert_eq!(
        count(&f, "SELECT COUNT(*) AS n FROM episodes WHERE monitored").await,
        0
    );

    // Gone from the disk: after the grace period both go with it.
    f.scan().await;
    std::fs::remove_file(f.root.join(DOUBLE)).unwrap();
    f.scan().await;
    f.add_clock(Duration(2 * HOUR.0));
    f.scan().await;
    assert!(matches!(
        f.store.get_episode(&two).await,
        Err(Error::NotFound)
    ));
    assert_eq!(
        count(&f, "SELECT COUNT(*) AS n FROM video_file_episodes").await,
        0
    );
    f.stop().await;
}

/// Imports `rel` as `release`, and scans.
async fn import(f: &Fixture, rel: &str, release: &str) {
    moss_catalog::file_quality::put_import_mark(f.db.db(), &f.lib.id, rel, release, None, None)
        .await
        .unwrap();
    f.write(rel, release);
    f.scan().await;
}

#[tokio::test]
async fn an_import_replaces_a_file_only_when_it_has_all_its_episodes() {
    let f = Fixture::shows().await;
    import(&f, DOUBLE, "Show.S01E01E02.720p.WEB-DL-A").await;
    // Both episodes have the import in their history.
    let history =
        "SELECT COUNT(DISTINCT episode_id) AS n FROM title_history WHERE event = 'imported'";
    assert_eq!(count(&f, history).await, 2);

    // A better file of the first episode alone: the double file is all there
    // is of the second one.
    let single = "Show (2020)/Season 01/Show - S01E01 1080p.mkv";
    import(&f, single, "Show.S01E01.1080p.WEB-DL-A").await;
    assert!(f.root.join(DOUBLE).exists());
    assert_eq!(episodes(&f).await[1], (2, true, vec![DOUBLE.to_string()]));

    // A better file of both replaces the two.
    let better = "Show (2020)/Season 01/Show - S01E01E02 2160p.mkv";
    import(&f, better, "Show.S01E01E02.2160p.WEB-DL-A").await;
    assert!(!f.root.join(DOUBLE).exists() && !f.root.join(single).exists());
    let (has, files) = held(better);
    assert_eq!(
        episodes(&f).await,
        [(1, has, files.clone()), (2, has, files)]
    );
    f.stop().await;
}

/// The files that were scanned before: only the first episode had the file, and
/// a person has watched some of it.
#[tokio::test]
async fn the_files_of_before_are_read_once_at_the_start() {
    let f = Fixture::shows().await;
    f.write(DOUBLE, "aa");
    f.write("Show (2020)/Season 01/Show - S01E03.mkv", "bb");
    f.write("Show (2020)/Season 02/[Grp] Show - 01-02.mkv", "cc");
    f.write("Show (2020)/Season 02/[Grp] Show - 03.mkv", "dd");
    f.write("Show (2020)/Season 02/[Grp] Show - 04.mkv", "ee");
    f.scan().await;
    let (one, two) = (episode_id(&f, 1).await, episode_id(&f, 2).await);
    for sql in [
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u1', 'ann', 'Ann', 1, 1)",
        "INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('u2', 'ben', 'Ben', 1, 1)",
        "INSERT INTO progress_revisions (user_id, revision) VALUES ('u1', 4)",
        "INSERT INTO progress_revisions (user_id, revision) VALUES ('u2', 4)",
        "DELETE FROM video_file_episodes",
        "UPDATE episodes SET has_file = FALSE WHERE number = 2",
        "INSERT INTO video_file_episodes_unread (file_id) SELECT id FROM video_files",
    ] {
        f.db.query(sql).execute(f.db.db()).await.unwrap();
    }
    for (user, episode, watched, at) in [
        ("u1", &one, true, 7),
        ("u2", &one, true, 7),
        ("u2", &two, false, 9),
    ] {
        f.db.query(
            "INSERT INTO watch_progress (user_id, owner_kind, owner_id, position_ms, duration_ms, watched, updated_at) \
             VALUES (?, 'episode', ?, 40, 100, ?, ?)",
        )
        .bind(user)
        .bind(episode.clone())
        .bind(watched)
        .bind(at)
        .execute(f.db.db())
        .await
        .unwrap();
    }
    let files = "SELECT COUNT(*) AS n FROM video_files";
    let before = count(&f, files).await;

    assert_eq!(read_double_episodes(&f.store).await.unwrap(), 2);
    assert_eq!(count(&f, files).await, before);
    assert_eq!(episodes(&f).await[1], (2, true, vec![DOUBLE.to_string()]));
    assert_eq!(
        count(&f, "SELECT COUNT(*) AS n FROM video_file_episodes").await,
        2
    );
    assert_eq!(
        count(&f, "SELECT COUNT(*) AS n FROM episodes WHERE NOT has_file").await,
        0
    );
    // Ann saw the file, so she saw the second one. Ben's own place stays.
    let state = |user: &'static str| {
        let two = two.clone();
        let db = f.db.db().clone();
        async move {
            let row = db
                .query("SELECT watched, updated_at FROM watch_progress WHERE user_id = ? AND owner_id = ?")
                .bind(user)
                .bind(two)
                .fetch_one(&db)
                .await
                .unwrap();
            let revision: i64 = db
                .query("SELECT revision FROM progress_revisions WHERE user_id = ?")
                .bind(user)
                .fetch_one(&db)
                .await
                .unwrap()
                .get("revision")
                .unwrap();
            (
                row.get::<bool>("watched").unwrap(),
                row.get::<i64>("updated_at").unwrap(),
                revision,
            )
        }
    };
    assert_eq!(state("u1").await, (true, 7, 5));
    assert_eq!(state("u2").await, (false, 9, 4));

    // Nothing is left to read, so a link that is gone stays gone.
    f.db.query("DELETE FROM video_file_episodes")
        .execute(f.db.db())
        .await
        .unwrap();
    assert_eq!(read_double_episodes(&f.store).await.unwrap(), 0);
    f.stop().await;
}
