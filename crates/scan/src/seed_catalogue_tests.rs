//! The base seed's library matched with no real metadata key: the files are
//! named as `scripts/dev/seed-media.mjs` lays them out (`seed_tree.txt`), the
//! scan adds them, and the metadata service, with the real TMDB and TVDB
//! clients, asks the kownip-mocks fake loaded with `seed/base/catalogue`.
//!
//! `seed_tree.txt` is the `full` set's tree. After a change to the catalogue
//! or the naming, make it again from the checkout's root with
//! `node --input-type=module -e "import {plan, loadManifest, loadCatalogue} from './scripts/dev/seed-media.mjs'; for (const l of plan(loadManifest(), loadCatalogue(), 'full').links) console.log(l.rel)" > crates/scan/src/seed_tree.txt`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kownip_mocks::tmdb::{Catalogue, Generate, Server, Slot, Title};
use moss_metadata::{normalize_title, Choice, Outcome, Routing, Service, ServiceConfig};
use moss_platform::secrets::Secret;
use tokio_util::sync::CancellationToken;

use crate::testing::Fixture;

const TREE: &str = include_str!("seed_tree.txt");

/// The film on disk that no record describes (`catalogue/unmatched.json`).
const UNMATCHED: &str = "Nobody Filed This One";

fn seed_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../seed/base/catalogue")
}

fn catalogue() -> Catalogue {
    Catalogue::with_layers(&[seed_dir()]).expect("seed catalogue")
}

/// The library files under `top` (`Movies` or `Shows`), relative to it.
fn tree(top: &str) -> Vec<&'static str> {
    TREE.lines()
        .filter_map(|line| line.strip_prefix(top)?.strip_prefix('/'))
        .collect()
}

/// A scanned library of the seed's `top` folder and a metadata service that
/// asks the fake, routed by `choice`.
struct Seeded {
    fake: Server,
    fixture: Fixture,
    service: Service,
    data: tempfile::TempDir,
}

impl Seeded {
    async fn new(top: &str, choice: Choice) -> Seeded {
        let fake = Server::with_catalogue(catalogue()).await;
        let fixture = if top == "Movies" {
            Fixture::movies().await
        } else {
            Fixture::shows().await
        };
        for rel in tree(top) {
            fixture.write(rel, &format!("video-{rel}"));
        }
        fixture.scan().await;

        // Any key opens the fake; none is a real one.
        let tmdb = Arc::new(
            moss_metadata::tmdb::Client::new(moss_metadata::tmdb::Config {
                api_key: Secret::new("not-a-real-key"),
                base_url: fake.url().to_string(),
                ..moss_metadata::tmdb::Config::default()
            })
            .expect("tmdb client"),
        );
        let tvdb = Arc::new(
            moss_metadata::tvdb::Client::new(moss_metadata::tvdb::Config {
                api_key: Secret::new("not-a-real-key"),
                base_url: fake.tvdb_url(),
                ..moss_metadata::tvdb::Config::default()
            })
            .expect("tvdb client"),
        );
        let data = tempfile::tempdir().expect("data dir");
        // Wired as the app wires it: both providers, the routing, TVDB's guide.
        let service = Service::new(
            Arc::clone(&fixture.store) as Arc<dyn moss_metadata::Store>,
            vec![
                tmdb as Arc<dyn moss_metadata::Provider>,
                Arc::clone(&tvdb) as Arc<dyn moss_metadata::Provider>,
            ],
            ServiceConfig {
                data_dir: data.path().to_string_lossy().into_owned(),
                ..ServiceConfig::default()
            },
        )
        .expect("service")
        .with_routing(Routing::new(choice))
        .with_guide_provider(tvdb as Arc<dyn moss_metadata::GuideProvider>);
        Seeded {
            fake,
            fixture,
            service,
            data,
        }
    }

    /// The poster moss stored for a library row, as `(source URL, path under
    /// the data dir, bytes)`.
    async fn poster(
        &self,
        owner_kind: &'static str,
        id: &str,
        metadata_id: &str,
    ) -> Option<(String, String, Vec<u8>)> {
        let (kind, owner) = moss_catalog::image_owner::art_owner(owner_kind, id, Some(metadata_id));
        let images = self
            .service
            .store()
            .list_images(kind, &owner)
            .await
            .expect("images");
        let poster = images
            .into_iter()
            .find(|image| image.kind == moss_catalog::IMAGE_POSTER)?;
        let bytes = std::fs::read(self.data.path().join(&poster.file_path)).expect("poster file");
        Some((poster.source_url, poster.file_path, bytes))
    }

    /// The TMDB id moss stored for a library row.
    async fn tmdb_id(&self, owner_kind: &str, id: &str) -> i64 {
        let ids = self
            .service
            .store()
            .external_ids(owner_kind, id)
            .await
            .expect("external ids");
        ids.get("tmdb").and_then(|id| id.parse().ok()).unwrap_or(0)
    }
}

/// The bytes a record's file poster has.
fn file_bytes(file: &str) -> Vec<u8> {
    std::fs::read(seed_dir().join("images").join(file)).expect("seed image")
}

/// A PNG's width and height.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
    let word = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().expect("4 bytes"));
    (word(16), word(20))
}

/// Checks the poster moss stored against the record's poster slot: the
/// file's bytes, the image the fake made, or none for an error status or no
/// slot.
fn check_poster(title: &Title, poster: Option<&(String, String, Vec<u8>)>) {
    let name = &title.title;
    match (&title.images.poster, poster) {
        (Some(Slot::File { file, .. }), Some((_, _, bytes))) => {
            assert!(*bytes == file_bytes(file), "{name}: poster is not {file}");
        }
        (
            Some(Slot::Generate {
                generate: Generate::Huge,
                width,
                height,
            }),
            Some((_, _, bytes)),
        ) => {
            assert_eq!(png_size(bytes), (*width, *height), "{name}");
            assert!(bytes.len() > 15_000_000, "{name}: {} bytes", bytes.len());
        }
        (Some(Slot::Status { .. }) | None, None) => {}
        (slot, poster) => panic!(
            "{name}: slot {slot:?} but poster {:?}",
            poster.map(|(url, _, bytes)| (url, bytes.len()))
        ),
    }
}

/// Every seed film is found by the name its folder has, with the right
/// record (Echo by its year), its runtime, its year or none, and its poster;
/// the film no record describes stays unmatched. The poster that answers 404
/// and the film with no art at all match and have no poster, and the broken
/// poster is asked for once. The huge poster is stored and resizes. The
/// title whose record changes shows the change on the next refresh.
#[tokio::test]
async fn every_seed_film_matches_by_its_library_name() {
    // TMDB answers for films unless the administrator picks TVDB.
    films_match(Choice::default()).await;
}

/// The same through TVDB, by its own ids.
#[tokio::test]
async fn every_seed_film_matches_through_tvdb() {
    films_match(Choice::Tvdb).await;
}

async fn films_match(choice: Choice) {
    let seeded = Seeded::new("Movies", choice).await;
    let catalogue = catalogue();
    let store = &seeded.fixture.store;
    let library = &seeded.fixture.lib.id;
    let token = CancellationToken::new();

    let scanned = store.list_movies(library).await.expect("movies");
    let names: BTreeMap<String, (String, i64)> = scanned
        .iter()
        .map(|m| (m.id.clone(), (m.title.clone(), m.year)))
        .collect();
    let mut matched = BTreeSet::new();
    for movie in &scanned {
        let (outcome, error) = seeded.service.refresh_movie(&movie.id, &token).await;
        assert!(error.is_none(), "{:?}: {error:?}", movie.title);
        if movie.title == UNMATCHED {
            assert_eq!(outcome, Some(Outcome::Unmatched));
            continue;
        }
        assert_eq!(
            outcome,
            Some(Outcome::Matched),
            "{:?} {}",
            movie.title,
            movie.year
        );
        let id = seeded.tmdb_id(moss_catalog::OWNER_MOVIE, &movie.id).await;
        assert!(matched.insert(id), "two films matched {id}");
    }
    let films: BTreeSet<i64> = catalogue
        .titles()
        .iter()
        .filter(|t| t.from_catalogue && t.kind == "movie")
        .map(|t| t.id)
        .collect();
    assert_eq!(matched, films, "every seed film, each once");

    for movie in store.list_movies(library).await.expect("movies") {
        let poster = seeded
            .poster(moss_catalog::OWNER_MOVIE, &movie.id, &movie.metadata_id)
            .await;
        let (folder_title, folder_year) = &names[&movie.id];
        if *folder_title == UNMATCHED {
            assert_eq!(movie.match_status, moss_catalog::MATCH_UNMATCHED);
            assert!(poster.is_none());
            continue;
        }
        let id = seeded.tmdb_id(moss_catalog::OWNER_MOVIE, &movie.id).await;
        let record = catalogue.find("movie", id).expect("record");
        // The record the folder names, not another of the same name.
        assert_eq!(
            normalize_title(folder_title),
            normalize_title(&record.title)
        );
        let year: i64 = record.date.get(..4).map_or(0, |y| y.parse().expect("year"));
        assert_eq!((*folder_year, movie.year), (year, year), "{}", record.title);
        assert_eq!(movie.match_status, moss_catalog::MATCH_MATCHED);
        assert_eq!(movie.title, record.title);
        assert_eq!(movie.release_date, record.date, "{}", record.title);
        assert_eq!(
            movie.runtime_s,
            record.runtime.expect("runtime") * 60,
            "{}",
            record.title
        );
        assert_eq!(movie.overview, record.overview, "{}", record.title);
        check_poster(record, poster.as_ref());

        if record.case == "huge-poster" {
            let (_, rel, _) = poster.as_ref().expect("huge poster");
            let path = seeded.data.path().join(rel);
            let stamp =
                moss_catalog::image_sizes::Stamp::of(&std::fs::metadata(&path).expect("stat"));
            let smaller = moss_catalog::image_sizes::variant(seeded.data.path(), rel, stamp, 320)
                .await
                .expect("resize")
                .expect("a smaller copy");
            assert_eq!(smaller.content_type, "image/jpeg");
            assert!(!smaller.bytes.is_empty());
        }
    }
    // A broken poster is one request a refresh, not a retry storm.
    assert_eq!(seeded.fake.calls_containing("status-404"), 1);

    // The record changes, and the next refresh shows it.
    let draft = catalogue.title_by_case("metadata-changes").expect("case");
    let final_version = draft.changed.as_deref().expect("changes_to");
    let row = store
        .list_movies(library)
        .await
        .expect("movies")
        .into_iter()
        .find(|m| m.title == draft.title)
        .expect("draft row");
    let before = seeded
        .poster(moss_catalog::OWNER_MOVIE, &row.id, &row.metadata_id)
        .await
        .expect("first poster");
    seeded.fake.change("movie", draft.id).expect("change");
    let (outcome, error) = seeded.service.refresh_movie(&row.id, &token).await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(outcome, Some(Outcome::Matched));
    let changed = store.get_movie(&row.id).await.expect("movie");
    assert_eq!(changed.title, "Final Title");
    assert_eq!(changed.overview, final_version.overview);
    assert_eq!(changed.runtime_s, 120);
    assert_eq!(
        changed.genres,
        vec!["Drama".to_string(), "Mystery".to_string()]
    );
    let after = seeded
        .poster(moss_catalog::OWNER_MOVIE, &changed.id, &changed.metadata_id)
        .await
        .expect("new poster");
    assert_ne!(after.0, before.0, "the poster has a new source");
    check_poster(final_version, Some(&after));
}

/// Pioneer One and the made-up shows are found by their folder names and
/// get their posters, episode titles and runtimes, whichever provider
/// answers for series: TMDB (moss's default) or TVDB (by its own ids).
#[tokio::test]
async fn seed_shows_match_by_their_library_names() {
    let catalogue = catalogue();
    for choice in [Choice::Tmdb, Choice::Tvdb] {
        let seeded = Seeded::new("Shows", choice).await;
        let store = &seeded.fixture.store;
        let token = CancellationToken::new();
        let scanned = store
            .list_series(&seeded.fixture.lib.id)
            .await
            .expect("series");
        let mut matched = BTreeSet::new();
        for series in &scanned {
            let (outcome, error) = seeded.service.refresh_series(&series.id, &token).await;
            assert!(error.is_none(), "{choice:?} {:?}: {error:?}", series.title);
            assert_eq!(
                outcome,
                Some(Outcome::Matched),
                "{choice:?} {:?}",
                series.title
            );
            let id = seeded.tmdb_id(moss_catalog::OWNER_SERIES, &series.id).await;
            assert!(matched.insert(id), "{choice:?}: two series matched {id}");
            let record = catalogue.find("tv", id).expect("record");
            assert_eq!(
                normalize_title(&series.title),
                normalize_title(&record.title)
            );

            let series = store.get_series(&series.id).await.expect("series");
            assert_eq!(series.match_status, moss_catalog::MATCH_MATCHED);
            let poster = seeded
                .poster(moss_catalog::OWNER_SERIES, &series.id, &series.metadata_id)
                .await;
            check_poster(record, poster.as_ref());

            // Each episode of the record, in its season, with its title and
            // runtime (Pioneer One S01E04 says 34 minutes: moss keeps what the
            // provider says), and a file for each the tree holds.
            let seasons = store.list_seasons(&series.id).await.expect("seasons");
            for (number, episodes) in &record.seasons {
                let season = seasons
                    .iter()
                    .find(|s| s.number == *number)
                    .unwrap_or_else(|| panic!("{choice:?} {}: no season {number}", record.title));
                let rows = store.list_episodes(&season.id).await.expect("episodes");
                for episode in episodes {
                    let row = rows
                        .iter()
                        .find(|e| e.number == episode.number)
                        .unwrap_or_else(|| {
                            panic!(
                                "{choice:?} {} S{number}E{}: no row",
                                record.title, episode.number
                            )
                        });
                    let place = format!("{choice:?} {} S{number}E{}", record.title, episode.number);
                    assert_eq!(row.title, episode.name, "{place}");
                    assert_eq!(
                        row.runtime_s,
                        episode.runtime.expect("runtime") * 60,
                        "{place}"
                    );
                    assert_eq!(row.match_status, moss_catalog::MATCH_MATCHED, "{place}");
                }
            }
        }
        let shows: BTreeSet<i64> = catalogue
            .titles()
            .iter()
            .filter(|t| t.from_catalogue && t.kind == "tv")
            .map(|t| t.id)
            .collect();
        assert_eq!(matched, shows, "{choice:?}: every seed show, each once");

        // Pioneer One's six episodes all have their file; the season the tree
        // leaves out (Gap Year's second) has rows and no files.
        for (id, season, with_files) in [
            (33050, 1, true),
            (990000213, 2, false),
            (990000212, 0, true),
        ] {
            let record = catalogue.find("tv", id).expect("record");
            let series = scanned
                .iter()
                .find(|s| normalize_title(&s.title) == normalize_title(&record.title))
                .expect("series");
            let seasons = store.list_seasons(&series.id).await.expect("seasons");
            let season = seasons.iter().find(|s| s.number == season).expect("season");
            for episode in store.list_episodes(&season.id).await.expect("episodes") {
                assert_eq!(
                    episode.has_file, with_files,
                    "{choice:?} {} {}",
                    series.title, episode.number
                );
            }
        }

        absolute_numbered_files_own_their_episodes(&seeded, &scanned, choice).await;
    }
}

/// Star Courier Rin's files are named by absolute number in season folders
/// (`Season 2/Star Courier Rin - 005 - Express Delivery.mkv` is S02E01):
/// each file belongs to the guide episode of that absolute number, and the
/// series has no other episode rows.
async fn absolute_numbered_files_own_their_episodes(
    seeded: &Seeded,
    scanned: &[moss_catalog::Series],
    choice: Choice,
) {
    let catalogue = catalogue();
    let record = catalogue
        .title_by_case("absolute-numbering")
        .expect("absolute-numbering case");
    let store = &seeded.fixture.store;
    let series = scanned
        .iter()
        .find(|s| normalize_title(&s.title) == normalize_title(&record.title))
        .expect("series");
    let mut rows = 0;
    for season in store.list_seasons(&series.id).await.expect("seasons") {
        for row in store.list_episodes(&season.id).await.expect("episodes") {
            rows += 1;
            let place = format!(
                "{choice:?} {} S{}E{}",
                record.title, season.number, row.number
            );
            let episode = record
                .seasons
                .get(&season.number)
                .and_then(|episodes| episodes.iter().find(|e| e.number == row.number))
                .unwrap_or_else(|| panic!("{place}: no guide episode"));
            assert_eq!(row.match_status, moss_catalog::MATCH_MATCHED, "{place}");
            let absolute = episode.absolute.expect("absolute number");
            assert_eq!(row.absolute_number, absolute, "{place}");
            let files = store.list_episode_files(&row.id).await.expect("files");
            let names: Vec<&str> = files
                .iter()
                .map(|f| f.rel_path.rsplit('/').next().unwrap_or(""))
                .collect();
            let name = format!("{} - {absolute:03} - {}.mkv", record.title, episode.name);
            assert_eq!(names, vec![name.as_str()], "{place}");
        }
    }
    let guide: usize = record.seasons.values().map(Vec::len).sum();
    assert_eq!(rows, guide, "{choice:?}: one row per guide episode");
}
