use super::*;
use crate::progress::testenv::{Env, START};
use moss_platform::timestamp::{DAY, HOUR, SECOND};

fn place(position_ms: i64) -> Entry {
    Entry {
        user_id: "local".to_string(),
        owner_kind: KIND_MOVIE.to_string(),
        owner_id: "m1".to_string(),
        position_ms,
        duration_ms: 100_000,
        ..Entry::default()
    }
}

fn by(player: &str) -> SaveOrder {
    SaveOrder {
        player: player.to_string().try_into().expect("id"),
        seq: 1,
    }
}

/// A playback and a mark are both as old as `ago` says, and not from before
/// 1970, where a time is "not set".
#[tokio::test]
async fn a_save_is_stored_with_the_time_it_was_reached_at() {
    for (ago, reached_at) in [
        (Duration::ZERO, START.0),
        (2 * SECOND, START.0 - 2_000),
        (HOUR, START.0 - 3_600_000),
        (3 * DAY, START.0 - 259_200_000),
        (100 * 365 * DAY, 0),
        (Duration(i64::MAX), 0),
    ] {
        for mark in [false, true] {
            let env = Env::new().await;
            let saved = if mark {
                env.store.save_mark(place(1_000), None, ago).await
            } else {
                env.store.save_playback(place(1_000), None, ago).await
            };
            saved.expect("save");
            let stored = env.store.get("local", KIND_MOVIE, "m1").await.expect("get");
            assert_eq!(stored.updated_at.0, reached_at, "{ago}, mark: {mark}");
        }
    }
}

/// Two players that were offline: the place reached last stays in both orders.
#[tokio::test]
async fn the_place_reached_last_stays_in_both_orders_of_two_players() {
    for ago in [Duration::ZERO, 2 * SECOND, HOUR, 3 * DAY] {
        let earlier = ("tv", 60_000, ago + SECOND);
        let later = ("phone", 20_000, ago);
        for order in [[earlier, later], [later, earlier]] {
            let env = Env::new().await;
            for (player, position, ago) in order {
                env.store
                    .save_playback(place(position), Some(&by(player)), ago)
                    .await
                    .expect("save");
            }
            let stored = env.store.get("local", KIND_MOVIE, "m1").await.expect("get");
            assert_eq!(stored.position_ms, 20_000, "{order:?}");
        }
    }
}

/// Episodes 1 and 2 are in one file, 3 has its own.
mod double_episodes {
    use super::*;
    use crate::progress::items::{CatalogItems, Items};
    use crate::progress::series::{card_episode, play_episode};
    use moss_catalog::testing as cat;
    use moss_catalog::VideoFile;

    struct Show {
        catalog: Arc<moss_catalog::Store>,
        progress: Store,
        library: moss_catalog::Library,
        series: String,
        episodes: Vec<String>,
        file: String,
        _db: moss_platform::db::dbtest::TestDb,
    }

    async fn show() -> Show {
        let (catalog, db) = cat::store().await;
        let library = cat::show_library(&catalog).await;
        let series = cat::series(&catalog, &library, "Show", 2020).await;
        let season = cat::season(&catalog, &series, 1).await;
        let mut episodes = Vec::new();
        for number in 1..=3 {
            episodes.push(cat::episode(&catalog, &season, number, "").await.id);
        }
        let mut file = VideoFile {
            owner_kind: KIND_EPISODE.to_string(),
            owner_id: episodes[0].clone(),
            library_id: library.id.clone(),
            rel_path: "Show - S01E01E02.mkv".to_string(),
            version: "v1".to_string(),
            duration_ms: 100_000,
            later: Some(vec![episodes[1].clone()]),
            ..VideoFile::default()
        };
        catalog
            .save_video_file(&mut file, &mut [])
            .await
            .expect("file");
        cat::file_of(
            &catalog,
            KIND_EPISODE,
            &episodes[2],
            &library,
            "Show - S01E03.mkv",
            false,
        )
        .await;
        db.execute("INSERT INTO users (id, username, display_name, created_at, updated_at) VALUES ('local', 'local', 'local', 1, 1)")
            .await
            .expect("user");
        Show {
            progress: Store::new((*db).clone(), Some(Arc::new(|| START))),
            catalog,
            library,
            series: series.id,
            episodes,
            file: file.id,
            _db: db,
        }
    }

    impl Show {
        fn entry(&self, episode: usize, position_ms: i64, watched: bool) -> Entry {
            Entry {
                user_id: "local".to_string(),
                owner_kind: KIND_EPISODE.to_string(),
                owner_id: self.episodes[episode].clone(),
                video_file_id: self.file.clone(),
                position_ms,
                duration_ms: 100_000,
                watched,
                ..Entry::default()
            }
        }

        async fn state(&self, episode: usize) -> Option<(i64, bool)> {
            let id = &self.episodes[episode];
            match self.progress.get("local", KIND_EPISODE, id).await {
                Ok(entry) => Some((entry.position_ms, entry.watched)),
                Err(Error::NotFound) => None,
                Err(e) => panic!("{e}"),
            }
        }

        /// The episode that Play starts, and the one in Continue watching with
        /// its place.
        async fn next(&self) -> (Option<usize>, Option<(usize, i64)>) {
            let items = CatalogItems::new(Arc::clone(&self.catalog));
            let at = |id: String| {
                self.episodes
                    .iter()
                    .position(|e| *e == id)
                    .expect("episode")
            };
            let thresholds = crate::progress::thresholds::or_default(None);
            let play = play_episode(&items, &self.progress, &thresholds, "local", &self.series);
            let card = card_episode(&items, &self.progress, &thresholds, "local", &self.series);
            (
                play.await.expect("play").map(at),
                card.await
                    .expect("card")
                    .map(|(id, entry)| (at(id), entry.map_or(0, |e| e.position_ms))),
            )
        }

        async fn after(&self, episode: usize) -> Option<usize> {
            let items = CatalogItems::new(Arc::clone(&self.catalog));
            let next = items
                .next_episode(&self.episodes[episode])
                .await
                .expect("next")
                .next;
            next.map(|n| {
                self.episodes
                    .iter()
                    .position(|e| *e == n.id)
                    .expect("episode")
            })
        }
    }

    #[tokio::test]
    async fn they_share_one_place_and_one_mark() {
        let show = show().await;
        // Watched from either one, the place is the place in the file.
        for (played, position) in [(0, 40_000), (1, 60_000)] {
            show.progress
                .save_playback(show.entry(played, position, false), None, Duration::ZERO)
                .await
                .expect("save");
            assert_eq!(show.state(0).await, Some((position, false)));
            assert_eq!(show.state(1).await, Some((position, false)));
            let (play, card) = show.next().await;
            assert!(play < Some(2) && play.is_some());
            assert_eq!(card.map(|c| c.1), Some(position), "never from 0:00");
        }
        // Watched to the end: both are, and the third one is next.
        show.progress
            .save_playback(show.entry(0, 100_000, true), None, Duration::ZERO)
            .await
            .expect("save");
        assert_eq!(
            (show.state(0).await, show.state(1).await),
            (Some((100_000, true)), Some((100_000, true)))
        );
        assert_eq!(show.next().await, (Some(2), Some((2, 0))));
        assert_eq!(show.state(2).await, None);
        // A mark that is taken back is taken back from both.
        let id = &show.episodes[1];
        show.progress
            .delete("local", KIND_EPISODE, id)
            .await
            .expect("delete");
        assert_eq!((show.state(0).await, show.state(1).await), (None, None));
    }

    #[tokio::test]
    async fn the_one_after_the_file_is_next() {
        let show = show().await;
        assert_eq!(show.after(0).await, Some(2));
        assert_eq!(show.after(1).await, Some(2));
    }

    #[tokio::test]
    async fn an_episode_with_a_file_of_its_own_has_its_own_state() {
        let show = show().await;
        cat::file_of(
            &show.catalog,
            KIND_EPISODE,
            &show.episodes[1],
            &show.library,
            "Show - S01E02.mkv",
            false,
        )
        .await;
        show.progress
            .save_playback(show.entry(0, 100_000, true), None, Duration::ZERO)
            .await
            .expect("save");
        assert_eq!(show.state(1).await, None);
        assert_eq!(show.after(0).await, Some(1));
    }
}
