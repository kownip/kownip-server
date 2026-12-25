//! [`CatalogDeps`] against a real test catalog.

use super::*;
use crate::progress::items::CatalogItems;
use crate::watch_party::deps::SuggestAsk;
use moss_accounts::users;
use moss_catalog::testing as cat;
use moss_catalog::{Library, Movie, Series, Store, KIND_MOVIES, OWNER_EPISODE, OWNER_MOVIE};
use moss_platform::db::dbtest;
use moss_platform::timestamp::Timestamp;

/// Probes every file to a 5 s duration.
struct FakeProber(Arc<Store>);

#[async_trait]
impl Prober for FakeProber {
    async fn probe_now(&self, file_id: &str) -> moss_catalog::Result<VideoFile> {
        let mut file = self.0.get_video_file(file_id).await?;
        file.duration_ms = 5_000;
        file.media_info = "{}".to_string();
        file.probed_at = Timestamp(2_000);
        Ok(file)
    }
    async fn probe_in_background(&self, _: &str, _: moss_platform::timestamp::Duration) {}
}

struct Fx {
    deps: CatalogDeps,
    progress: Arc<progress::Store>,
    store: Arc<Store>,
    access: Arc<access::Service>,
    users: Arc<users::Service>,
    _db: dbtest::TestDb,
}

async fn fixture() -> Fx {
    let db = dbtest::open_test_db().await;
    let store = Arc::new(Store::new(db.db().clone()));
    let users = Arc::new(users::Service::new(users::Store::new(db.db().clone())));
    let access = Arc::new(access::Service::new(
        access::Store::new(db.db().clone()),
        Arc::clone(&users),
    ));
    let progress_store = Arc::new(progress::Store::new(db.db().clone(), None));
    let deps = CatalogDeps::new(
        Arc::clone(&store),
        Arc::clone(&access),
        Arc::new(FakeProber(Arc::clone(&store))),
        Arc::new(progress::Service::new(
            Arc::clone(&progress_store),
            Arc::new(CatalogItems::new(Arc::clone(&store))),
        )),
    );
    Fx {
        deps,
        progress: progress_store,
        store,
        access,
        users,
        _db: db,
    }
}

async fn library(store: &Store, name: &str, kind: &str) -> Library {
    let mut library = Library {
        name: name.to_string(),
        kind: kind.to_string(),
        root_path: format!("/media/{name}"),
        ..Library::default()
    };
    store.create_library(&mut library).await.expect("library");
    library
}

async fn movie(store: &Store, library: &Library, title: &str) -> Movie {
    let mut movie = Movie {
        library_id: library.id.clone(),
        title: title.to_string(),
        sort_title: title.to_string(),
        ..Movie::default()
    };
    store.create_movie(&mut movie).await.expect("movie");
    movie
}

#[tokio::test]
async fn own_access_follows_grants() {
    let fx = fixture().await;
    let lib = library(&fx.store, "Films", KIND_MOVIES).await;
    let film = movie(&fx.store, &lib, "Heat").await;
    let granted = fx
        .users
        .create("gina", "", "correct horse", false)
        .await
        .expect("u");
    let plain = fx
        .users
        .create("paul", "", "correct horse", false)
        .await
        .expect("u");
    let admin = fx
        .users
        .create("root", "", "correct horse", true)
        .await
        .expect("u");
    fx.access
        .set_library_access(&lib.id, std::slice::from_ref(&granted.id))
        .await
        .expect("grant");
    assert!(fx.deps.own_access(&granted.id, &film.id).await);
    assert!(!fx.deps.own_access(&plain.id, &film.id).await);
    assert!(fx.deps.own_access(&admin.id, &film.id).await);
    assert!(!fx.deps.own_access(&granted.id, "missing").await);
}

// ---- suggestions ----

/// A catalog with an administrator host (who sees every library) and the
/// helpers to fill it.
struct World {
    fx: Fx,
    host: String,
    tick: i64,
}

impl World {
    async fn new() -> World {
        let fx = fixture().await;
        let host = fx
            .users
            .create("root", "", "correct horse", true)
            .await
            .expect("host")
            .id;
        World {
            fx,
            host,
            tick: 1_000,
        }
    }

    /// The next `added_at`: later calls are newer.
    fn next_added(&mut self) -> i64 {
        self.tick += 1_000;
        self.tick
    }

    async fn stamp(&self, table: &str, id: &str, added: i64) {
        let db = self.fx._db.db();
        db.query(&format!("UPDATE {table} SET added_at = ? WHERE id = ?"))
            .bind(added)
            .bind(id.to_string())
            .execute(db)
            .await
            .expect("stamp");
        db.query("UPDATE video_files SET added_at = ? WHERE owner_id = ? OR owner_id IN (SELECT id FROM episodes WHERE series_id = ?)")
            .bind(added)
            .bind(id.to_string())
            .bind(id.to_string())
            .execute(db)
            .await
            .expect("stamp files");
    }

    async fn movie(&mut self, lib: &Library, title: &str, genres: &[&str]) -> Movie {
        let movie = cat::movie(&self.fx.store, lib, title, 2000).await;
        cat::set_movie_fields(&self.fx._db, &movie.id, "", None, genres, true).await;
        cat::file(&self.fx.store, lib, &movie, &format!("{title}.mkv")).await;
        let added = self.next_added();
        self.stamp("movies", &movie.id, added).await;
        movie
    }

    /// A show with `count` episodes in season 1, each with a file.
    async fn show(
        &mut self,
        lib: &Library,
        title: &str,
        genres: &[&str],
        count: i64,
    ) -> (Series, Vec<String>) {
        let series = cat::series(&self.fx.store, lib, title, 2000).await;
        cat::set_series_fields(&self.fx._db, &series.id, "", None, genres, true).await;
        let season = cat::season(&self.fx.store, &series, 1).await;
        let mut ids = Vec::new();
        for n in 1..=count {
            let ep = cat::episode(&self.fx.store, &season, n, &format!("{title} {n}")).await;
            cat::episode_file(&self.fx.store, lib, &ep, &format!("{title}-{n}.mkv")).await;
            ids.push(ep.id);
        }
        let added = self.next_added();
        self.stamp("series", &series.id, added).await;
        (series, ids)
    }

    async fn progress(&self, kind: &str, id: &str, position_ms: i64, watched: bool) {
        self.fx
            .progress
            .upsert(progress::Entry {
                user_id: self.host.clone(),
                owner_kind: kind.to_string(),
                owner_id: id.to_string(),
                position_ms,
                duration_ms: 5_000,
                watched,
                ..progress::Entry::default()
            })
            .await
            .expect("progress");
    }

    async fn suggest(
        &self,
        current: &str,
        history: &[String],
        limit: usize,
    ) -> Vec<(String, SuggestReason)> {
        self.suggest_without(current, history, &[], limit).await
    }

    async fn suggest_without(
        &self,
        current: &str,
        history: &[String],
        exclude: &[String],
        limit: usize,
    ) -> Vec<(String, SuggestReason)> {
        self.fx
            .deps
            .suggest(&SuggestAsk {
                current,
                host: &self.host,
                exclude,
                history,
                limit,
            })
            .await
            .into_iter()
            .map(|s| (s.file.item_id, s.reason))
            .collect()
    }
}

fn pair(id: &str, reason: SuggestReason) -> (String, SuggestReason) {
    (id.to_string(), reason)
}

#[tokio::test]
async fn step_1_suggests_the_next_episodes_and_skips_a_finished_one() {
    let mut w = World::new().await;
    let shows = cat::show_library(&w.fx.store).await;
    let (_, eps) = w.show(&shows, "Dark", &[], 4).await;
    assert_eq!(
        w.suggest(&eps[0], &[], 2).await,
        [
            pair(&eps[1], SuggestReason::NextEpisode),
            pair(&eps[2], SuggestReason::NextEpisode)
        ]
    );
    // The host finished episode 2: the list goes on with 3 and 4.
    w.progress(OWNER_EPISODE, &eps[1], 5_000, true).await;
    assert_eq!(
        w.suggest(&eps[0], &[], 2).await,
        [
            pair(&eps[2], SuggestReason::NextEpisode),
            pair(&eps[3], SuggestReason::NextEpisode)
        ]
    );
}

#[tokio::test]
async fn step_1_suggests_the_next_movies_of_a_collection_by_release_date() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let first = w.movie(&films, "Part 1", &[]).await;
    let third = w.movie(&films, "Part 3", &[]).await;
    let second = w.movie(&films, "Part 2", &[]).await;
    cat::insert_collection(&w.fx._db, "c1", &films.id, "1", "Saga", "").await;
    for (movie, date) in [
        (&first, "2001-01-01"),
        (&second, "2002-01-01"),
        (&third, "2003-01-01"),
    ] {
        cat::set_movie_fields(&w.fx._db, &movie.id, date, None, &[], true).await;
        cat::link_collection(&w.fx._db, &movie.id, "c1").await;
    }
    assert_eq!(
        w.suggest(&first.id, &[], 2).await[..2],
        [
            pair(&second.id, SuggestReason::NextInCollection),
            pair(&third.id, SuggestReason::NextInCollection)
        ]
    );
    // Not the movie that plays now, and not one already queued.
    let got = w
        .suggest_without(&first.id, &[], std::slice::from_ref(&second.id), 1)
        .await;
    assert_eq!(got, [pair(&third.id, SuggestReason::NextInCollection)]);
}

#[tokio::test]
async fn step_2_suggests_the_hosts_continue_watching_when_there_is_no_next_episode() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let now = w.movie(&films, "Now", &[]).await;
    let half = w.movie(&films, "Half seen", &[]).await;
    w.progress(OWNER_MOVIE, &half.id, 2_500, false).await;
    assert_eq!(
        w.suggest(&now.id, &[], 1).await,
        [pair(&half.id, SuggestReason::ContinueWatching)]
    );
}

/// The host watches a finished film again: it is in their row, so it is suggested.
#[tokio::test]
async fn step_2_suggests_a_title_that_is_watched_again() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let now = w.movie(&films, "Now", &[]).await;
    let seen = w.movie(&films, "Seen", &[]).await;
    w.progress(OWNER_MOVIE, &seen.id, 5_000, true).await;
    let again = progress::Entry {
        user_id: w.host.clone(),
        owner_kind: OWNER_MOVIE.to_string(),
        owner_id: seen.id.clone(),
        position_ms: 2_500,
        duration_ms: 5_000,
        ..progress::Entry::default()
    };
    w.fx.progress
        .save_playback(again, None, moss_platform::timestamp::Duration::ZERO)
        .await
        .expect("replay");
    assert_eq!(
        w.suggest(&now.id, &[], 1).await,
        [pair(&seen.id, SuggestReason::ContinueWatching)]
    );
}

#[tokio::test]
async fn step_3_suggests_the_next_episode_of_a_show_the_room_played() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let shows = cat::show_library(&w.fx.store).await;
    let (_, eps) = w.show(&shows, "Earlier", &[], 3).await;
    // The room played episode 1 (finished), then a film that has no follow-up
    // and sits in a library with nothing else new to the host.
    w.progress(OWNER_EPISODE, &eps[0], 5_000, true).await;
    let now = w.movie(&films, "Now", &[]).await;
    let got = w.suggest(&now.id, std::slice::from_ref(&eps[0]), 1).await;
    assert_eq!(got, [pair(&eps[1], SuggestReason::RoomHistory)]);
}

#[tokio::test]
async fn step_4_suggests_the_latest_added_title_of_the_current_library() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let older = w.movie(&films, "Older", &[]).await;
    let now = w.movie(&films, "Now", &[]).await;
    let newest = w.movie(&films, "Newest", &[]).await;
    let got = w.suggest(&now.id, &[], 2).await;
    assert_eq!(
        got,
        [
            pair(&newest.id, SuggestReason::LatestAdded),
            pair(&older.id, SuggestReason::LatestAdded)
        ]
    );
    // A finished title is skipped.
    w.progress(OWNER_MOVIE, &newest.id, 5_000, true).await;
    assert_eq!(
        w.suggest(&now.id, &[], 1).await,
        [pair(&older.id, SuggestReason::LatestAdded)]
    );
}

#[tokio::test]
async fn step_5_suggests_a_title_that_shares_the_most_genres() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let other = cat::library_named(&w.fx.store, "More films", KIND_MOVIES).await;
    let now = w.movie(&films, "Now", &["Action", "Comedy"]).await;
    let one = w.movie(&other, "One genre", &["Comedy"]).await;
    let two = w.movie(&other, "Two genres", &["Action", "Comedy"]).await;
    let _none = w.movie(&other, "Drama", &["Drama"]).await;
    let got = w.suggest(&now.id, &[], 2).await;
    assert_eq!(
        got,
        [
            pair(&two.id, SuggestReason::SameGenre),
            pair(&one.id, SuggestReason::SameGenre)
        ]
    );
}

#[tokio::test]
async fn step_5_suggests_the_next_episode_of_a_show_of_the_same_genre() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let shows = cat::show_library(&w.fx.store).await;
    let now = w.movie(&films, "Now", &["Crime"]).await;
    let (_, eps) = w.show(&shows, "Wire", &["Crime"], 2).await;
    assert_eq!(
        w.suggest(&now.id, &[], 1).await,
        [pair(&eps[0], SuggestReason::SameGenre)]
    );
}

#[tokio::test]
async fn step_6_suggests_the_latest_added_title_of_any_library() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let other = cat::library_named(&w.fx.store, "More films", KIND_MOVIES).await;
    let now = w.movie(&films, "Now", &["Action"]).await;
    let _older = w.movie(&other, "Older", &["Drama"]).await;
    let newest = w.movie(&other, "Newest", &["Drama"]).await;
    assert_eq!(
        w.suggest(&now.id, &[], 1).await,
        [pair(&newest.id, SuggestReason::LatestAddedAny)]
    );
}

#[tokio::test]
async fn step_7_picks_at_random_and_the_same_seed_picks_the_same() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let now = w.movie(&films, "Now", &[]).await;
    let a = w.movie(&films, "A", &[]).await;
    let b = w.movie(&films, "B", &[]).await;
    let c = w.movie(&films, "C", &[]).await;
    // The steps before read one candidate: the newest, which is excluded.
    let exclude = [c.id.clone()];
    w.fx.deps = w.fx.deps.with_scan_limit(1).with_seed(7);
    let first = w.suggest_without(&now.id, &[], &exclude, 1).await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, SuggestReason::Pick);
    assert!([&a.id, &b.id].contains(&&first[0].0), "{first:?}");
    // A deps with the same seed makes the same pick.
    let deps = CatalogDeps::new(
        Arc::clone(&w.fx.store),
        Arc::clone(&w.fx.access),
        Arc::new(FakeProber(Arc::clone(&w.fx.store))),
        Arc::new(progress::Service::new(
            Arc::clone(&w.fx.progress),
            Arc::new(CatalogItems::new(Arc::clone(&w.fx.store))),
        )),
    )
    .with_scan_limit(1)
    .with_seed(7);
    let again = deps
        .suggest(&SuggestAsk {
            current: &now.id,
            host: &w.host,
            exclude: &exclude,
            history: &[],
            limit: 1,
        })
        .await;
    assert_eq!(again[0].file.item_id, first[0].0);
}

#[tokio::test]
async fn a_list_follows_the_steps_in_order_without_repeats() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let shows = cat::show_library(&w.fx.store).await;
    let (_, played) = w.show(&shows, "Played", &[], 2).await;
    let (_, eps) = w.show(&shows, "Now show", &["Crime"], 2).await;
    let half = w.movie(&films, "Half seen", &[]).await;
    w.progress(OWNER_MOVIE, &half.id, 2_500, false).await;
    w.progress(OWNER_EPISODE, &played[0], 5_000, true).await;
    w.movie(&films, "Extra 1", &[]).await;
    w.movie(&films, "Extra 2", &[]).await;
    let got = w
        .suggest(&eps[0], std::slice::from_ref(&played[0]), 5)
        .await;
    let reasons: Vec<SuggestReason> = got.iter().map(|g| g.1).collect();
    assert_eq!(
        reasons[..3],
        [
            SuggestReason::NextEpisode,
            SuggestReason::ContinueWatching,
            SuggestReason::RoomHistory
        ]
    );
    assert_eq!(got.len(), 5);
    assert_eq!(reasons[3], SuggestReason::LatestAddedAny);
    let ids: HashSet<&String> = got.iter().map(|g| &g.0).collect();
    assert_eq!(ids.len(), 5, "no title twice: {got:?}");
    assert!(!ids.contains(&eps[0]), "not the title that plays now");
}

#[tokio::test]
async fn a_host_without_access_gets_no_title_of_that_library() {
    let mut w = World::new().await;
    let films = cat::library(&w.fx.store).await;
    let hidden = cat::library_named(&w.fx.store, "Hidden", KIND_MOVIES).await;
    let now = w.movie(&films, "Now", &[]).await;
    let secret = w.movie(&hidden, "Secret", &[]).await;
    let host =
        w.fx.users
            .create("plain", "", "correct horse", false)
            .await
            .expect("user")
            .id;
    w.fx.access
        .set_library_access(&films.id, std::slice::from_ref(&host))
        .await
        .expect("grant");
    w.progress(OWNER_MOVIE, &secret.id, 2_500, false).await;
    w.host = host;
    let got = w.suggest(&now.id, &[], 5).await;
    assert!(got.iter().all(|g| g.0 != secret.id), "{got:?}");
}
