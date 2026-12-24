//! The Go tests of `internal/catalog/search`, ported. One module per Go test
//! file:
//!
//! - this one: `index_test.go`, `discovery_test.go` and `metadata_test.go`'s
//!   store half, plus the fixtures all of them share;
//! - `http_tests`: `http_test.go` and `online_test.go`;
//! - `tasks_tests`: `tasks_test.go`.

use std::sync::Arc;

use super::query::KIND_SERIES;
use super::*;
use moss_catalog::{
    Episode, EpisodeUpdate, Library, Movie, MovieQuery, MovieUpdate, Season, Series, SeriesQuery,
    SeriesUpdate, Store, TitleMetadata, VideoFile, KIND_MOVIES, KIND_SHOWS, MATCH_MANUAL,
    OWNER_EPISODE, OWNER_MOVIE,
};
use moss_platform::db::dbtest;
use moss_platform::timestamp::Timestamp;

/// A search environment: a migrated database, the catalog over it and the
/// index keeping up with it.
pub(crate) struct Env {
    pub(crate) db: dbtest::TestDb,
    pub(crate) store: Arc<Store>,
    pub(crate) index: Arc<Index>,
}

pub(crate) async fn new_env() -> Env {
    let db = dbtest::open_test_db().await;
    let index = Arc::new(Index::new(db.db().clone()));
    index.ensure_schema().await.expect("search schema");
    let mut store = Store::new(db.db().clone());
    store.set_indexer(Some(Arc::clone(&index) as Arc<dyn moss_catalog::Indexer>));
    Env {
        db,
        store: Arc::new(store),
        index,
    }
}

impl Env {
    pub(crate) async fn library(&self, name: &str, kind: &str) -> Library {
        let mut library = Library {
            name: name.to_string(),
            kind: kind.to_string(),
            root_path: format!("/media/{name}"),
            ..Library::default()
        };
        self.store
            .create_library(&mut library)
            .await
            .expect("library");
        library
    }

    /// Turns the store's indexer off (as after restoring a database from
    /// before the index existed) or back on.
    pub(crate) async fn set_indexer(&mut self, on: bool) {
        let mut store = Store::new(self.db.db().clone());
        if on {
            store.set_indexer(Some(
                Arc::clone(&self.index) as Arc<dyn moss_catalog::Indexer>
            ));
        }
        self.store = Arc::new(store);
    }

    /// Creates a matched movie with one live file.
    pub(crate) async fn movie(
        &self,
        library: &Library,
        title: &str,
        year: i64,
        update: MovieUpdate,
    ) -> Movie {
        let movie = self.unmatched_movie(library, title, year).await;
        let update = MovieUpdate {
            title: title.to_string(),
            year,
            sort_title: if update.sort_title.is_empty() {
                title.to_lowercase()
            } else {
                update.sort_title
            },
            ..update
        };
        self.store
            .apply_movie_metadata(&movie.id, &update)
            .await
            .expect("apply metadata");
        movie
    }

    pub(crate) async fn unmatched_movie(&self, library: &Library, title: &str, year: i64) -> Movie {
        let mut movie = Movie {
            library_id: library.id.clone(),
            title: title.to_string(),
            sort_title: title.to_lowercase(),
            year,
            ..Movie::default()
        };
        self.store.create_movie(&mut movie).await.expect("movie");
        self.file(
            library,
            OWNER_MOVIE,
            &movie.id,
            &format!("{title} ({year}).mkv"),
        )
        .await;
        movie
    }

    pub(crate) async fn file(
        &self,
        library: &Library,
        owner_kind: &str,
        owner_id: &str,
        rel: &str,
    ) -> VideoFile {
        let mut file = VideoFile {
            owner_kind: owner_kind.to_string(),
            owner_id: owner_id.to_string(),
            library_id: library.id.clone(),
            rel_path: rel.to_string(),
            size: 1,
            mtime: Timestamp(1),
            version: "v1".to_string(),
            probed_at: Timestamp(2),
            ..VideoFile::default()
        };
        self.store
            .save_video_file(&mut file, &mut [])
            .await
            .expect("file");
        file
    }

    /// Creates a matched series with matched episodes, each with a live file.
    /// `titles[i]` is episode `i + 1` of season 1.
    pub(crate) async fn series(
        &self,
        library: &Library,
        title: &str,
        year: i64,
        titles: &[&str],
    ) -> (Series, Vec<Episode>) {
        let mut series = Series {
            library_id: library.id.clone(),
            title: title.to_string(),
            sort_title: title.to_lowercase(),
            year,
            ..Series::default()
        };
        self.store.create_series(&mut series).await.expect("series");
        self.store
            .apply_series_metadata(
                &series.id,
                &SeriesUpdate {
                    title: title.to_string(),
                    sort_title: title.to_lowercase(),
                    year,
                    ..SeriesUpdate::default()
                },
            )
            .await
            .expect("series metadata");
        let mut season = Season {
            series_id: series.id.clone(),
            number: 1,
            ..Season::default()
        };
        self.store.create_season(&mut season).await.expect("season");
        let mut episodes = Vec::new();
        for (i, episode_title) in titles.iter().enumerate() {
            let mut episode = Episode {
                season_id: season.id.clone(),
                series_id: series.id.clone(),
                number: i as i64 + 1,
                title: episode_title.to_string(),
                ..Episode::default()
            };
            self.store
                .save_episode(&mut episode)
                .await
                .expect("episode");
            self.store
                .apply_episode_metadata(
                    &episode.id,
                    &EpisodeUpdate {
                        title: episode_title.to_string(),
                        air_date: "2008-01-20".to_string(),
                        ..EpisodeUpdate::default()
                    },
                )
                .await
                .expect("episode metadata");
            self.file(
                library,
                OWNER_EPISODE,
                &episode.id,
                &format!("{title}/{episode_title}.mkv"),
            )
            .await;
            episodes.push(episode);
        }
        (series, episodes)
    }

    pub(crate) async fn search(&self, mut q: Query) -> Page {
        if q.limit == 0 {
            q.limit = 50;
        }
        if !q.scope.all && q.scope.libraries.is_empty() {
            q.scope.all = true;
        }
        self.index
            .search(&q)
            .await
            .unwrap_or_else(|e| panic!("Search({:?}): {e}", q.text))
    }

    pub(crate) async fn want_titles(&self, q: &str, want: &[&str]) {
        let page = self.search(Query::text(q)).await;
        let got = titles(&page);
        let want: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
        assert_eq!(got, want, "search {q:?}");
    }
}

impl Query {
    /// A query for `text` with every other field default.
    pub(crate) fn text(text: &str) -> Query {
        Query {
            text: text.to_string(),
            ..Query::default()
        }
    }
}

pub(crate) fn titles(page: &Page) -> Vec<String> {
    page.hits.iter().map(|h| h.title.clone()).collect()
}

/// Lists hits as `title@library`, or `title@discovery`.
pub(crate) fn described(page: &Page) -> Vec<String> {
    page.hits
        .iter()
        .map(|h| {
            let where_ = if h.discovery {
                "discovery".to_string()
            } else {
                h.library_name.clone()
            };
            format!("{}@{}", h.title, where_)
        })
        .collect()
}

// --- index_test.go -----------------------------------------------------------

#[tokio::test]
async fn visibility() {
    let e = new_env().await;
    let films = e.library("Films", KIND_MOVIES).await;

    // A title without metadata is found by the name its library shows, and stays when its status changes.
    let movie = e.unmatched_movie(&films, "Heat", 1995).await;
    e.want_titles("heat", &["Heat"]).await;
    e.store
        .set_match_status(&movie.id, MATCH_MANUAL)
        .await
        .expect("match status");
    e.want_titles("heat", &["Heat"]).await;

    // A title with no live file is hidden, and comes back with its file.
    let files = e.store.list_movie_files(&movie.id).await.expect("files");
    assert_eq!(files.len(), 1, "files = {files:?}");
    e.store
        .mark_file_removed(&files[0].id, Timestamp::now())
        .await
        .expect("removed");
    e.want_titles("heat", &[]).await;
    e.store
        .mark_file_restored(&files[0].id)
        .await
        .expect("restored");
    e.want_titles("heat", &["Heat"]).await;

    // A metadata refresh is visible at once.
    e.store
        .apply_movie_metadata(
            &movie.id,
            &MovieUpdate {
                title: "Heat (Director's Cut)".to_string(),
                sort_title: "heat".to_string(),
                year: 1995,
                ..MovieUpdate::default()
            },
        )
        .await
        .expect("apply");
    e.want_titles("director", &["Heat (Director's Cut)"]).await;

    // Purging the removed file deletes the movie and its entry.
    e.store
        .mark_file_removed(&files[0].id, Timestamp(10))
        .await
        .expect("removed");
    let purged = e
        .store
        .purge_removed(&films.id, Timestamp::now())
        .await
        .expect("purge");
    assert_eq!(purged, 1, "PurgeRemoved");
    let row =
        e.db.query("SELECT COUNT(*) AS n FROM search_docs WHERE kind = 'movie'")
            .fetch_one(e.db.db())
            .await
            .expect("count");
    assert_eq!(
        row.get::<i64>("n").expect("n"),
        0,
        "movie entries after purge"
    );
}

/// Series and episodes without metadata are found too. The scanner gives a new episode no title, so
/// its number and its series find it.
#[tokio::test]
async fn a_series_without_metadata_is_found() {
    let e = new_env().await;
    let shows = e.library("Shows", KIND_SHOWS).await;
    let mut series = Series {
        library_id: shows.id.clone(),
        title: "Home Videos".to_string(),
        sort_title: "home videos".to_string(),
        ..Series::default()
    };
    e.store.create_series(&mut series).await.expect("series");
    let mut season = Season {
        series_id: series.id.clone(),
        number: 1,
        ..Season::default()
    };
    e.store.create_season(&mut season).await.expect("season");
    let mut episode = Episode {
        season_id: season.id.clone(),
        series_id: series.id.clone(),
        number: 2,
        ..Episode::default()
    };
    e.store.save_episode(&mut episode).await.expect("episode");
    e.want_titles("home videos", &[]).await; // no file yet
    let file = e
        .file(&shows, OWNER_EPISODE, &episode.id, "Home Videos/S01E02.mkv")
        .await;
    e.want_titles("home videos", &["Home Videos"]).await;
    let page = e.search(Query::text("home videos s01e02")).await;
    let found: Vec<&str> = page.hits.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(found, vec![episode.id.as_str()]);
    e.store
        .mark_file_removed(&file.id, Timestamp::now())
        .await
        .expect("removed");
    e.want_titles("home videos", &[]).await;
    e.want_titles("home videos s01e02", &[]).await;
}

/// A title without metadata is found only by a user who may see its library.
#[tokio::test]
async fn a_title_without_metadata_keeps_to_its_library() {
    let e = new_env().await;
    let kids = e.library("Kids", KIND_MOVIES).await;
    let adults = e.library("Adults", KIND_MOVIES).await;
    e.unmatched_movie(&adults, "Track Test", 2021).await;
    for (library, want) in [(&adults, vec!["Track Test@Adults"]), (&kids, vec![])] {
        let page = e
            .search(Query {
                scope: Scope {
                    all: false,
                    libraries: vec![library.id.clone()],
                },
                ..Query::text("track test")
            })
            .await;
        assert_eq!(described(&page), want, "a user of {}", library.name);
    }
}

/// An outside title says which library title without metadata has its kind, name and year, and only
/// to a user who may see that library.
#[tokio::test]
async fn an_outside_title_names_its_namesake() {
    let e = new_env().await;
    let outside = |provider_id: &str, title: &str, year: i64| TitleMetadata {
        provider_id: provider_id.to_string(),
        title: title.to_string(),
        year,
        ..TitleMetadata::default()
    };
    let raw = e.library("Raw", KIND_MOVIES).await;
    let films = e.library("Films", KIND_MOVIES).await;
    let shows = e.library("Shows", KIND_SHOWS).await;
    let in_raw = e.unmatched_movie(&raw, "Amelie", 2001).await;
    let in_films = e.unmatched_movie(&films, "AMÉLIE!", 2001).await;
    e.unmatched_movie(&films, "Other Year", 1984).await;
    e.unmatched_movie(&films, "Series Here", 2010).await;
    e.unmatched_movie(&films, "No Year", 0).await;
    e.unmatched_movie(&films, "Year Outside Only", 0).await;
    let mut no_file = Movie {
        library_id: films.id.clone(),
        title: "No File".to_string(),
        year: 2010,
        ..Movie::default()
    };
    e.store.create_movie(&mut no_file).await.expect("movie");
    let known = e.movie(&films, "Known", 2010, MovieUpdate::default()).await;
    let other = e.title_row(outside("1", "Known", 2010)).await;
    e.link(OWNER_MOVIE, &known.id, &other).await;

    let amelie = e.title_row(outside("2", "Amélie", 2001)).await;
    let mut ids = vec![amelie.clone()];
    ids.push(e.title_row(outside("3", "Other Year", 2021)).await);
    let series = TitleMetadata {
        kind: moss_catalog::TITLE_SERIES.to_string(),
        ..outside("4", "Series Here", 2010)
    };
    ids.push(e.title_row(series).await);
    ids.push(e.title_row(outside("5", "No Year", 0)).await);
    ids.push(e.title_row(outside("6", "Year Outside Only", 2010)).await);
    ids.push(e.title_row(outside("7", "No File", 2010)).await);
    ids.push(e.title_row(outside("8", "Known", 2010)).await);

    let sees = |libraries: &[&Library]| Scope {
        all: false,
        libraries: libraries.iter().map(|l| l.id.clone()).collect(),
    };
    let everything = Scope {
        all: true,
        libraries: Vec::new(),
    };
    for (scope, want) in [
        (&everything, Some((&in_films, "Films"))), // two copies: the first library by name
        (&sees(&[&raw, &films]), Some((&in_films, "Films"))),
        (&sees(&[&raw]), Some((&in_raw, "Raw"))),
        (&sees(&[&shows]), None),
        (&sees(&[]), None),
    ] {
        let want = want.map(|(m, library)| (m.id.clone(), library.to_string()));
        let name = |h: &Hit| {
            let n = h.namesake.as_ref()?;
            Some((n.id.clone(), n.library_name.clone()))
        };
        let online = e.index.hits_for(&ids, scope).await.expect("hits");
        assert_eq!(online.len(), ids.len());
        for h in &online {
            let want = want.clone().filter(|_| h.id == amelie);
            assert_eq!(name(h), want, "{} online, {scope:?}", h.title);
        }
        let query = Query {
            scope: scope.clone(),
            limit: 50,
            ..Query::text("amelie")
        };
        let page = e.index.search(&query).await.expect("search");
        for h in &page.hits {
            let want = want.clone().filter(|_| h.discovery);
            assert_eq!(name(h), want, "{} in the catalog, {scope:?}", h.title);
        }
        assert!(page.hits.iter().any(|h| h.id == amelie), "{scope:?}");
    }
}

/// An index of version 4, which hid titles without metadata, is built again from the catalog.
#[tokio::test]
async fn an_older_index_is_rebuilt() {
    let e = new_env().await;
    let films = e.library("Films", KIND_MOVIES).await;
    e.unmatched_movie(&films, "Track Test", 2021).await;
    e.movie(&films, "Heat", 1995, MovieUpdate::default()).await;
    for statement in [
        "UPDATE search_docs SET searchable = 0 WHERE title = 'Track Test'",
        "UPDATE search_meta SET value = '4' WHERE key = 'schema_version'",
    ] {
        e.db.db().execute(statement).await.expect("old index");
    }
    e.want_titles("track test", &[]).await;
    assert!(e.index.ensure_schema().await.expect("schema"), "rebuilt");
    e.want_titles("track test", &["Track Test"]).await;
    e.want_titles("heat", &["Heat"]).await;
    assert!(!e.index.ensure_schema().await.expect("schema"), "once only");
}

/// Covers the per-library `?q=` on the index (task 13.6): alphabetical pages,
/// unmatched titles included, folding the same on both drivers.
#[tokio::test]
async fn library_title_search() {
    let e = new_env().await;
    let films = e.library("Films", KIND_MOVIES).await;
    let other = e.library("Other", KIND_MOVIES).await;
    e.movie(&films, "Amélie", 2001, MovieUpdate::default())
        .await;
    e.unmatched_movie(&films, "Amelia", 2009).await;
    e.movie(&films, "Batman", 1989, MovieUpdate::default())
        .await;
    e.movie(&other, "Amélie", 2001, MovieUpdate::default())
        .await;

    async fn list(e: &Env, films: &Library, q: &str) -> Vec<String> {
        let rows = e
            .store
            .list_movies_page(&MovieQuery {
                library_id: films.id.clone(),
                search: q.to_string(),
                limit: 10,
                ..MovieQuery::default()
            })
            .await
            .expect("list");
        rows.iter().map(|r| r.movie.title.clone()).collect()
    }
    assert_eq!(
        list(&e, &films, "AME").await,
        vec!["Amelia", "Amélie"],
        "?q=AME"
    );
    assert_eq!(
        list(&e, &films, "amelie").await,
        vec!["Amélie"],
        "?q=amelie"
    );
    assert_eq!(
        list(&e, &films, "!!!").await,
        Vec::<String>::new(),
        "?q=!!!"
    );

    let shows = e.library("Shows", KIND_SHOWS).await;
    e.series(&shows, "Mad Men", 2007, &["Smoke Gets in Your Eyes"])
        .await;
    let rows = e
        .store
        .list_series_page(&SeriesQuery {
            library_id: shows.id.clone(),
            search: "mad".to_string(),
            limit: 10,
            ..SeriesQuery::default()
        })
        .await
        .expect("list series");
    assert_eq!(rows.len(), 1, "series ?q=mad = {rows:?}");
    assert_eq!(rows[0].series.title, "Mad Men");
}

/// "from" and "the" are in almost every description. They find a title by its
/// name and never by its description.
#[tokio::test]
async fn a_common_word_matches_names_only() {
    let e = new_env().await;
    let films = e.library("Films", KIND_MOVIES).await;
    let about = |overview: &str| MovieUpdate {
        overview: overview.to_string(),
        ..MovieUpdate::default()
    };
    e.movie(
        &films,
        "Rear Window",
        1954,
        about("He spies from his window on the murderer."),
    )
    .await;
    e.movie(
        &films,
        "Letters from Home",
        1990,
        about("A soldier writes."),
    )
    .await;
    let shows = e.library("Shows", KIND_SHOWS).await;
    e.series(&shows, "From", 2022, &["Long Day's Journey"])
        .await;
    e.series(&shows, "Dark", 2017, &["Secrets"]).await;

    e.want_titles("from", &["From", "Letters from Home"]).await;
    e.want_titles("fro", &["From", "Letters from Home"]).await;
    e.want_titles("the", &[]).await;
    e.want_titles("his on the", &[]).await;
    // Beside a telling word it is not needed, and not marked.
    e.want_titles("murderer he spies on", &["Rear Window"])
        .await;
    let page = e.search(Query::text("murderer he spies on")).await;
    let marked: Vec<&str> = page.hits[0]
        .snippet
        .iter()
        .flatten()
        .filter(|s| s.r#match)
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(marked, ["spies", "murderer"]);
    // It still names the series of an episode.
    e.want_titles("from s01e01", &["Long Day's Journey"]).await;
}

/// A title and its year, as people type them, find the title in a library.
/// A number that is part of the title stays part of it.
#[tokio::test]
async fn a_title_with_its_year_is_found_in_the_library() {
    let e = new_env().await;
    let films = e.library("Films", KIND_MOVIES).await;
    for (title, year) in [
        ("Home Alone", 1990),
        ("Home Alone 2: Lost in New York", 1992),
        ("La Jetée", 1962),
        ("It", 2017),
        ("Blade Runner 2049", 2017),
        ("1917", 2019),
        ("2012", 2009),
        ("Wonder Woman 1984", 2020),
    ] {
        e.movie(&films, title, year, MovieUpdate::default()).await;
    }
    for (query, want) in [
        ("home alone 1990", "Home Alone"),
        ("home alone (1990)", "Home Alone"),
        ("home alone 1992", "Home Alone 2: Lost in New York"),
        ("la jetée 1962", "La Jetée"),
        ("it 2017", "It"),
        ("blade runner 2049", "Blade Runner 2049"),
        ("blade runner 2049 2017", "Blade Runner 2049"),
        ("1917", "1917"),
        ("1917 2019", "1917"),
        ("2012", "2012"),
        ("wonder woman 1984", "Wonder Woman 1984"),
    ] {
        e.want_titles(query, &[want]).await;
    }
}

// --- discovery_test.go -------------------------------------------------------

impl Env {
    /// Stores a `titles_metadata` row and returns its id.
    pub(crate) async fn title_row(&self, mut t: TitleMetadata) -> String {
        if t.provider.is_empty() {
            t.provider = "tmdb".to_string();
        }
        if t.kind.is_empty() {
            t.kind = moss_catalog::TITLE_MOVIE.to_string();
        }
        t.detailed = true;
        self.store
            .upsert_title_metadata(&mut t)
            .await
            .expect("title row");
        t.id
    }

    pub(crate) async fn link(&self, owner_kind: &str, owner_id: &str, metadata_id: &str) {
        self.store
            .link_metadata(owner_kind, owner_id, metadata_id, &[])
            .await
            .expect("link");
    }
}

/// Decision Q1a: stored metadata of titles no visible library holds is
/// searchable, ranks after the owned hits of its tier, and a title held by a
/// visible library appears once, as that library's hit.
#[tokio::test]
async fn discovery() {
    let e = new_env().await;
    let kids = e.library("Kids", KIND_MOVIES).await;
    let adults = e.library("Adults", KIND_MOVIES).await;
    let dune = e.movie(&adults, "Dune", 2021, MovieUpdate::default()).await;
    let dune_row = e
        .title_row(TitleMetadata {
            provider_id: "438631".to_string(),
            title: "Dune".to_string(),
            year: 2021,
            original_language: "en".to_string(),
            aliases: vec![
                moss_catalog::TitleAlias {
                    country: "US".to_string(),
                    text: "Dune: Part One".to_string(),
                    ..moss_catalog::TitleAlias::default()
                },
                moss_catalog::TitleAlias {
                    language: "fr".to_string(),
                    text: "Dune : Première partie".to_string(),
                    ..moss_catalog::TitleAlias::default()
                },
            ],
            ..TitleMetadata::default()
        })
        .await;
    e.link(OWNER_MOVIE, &dune.id, &dune_row).await;
    e.title_row(TitleMetadata {
        provider_id: "841".to_string(),
        title: "Dune".to_string(),
        year: 1984,
        poster_url: "https://img.example/dune84.jpg".to_string(),
        ..TitleMetadata::default()
    })
    .await;
    e.title_row(TitleMetadata {
        provider_id: "693134".to_string(),
        title: "Dune: Part Two".to_string(),
        year: 2024,
        ..TitleMetadata::default()
    })
    .await;
    e.title_row(TitleMetadata {
        kind: moss_catalog::TITLE_SERIES.to_string(),
        provider_id: "90228".to_string(),
        title: "Dune: Prophecy".to_string(),
        year: 2024,
        ..TitleMetadata::default()
    })
    .await;

    async fn run(e: &Env, mut q: Query) -> Vec<String> {
        if q.limit == 0 {
            q.limit = 50;
        }
        let page = e.index.search(&q).await.expect("search");
        described(&page)
    }
    let all = Scope {
        all: true,
        libraries: Vec::new(),
    };
    let kids_only = Scope {
        all: false,
        libraries: vec![kids.id.clone()],
    };

    // Owned before discovery within a tier; the linked row is not repeated.
    assert_eq!(
        run(
            &e,
            Query {
                text: "dune".to_string(),
                scope: all.clone(),
                ..Query::default()
            }
        )
        .await,
        vec![
            "Dune@Adults",
            "Dune@discovery",
            "Dune: Part Two@discovery",
            "Dune: Prophecy@discovery"
        ],
        "admin dune"
    );
    // A row held only by a hidden library is a plain discovery hit.
    assert_eq!(
        run(
            &e,
            Query {
                text: "dune".to_string(),
                scope: kids_only.clone(),
                ..Query::default()
            }
        )
        .await,
        vec![
            "Dune@discovery",
            "Dune@discovery",
            "Dune: Part Two@discovery",
            "Dune: Prophecy@discovery"
        ],
        "kids dune"
    );
    let page = e
        .index
        .search(&Query {
            text: "dune".to_string(),
            scope: kids_only.clone(),
            limit: 50,
            ..Query::default()
        })
        .await
        .expect("search");
    for h in &page.hits {
        assert!(
            h.library_id.is_empty()
                && h.library_name.is_empty()
                && h.provider == "tmdb"
                && !h.provider_id.is_empty(),
            "discovery hit claims a library or lacks its provider: {h:?}"
        );
        if h.provider_id == "841" {
            assert_eq!(h.poster_url, "https://img.example/dune84.jpg");
        }
    }
    // Discovery follows the kind filter, and a library filter names owned
    // titles only.
    assert_eq!(
        run(
            &e,
            Query {
                text: "dune".to_string(),
                scope: all.clone(),
                kinds: Some(vec![KIND_SERIES.to_string()]),
                ..Query::default()
            }
        )
        .await,
        vec!["Dune: Prophecy@discovery"],
        "series dune"
    );
    assert_eq!(
        run(
            &e,
            Query {
                text: "dune".to_string(),
                scope: all.clone(),
                library_id: adults.id.clone(),
                ..Query::default()
            }
        )
        .await,
        vec!["Dune@Adults"],
        "library dune"
    );
    // No grants at all: discovery hits only, which any user may see.
    assert_eq!(
        run(
            &e,
            Query {
                text: "dune".to_string(),
                scope: Scope::default(),
                ..Query::default()
            }
        )
        .await,
        vec![
            "Dune@discovery",
            "Dune@discovery",
            "Dune: Part Two@discovery",
            "Dune: Prophecy@discovery"
        ],
        "no-grant dune"
    );

    // Aliases (decision Q19): alternative titles of the configured countries
    // and translations in the configured languages reach the owned entry.
    assert_eq!(
        run(
            &e,
            Query {
                text: "part one".to_string(),
                scope: all.clone(),
                ..Query::default()
            }
        )
        .await,
        vec!["Dune@Adults"],
        "part one"
    );
    let page = e
        .index
        .search(&Query {
            text: "part one".to_string(),
            scope: all.clone(),
            limit: 5,
            ..Query::default()
        })
        .await
        .expect("search");
    if page.hits.len() == 1 {
        assert_eq!(page.hits[0].matched, FIELD_ALIAS, "part one matched");
    }
    assert!(
        run(
            &e,
            Query {
                text: "premiere".to_string(),
                scope: all.clone(),
                ..Query::default()
            }
        )
        .await
        .is_empty(),
        "French alias indexed without being configured"
    );
    e.index.set_alias_filter(&["fr".to_string()], &[]);
    e.index.rebuild(None).await.expect("rebuild");
    assert_eq!(
        run(
            &e,
            Query {
                text: "premiere partie".to_string(),
                scope: all.clone(),
                ..Query::default()
            }
        )
        .await,
        vec!["Dune@Adults"],
        "premiere partie"
    );

    // Paging walks owned and discovery hits once each.
    let mut walked: Vec<String> = Vec::new();
    let mut after: Option<Cursor> = None;
    for _ in 0..10 {
        let page = e
            .index
            .search(&Query {
                text: "dune".to_string(),
                scope: all.clone(),
                after: after.clone(),
                limit: 1,
                ..Query::default()
            })
            .await
            .expect("search");
        walked.extend(described(&page));
        match page.next {
            None => break,
            Some(next) => after = Some(next),
        }
    }
    assert_eq!(
        walked,
        vec![
            "Dune@Adults",
            "Dune@discovery",
            "Dune: Part Two@discovery",
            "Dune: Prophecy@discovery"
        ],
        "paged"
    );

    // Unlinking the owned movie makes its row a discovery hit for everyone.
    e.link(OWNER_MOVIE, &dune.id, "").await;
    assert_eq!(
        run(
            &e,
            Query {
                text: "dune 2021".to_string(),
                scope: all.clone(),
                ..Query::default()
            }
        )
        .await,
        vec!["Dune@Adults", "Dune@discovery"],
        "after unlink"
    );
}
