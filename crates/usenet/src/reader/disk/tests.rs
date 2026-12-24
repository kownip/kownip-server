use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize};

use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::super::{Budget, Cache, ReaderOpts, SegmentReader};
use super::*;
use crate::layout::Layout;
use crate::nntp::{BodyOpts, Client, Received, Workload};
use crate::testkit::{self, Corpus, LoopbackServer};

const ARTICLE: usize = 10_000;
/// What an article takes in a file.
const SEALED: u64 = ARTICLE as u64 + TAG;
/// Ten articles.
const SEGMENT: u64 = 10 * SEALED;
const LIMIT: u64 = 8 * SEGMENT;

/// Small segments, no long waits between two looks, and all the time in the world for a disk
/// that a busy machine makes slow.
fn tuning() -> Tuning {
    Tuning {
        max_waiting: 1 << 30,
        min_segment: SEGMENT,
        check: Duration::from_millis(20),
        retry: Duration::from_millis(100),
        patience: Duration::from_secs(60),
        rest: Duration::from_millis(400),
    }
}

fn disk(folder: &Path, limit: u64) -> Disk {
    disk_with(folder, limit, Io::default(), tuning())
}

fn disk_with(folder: &Path, limit: u64, io: Io, tuning: Tuning) -> Disk {
    Disk::start_with(folder.to_owned(), limit, Arc::default(), io, tuning)
}

fn id(index: u64) -> Arc<str> {
    format!("a{index}@post").into()
}

fn body(index: u64) -> Bytes {
    vec![u8::try_from(index % 251).unwrap(); ARTICLE].into()
}

fn place(index: u64) -> Place {
    Place {
        file: "film".into(),
        start: index * ARTICLE as u64,
        end: (index + 1) * ARTICLE as u64,
        opening: false,
    }
}

fn offer(disk: &Disk, index: u64) {
    disk.offer(&id(index), &body(index), &place(index));
}

/// Waits for another thread, for seconds at most.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let begun = Instant::now();
    while !done() {
        assert!(begun.elapsed() < Duration::from_secs(20), "never: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Offers articles one after the other, each once the one before is written.
fn save(disk: &Disk, articles: impl IntoIterator<Item = u64>) {
    for index in articles {
        offer(disk, index);
        written(disk);
    }
}

fn written(disk: &Disk) {
    until("written", || disk.0.state().waiting == 0);
}

fn holds(disk: &Disk, index: u64) -> bool {
    disk.0.state().entries.contains_key(&id(index))
}

fn held(disk: &Disk, articles: std::ops::Range<u64>) -> Vec<u64> {
    articles.filter(|index| holds(disk, *index)).collect()
}

fn state_is(disk: &Disk, state: DiskState) {
    until(&format!("{state:?}"), || disk.stats().state == state);
}

fn files(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
        .unwrap_or_default();
    files.sort();
    files
}

fn bytes_in(folder: &Path) -> u64 {
    let size = |file: &std::path::PathBuf| file.metadata().map_or(0, |data| data.len());
    files(folder).iter().map(size).sum()
}

#[tokio::test]
async fn an_article_comes_back_as_it_was_and_nobody_else_can_read_it() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("usenet/cache");
    let disk = disk(&folder, LIMIT);
    save(&disk, 0..25);
    // Again, as two viewers' fetches may: kept once.
    save(&disk, 0..25);

    for index in 0..25 {
        let read = disk.read(&id(index), &Need::now()).await;
        assert_eq!(read, Some(body(index)), "{index}");
    }
    assert_eq!(disk.read("other@post", &Need::now()).await, None);
    let stats = disk.stats();
    assert_eq!(
        (stats.state, stats.used_bytes, stats.limit_bytes, stats.hits),
        (DiskState::On, 25 * SEALED, LIMIT, 25)
    );

    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&folder), 0o700);
    let files = files(&folder);
    assert_eq!(files.len(), 3, "ten articles in each");
    for file in files {
        assert_eq!(mode(&file), 0o600);
        let raw = std::fs::read(file).unwrap();
        // The bodies are one byte over and over.
        assert!(!raw.windows(8).any(|run| run.iter().all(|b| *b == run[0])));
    }
}

/// Over its limit the level lets go of whole segments: those no reader may reach, the least
/// recently used first, and then what the readers reach last.
#[tokio::test]
async fn a_full_level_keeps_what_a_reader_still_reaches() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(0);
    let disk = Disk::start_with(
        dir.path().join("cache"),
        LIMIT,
        Arc::clone(&cache.positions),
        Io::default(),
        tuning(),
    );
    // Nobody reads the film: the oldest goes, except what was read since.
    save(&disk, 0..80);
    assert_eq!(held(&disk, 0..80).len(), 80);
    assert!(disk.read(&id(3), &Need::now()).await.is_some());
    save(&disk, 80..81);
    assert_eq!(
        held(&disk, 0..30),
        (0..10).chain(20..30).collect::<Vec<_>>()
    );

    // A viewer at article 45: what lies behind goes first (also what was read last), then
    // what is furthest ahead.
    let cursor = cache.cursor("film".into(), 0, 0);
    let at = |index: u64| index * ARTICLE as u64;
    cursor.moved(at(45), at(46), u64::MAX);
    save(&disk, 81..120);
    let first = held(&disk, 0..120);
    assert!(first.iter().all(|index| *index >= 40), "{first:?}");
    save(&disk, 120..160);
    let kept = held(&disk, 0..160);
    assert!((45..100).all(|index| kept.contains(&index)), "{kept:?}");
    assert!(kept.contains(&159) && !kept.contains(&130), "{kept:?}");
    assert!(disk.stats().used_bytes <= LIMIT);
    until("files deleted", || {
        bytes_in(&dir.path().join("cache")) <= LIMIT
    });
}

/// After a seek the place the player left goes before the new one, also when no reader has
/// come to that yet: the rule of the memory.
#[tokio::test]
async fn a_full_level_keeps_the_new_place_of_a_seek_before_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::new(0);
    let disk = Disk::start_with(
        dir.path().join("cache"),
        LIMIT,
        Arc::clone(&cache.positions),
        Io::default(),
        tuning(),
    );
    let at = |index: u64| index * ARTICLE as u64;
    let left = cache.cursor("film".into(), 0, 0);
    save(&disk, 0..50);
    left.moved(at(0), at(160), u64::MAX);
    left.stopped(at(0));
    // 80 articles have room: 20 of the old place go, the last that its reader would reach.
    save(&disk, 100..150);
    let kept: Vec<u64> = (0..30).chain(100..150).collect();
    assert_eq!(held(&disk, 0..150), kept);
}

/// The space other programs take is given back while the process runs, all of it when too
/// little is left, and the level begins again when there is room.
#[test]
fn it_leaves_free_space_on_the_volume() {
    const TOTAL: u64 = 1 << 40;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("cache");
    // What is free beyond the reserve, without the cache's own files.
    let spare = Arc::new(AtomicU64::new(100 * LIMIT));
    let (left, seen) = (Arc::clone(&spare), folder.clone());
    let io = Io {
        space: Box::new(move |_| {
            let free = reserve(TOTAL) + left.load(Ordering::SeqCst) - bytes_in(&seen);
            Ok(Space { free, total: TOTAL })
        }),
        ..Io::default()
    };
    let disk = disk_with(&folder, LIMIT, io, tuning());
    save(&disk, 0..80);
    assert_eq!(disk.stats().used_bytes, 80 * SEALED);

    spare.store(LIMIT - SEGMENT, Ordering::SeqCst);
    until("a smaller level", || {
        disk.stats().limit_bytes == LIMIT - SEGMENT
    });
    until("a segment less", || bytes_in(&folder) <= LIMIT - SEGMENT);
    assert_eq!(held(&disk, 0..80), (10..80).collect::<Vec<_>>());
    save(&disk, 80..100);
    assert!(bytes_in(&folder) <= LIMIT - SEGMENT);

    spare.store(4 * SEGMENT - 1, Ordering::SeqCst);
    state_is(&disk, DiskState::NoSpace);
    until("no files", || bytes_in(&folder) == 0);
    assert_eq!(disk.stats().limit_bytes, 0);
    offer(&disk, 200);
    assert!(!holds(&disk, 200), "nothing is kept now");

    // Not at once: it would change to and fro.
    spare.store(6 * SEGMENT, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(disk.stats().state, DiskState::NoSpace);
    spare.store(9 * SEGMENT, Ordering::SeqCst);
    state_is(&disk, DiskState::On);
    save(&disk, 200..201);
    assert!(holds(&disk, 200));
}

/// Without room for a few segments from the start, nothing is written at all.
#[test]
fn a_small_volume_gets_no_cache() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("cache");
    let io = Io {
        space: Box::new(|_| {
            Ok(Space {
                free: RESERVE_LEAST,
                total: 2 * RESERVE_LEAST,
            })
        }),
        ..Io::default()
    };
    let disk = disk_with(&folder, LIMIT, io, tuning());
    state_is(&disk, DiskState::NoSpace);
    offer(&disk, 0);
    assert_eq!((holds(&disk, 0), files(&folder).len()), (false, 0));
}

/// What a cache of 8 GiB may take on small and large volumes, by what is free there.
#[test]
fn the_reserve_fits_small_and_large_volumes() {
    const GB: u64 = 1_000_000_000;
    const WANTED: u64 = 8 << 30;
    for (total, reserved, free, room) in [
        (24 * GB, 5 << 30, 20 * GB, Some(WANTED)),
        (24 * GB, 5 << 30, 6 * GB, Some(6 * GB - (5 << 30))),
        (24 * GB, 5 << 30, 5 * GB, None),
        (500 * GB, 50 * GB, 52 * GB, Some(2 * GB)),
        (500 * GB, 50 * GB, 50 * GB, None),
        (4_000 * GB, 50 << 30, 300 * GB, Some(WANTED)),
        (4_000 * GB, 50 << 30, 50 * GB, None),
        (24_000 * GB, 50 << 30, 300 * GB, Some(WANTED)),
        (24_000 * GB, 50 << 30, 50 * GB, None),
    ] {
        assert_eq!(reserve(total), reserved, "{total}");
        let dir = tempfile::tempdir().unwrap();
        let io = Io {
            space: Box::new(move |_| Ok(Space { free, total })),
            ..Io::default()
        };
        let disk = disk_with(&dir.path().join("cache"), WANTED, io, Tuning::default());
        match room {
            Some(room) => until("the room it has", || {
                let stats = disk.stats();
                (stats.state, stats.limit_bytes) == (DiskState::On, room)
            }),
            None => state_is(&disk, DiskState::NoSpace),
        }
    }
}

/// A write that fails empties the level and stops it for a while.
#[test]
fn a_write_error_stops_the_level_for_a_while() {
    for (kind, state) in [
        (io::ErrorKind::StorageFull, DiskState::NoSpace),
        (io::ErrorKind::QuotaExceeded, DiskState::NoSpace),
        (io::ErrorKind::PermissionDenied, DiskState::Failed),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("cache");
        let broken = Arc::new(AtomicBool::new(false));
        let fails = Arc::clone(&broken);
        let io = Io {
            write: Box::new(move |file, data, at| {
                if fails.load(Ordering::SeqCst) {
                    // A disk that fills writes a part first.
                    file.write_all_at(&data[..100], at)?;
                    return Err(kind.into());
                }
                file.write_all_at(data, at)
            }),
            ..Io::default()
        };
        let disk = disk_with(&folder, LIMIT, io, tuning());
        save(&disk, 0..15);
        broken.store(true, Ordering::SeqCst);
        offer(&disk, 15);
        state_is(&disk, state);
        assert_eq!((disk.stats().used_bytes, held(&disk, 0..20).len()), (0, 0));
        until("no files", || files(&folder).is_empty());
        offer(&disk, 16);
        assert!(!holds(&disk, 16));

        broken.store(false, Ordering::SeqCst);
        state_is(&disk, DiskState::On);
        save(&disk, 17..18);
        assert!(holds(&disk, 17));
    }
}

/// A disk slower than the articles come drops articles and keeps no more in memory than it
/// may; the caller never waits.
#[test]
fn a_slow_disk_drops_writes() {
    let dir = tempfile::tempdir().unwrap();
    let io = Io {
        write: Box::new(|file, data, at| {
            std::thread::sleep(Duration::from_millis(50));
            file.write_all_at(data, at)
        }),
        ..Io::default()
    };
    let few = Tuning {
        max_waiting: 5 * ARTICLE as u64,
        ..tuning()
    };
    let disk = disk_with(&dir.path().join("cache"), LIMIT, io, few);
    let begun = Instant::now();
    for index in 0..1000 {
        offer(&disk, index);
        assert!(disk.0.state().waiting <= few.max_waiting);
    }
    assert!(begun.elapsed() < Duration::from_millis(500));
    written(&disk);
    assert!(held(&disk, 0..1000).len() < 100);
}

/// What another process left is deleted at the start, whatever the limit, and nothing of it
/// is served. A folder that is not there is made only when it is needed.
#[test]
fn a_start_empties_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    for limit in [LIMIT, 0] {
        let folder = dir.path().join(format!("cache-{limit}"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("00000001.articles"), b"left by a crash").unwrap();
        let disk = disk(&folder, limit);
        until("emptied", || files(&folder).is_empty());
        assert!(held(&disk, 0..10).is_empty());
    }
    let none = dir.path().join("none");
    let off = disk(&none, 0);
    offer(&off, 0);
    off.close();
    assert!(!none.exists());
    assert_eq!(off.stats().state, DiskState::Off);
}

/// A folder with anything else in it is left as it is, with the files that look like the
/// cache's too, until the other thing is gone.
#[test]
fn a_folder_with_other_files_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let others = [
        "holiday.mkv",
        "1.articles",
        "0000000a.articles",
        "00000001.articles.bak",
    ];
    for other in others {
        let folder = dir.path().join(format!("with {other}"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join(other), b"mine").unwrap();
        std::fs::write(folder.join("00000001.articles"), b"left by a crash").unwrap();
        let disk = disk(&folder, LIMIT);
        state_is(&disk, DiskState::Failed);
        offer(&disk, 0);
        assert!(!holds(&disk, 0));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(files(&folder).len(), 2, "{other}");
        assert_eq!(std::fs::read(folder.join(other)).unwrap(), b"mine");

        std::fs::remove_file(folder.join(other)).unwrap();
        state_is(&disk, DiskState::On);
        save(&disk, 0..1);
        assert_eq!(files(&folder).len(), 1);
    }
    // A folder inside, also with a name of the cache's.
    let folder = dir.path().join("with a folder");
    std::fs::create_dir_all(folder.join("00000001.articles")).unwrap();
    let disk = disk(&folder, LIMIT);
    state_is(&disk, DiskState::Failed);
    assert!(folder.join("00000001.articles").is_dir());
}

/// No link is followed: not one in place of the folder, not one in it.
#[test]
fn links_are_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let theirs = elsewhere.join("00000001.articles");
    std::fs::write(&theirs, b"theirs").unwrap();

    let linked = dir.path().join("linked");
    symlink(&elsewhere, &linked).unwrap();
    let to_folder = disk(&linked, LIMIT);
    state_is(&to_folder, DiskState::Failed);

    let folder = dir.path().join("cache");
    std::fs::create_dir(&folder).unwrap();
    symlink(&theirs, folder.join("00000001.articles")).unwrap();
    let in_folder = disk(&folder, LIMIT);
    state_is(&in_folder, DiskState::Failed);

    drop((to_folder, in_folder));
    assert_eq!(std::fs::read(&theirs).unwrap(), b"theirs");
    assert_eq!(files(&folder).len(), 1);
}

/// Two servers on one data folder: the second does not delete what the first uses.
#[test]
fn a_folder_in_use_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let first = disk(dir.path(), LIMIT);
    save(&first, 0..5);
    let second = disk(dir.path(), LIMIT);
    state_is(&second, DiskState::Failed);
    assert_eq!(files(dir.path()).len(), 1);
    first.close();
    state_is(&second, DiskState::On);
}

/// A new limit takes effect at once: less, nothing, and more again.
#[test]
fn a_new_limit_takes_effect_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("cache");
    let disk = disk(&folder, LIMIT);
    save(&disk, 0..80);
    disk.set_limit(4 * SEGMENT);
    until("fewer files", || bytes_in(&folder) <= 4 * SEGMENT);
    assert_eq!(held(&disk, 0..80), (40..80).collect::<Vec<_>>());
    assert_eq!(disk.stats().limit_bytes, 4 * SEGMENT);

    disk.set_limit(0);
    until("no files", || files(&folder).is_empty());
    offer(&disk, 100);
    assert!(!holds(&disk, 100));
    let stats = disk.stats();
    assert_eq!((stats.state, stats.limit_bytes), (DiskState::Off, 0));

    disk.set_limit(LIMIT);
    until("on again", || disk.stats().limit_bytes == LIMIT);
    save(&disk, 100..180);
    assert_eq!(held(&disk, 100..180).len(), 80);
}

/// A stop drops what still waits and leaves an empty folder; nothing is kept after it. One
/// that nobody closes empties its folder too.
#[tokio::test]
async fn a_stop_leaves_an_empty_folder() {
    let dir = tempfile::tempdir().unwrap();
    let io = Io {
        write: Box::new(|file, data, at| {
            std::thread::sleep(Duration::from_millis(20));
            file.write_all_at(data, at)
        }),
        ..Io::default()
    };
    let slow = disk_with(dir.path(), LIMIT, io, tuning());
    (0..80).for_each(|index| offer(&slow, index));
    until("some written", || slow.stats().used_bytes > 3 * SEALED);
    let begun = Instant::now();
    slow.close();
    assert!(begun.elapsed() < Duration::from_millis(500), "79 more wait");
    assert!(files(dir.path()).is_empty());
    offer(&slow, 100);
    assert_eq!(slow.read(&id(100), &Need::now()).await, None);
    assert_eq!(slow.read(&id(0), &Need::now()).await, None);

    let dropped = disk(dir.path(), LIMIT);
    save(&dropped, 0..5);
    drop(dropped);
    until("emptied", || files(dir.path()).is_empty());
}

/// Posted articles with a cache over a disk level, and readers that play them.
struct Film {
    corpus: Corpus,
    server: LoopbackServer,
    client: Arc<Client>,
    layout: Arc<Layout>,
    cache: Arc<Cache>,
    dir: tempfile::TempDir,
}

impl Film {
    /// The memory holds `memory` articles, the disk all of them.
    async fn new(articles: usize, memory: usize, io: Io, tuning: Tuning) -> Self {
        let corpus = Corpus::generate(77, articles, ARTICLE);
        let server = LoopbackServer::start(corpus.articles.clone())
            .await
            .unwrap();
        let client = testkit::client(&[&server], 4);
        let layout = testkit::layout(&corpus.articles, corpus.data.len(), ARTICLE);
        let dir = tempfile::tempdir().unwrap();
        let mut cache = Cache::new((memory * ARTICLE) as u64);
        cache.disk = Some(Disk::start_with(
            dir.path().join("cache"),
            1 << 30,
            Arc::clone(&cache.positions),
            io,
            tuning,
        ));
        Self {
            corpus,
            server,
            client,
            layout,
            cache: Arc::new(cache),
            dir,
        }
    }

    fn disk(&self) -> &Disk {
        self.cache.disk.as_ref().unwrap()
    }

    fn reader(&self, opts: ReaderOpts) -> SegmentReader {
        SegmentReader::new(
            Arc::clone(&self.client),
            Arc::clone(&self.layout),
            opts,
            Budget::new(1 << 30),
        )
        .with_cache(Arc::clone(&self.cache))
    }

    async fn play(&self, reader: &mut SegmentReader, articles: std::ops::Range<usize>) {
        let bytes = articles.start * ARTICLE..articles.end * ARTICLE;
        reader
            .seek(io::SeekFrom::Start(bytes.start as u64))
            .await
            .unwrap();
        let mut read = vec![0; bytes.len()];
        reader.read_exact(&mut read).await.unwrap();
        assert!(read == self.corpus.data[bytes], "the film as posted");
    }

    fn asked(&self, article: usize) -> usize {
        self.server
            .body_commands_for(&self.corpus.articles[article].message_id)
    }

    fn saved(&self, article: usize) -> bool {
        let id = self.corpus.articles[article].message_id.as_str();
        self.disk().0.state().entries.contains_key(id)
    }

    /// The article as a reader would ask the cache for it.
    async fn body(&self, article: usize) -> Bytes {
        self.cache
            .body(
                &self.client,
                &self.corpus.articles[article].message_id,
                Workload::Stream,
                BodyOpts::default(),
                None,
            )
            .await
            .unwrap()
    }
}

fn small_window() -> ReaderOpts {
    ReaderOpts {
        initial_ahead: 4,
        max_ahead: 16,
        ..ReaderOpts::playback()
    }
}

/// A second viewer far behind the first gets the film from the disk: the provider sends each
/// article once, and only what it sent counts as received. What only opened the file is not
/// written, nor is anything of a probe.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_viewer_reads_from_the_disk() {
    let film = Film::new(300, 24, Io::default(), tuning()).await;
    let count = |counter: &Arc<AtomicUsize>| -> Received {
        let counter = Arc::clone(counter);
        Received::new(move |bytes| {
            counter.fetch_add(bytes as usize, Ordering::SeqCst);
        })
    };
    let (first_got, second_got) = (Arc::default(), Arc::default());
    let mut first = film.reader(small_window()).with_received(count(&first_got));
    film.play(&mut first, 0..200).await;
    written(film.disk());
    assert!(!film.saved(0) && film.saved(40));
    let mut second = film
        .reader(small_window())
        .with_received(count(&second_got));
    film.play(&mut second, 0..150).await;

    // What opened the film is kept in memory only, and this memory is smaller than that.
    let again: Vec<_> = (20..150).filter(|index| film.asked(*index) != 1).collect();
    assert_eq!(again, [0; 0], "asked for more than once");
    assert!(first_got.load(Ordering::SeqCst) >= 200 * ARTICLE);
    assert!(second_got.load(Ordering::SeqCst) <= 20 * ARTICLE);
    let stats = film.cache.stats();
    assert!(stats.disk.hits > 100, "{stats:?}");
    assert!(stats.misses < 250, "the disk's hits are none: {stats:?}");
}

/// A probe, and a player that only opened the film, write nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_at_a_film_writes_nothing() {
    for opts in [ReaderOpts::probe(), small_window()] {
        let film = Film::new(100, 24, Io::default(), tuning()).await;
        let mut looks = film.reader(opts);
        film.play(&mut looks, 98..100).await;
        film.play(&mut looks, 0..3).await;
        assert!(film.cache.stats().misses >= 5);
        assert!(film.disk().0.state().entries.is_empty());
        // One that reads on, as a check of a whole file does, only when it plays.
        film.play(&mut looks, 3..60).await;
        assert_eq!(film.saved(50), opts.priority == Workload::Stream);
    }
}

/// Many readers of one article cause one read of the disk and no download.
#[tokio::test(flavor = "multi_thread")]
async fn readers_of_one_article_share_one_disk_read() {
    let reads = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&reads);
    let io = Io {
        read: Box::new(move |file, data, at| {
            counted.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(50));
            file.read_exact_at(data, at)
        }),
        ..Io::default()
    };
    let film = Arc::new(Film::new(100, 24, io, tuning()).await);
    film.play(&mut film.reader(small_window()), 0..100).await;
    written(film.disk());
    let asked = film.server.body_commands();
    assert!(!film.cache.holds(&film.corpus.articles[40].message_id));

    let readers = (0..50).map(|_| {
        let film = Arc::clone(&film);
        tokio::spawn(async move { film.body(40).await })
    });
    for reader in futures_util::future::join_all(readers).await {
        assert!(reader.unwrap() == film.corpus.data[40 * ARTICLE..41 * ARTICLE]);
    }
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    assert_eq!(film.server.body_commands(), asked);
    // In memory again.
    film.body(40).await;
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

/// A damaged article is never served: a provider sends it again, and it is saved again.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_article_is_fetched_again() {
    let film = Film::new(100, 24, Io::default(), tuning()).await;
    film.play(&mut film.reader(small_window()), 0..100).await;
    written(film.disk());
    let id = film.corpus.articles[40].message_id.as_str();
    let at = |film: &Film| match film.disk().0.state().entries.get(id) {
        Some(Entry::Written(at)) => at.clone(),
        _ => panic!("the article is on the disk"),
    };
    let before = at(&film);
    let file = film
        .dir
        .path()
        .join(format!("cache/{:08}.articles", before.segment));
    let file = File::options().read(true).write(true).open(file).unwrap();
    let mut byte = [0];
    file.read_exact_at(&mut byte, before.start + 5000).unwrap();
    file.write_all_at(&[byte[0] ^ 1], before.start + 5000)
        .unwrap();

    film.play(&mut film.reader(small_window()), 40..41).await;
    assert_eq!((film.asked(40), film.asked(41)), (2, 1));
    written(film.disk());
    let after = at(&film);
    assert_ne!((after.segment, after.start), (before.segment, before.start));

    // One that is cut short is a miss too.
    let last = film.disk().0.state().segments.keys().copied().max();
    drop(
        film.disk().0.state().segments[&last.unwrap()]
            .file
            .set_len(0),
    );
    film.play(&mut film.reader(small_window()), 85..90).await;
}

/// A disk that hangs costs a read [`PATIENCE`] once: the article comes from a provider, and
/// so do the next ones for a while.
#[tokio::test(flavor = "multi_thread")]
async fn a_disk_that_hangs_does_not_stop_a_reader() {
    let hangs = Arc::new(AtomicBool::new(false));
    let stuck = Arc::clone(&hangs);
    let io = Io {
        read: Box::new(move |file, data, at| {
            while stuck.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            file.read_exact_at(data, at)
        }),
        ..Io::default()
    };
    let short = Tuning {
        patience: Duration::from_millis(300),
        rest: Duration::from_secs(2),
        ..tuning()
    };
    let film = Film::new(100, 24, io, short).await;
    film.play(&mut film.reader(small_window()), 0..100).await;
    written(film.disk());

    hangs.store(true, Ordering::SeqCst);
    let begun = Instant::now();
    film.play(&mut film.reader(small_window()), 20..50).await;
    let took = begun.elapsed();
    assert!(took >= short.patience, "{took:?}");
    assert!(took < short.rest, "waited more than once: {took:?}");
    assert_eq!(film.asked(40), 2);

    // It is read from again once it answers.
    hangs.store(false, Ordering::SeqCst);
    tokio::time::sleep(short.rest).await;
    let hits = film.disk().stats().hits;
    film.play(&mut film.reader(small_window()), 80..81).await;
    assert!(film.disk().stats().hits > hits);
}

/// What a read waits for is read before what is only fetched ahead, and what nobody waits
/// for any more is not read.
#[tokio::test]
async fn a_needed_article_is_read_first() {
    let dir = tempfile::tempdir().unwrap();
    let order: Arc<Mutex<Vec<u64>>> = Arc::default();
    let gate = Arc::new(AtomicBool::new(false));
    let (seen, open) = (Arc::clone(&order), Arc::clone(&gate));
    let io = Io {
        read: Box::new(move |file, data, at| {
            seen.lock().unwrap().push(at / SEALED);
            while !open.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            file.read_exact_at(data, at)
        }),
        ..Io::default()
    };
    let disk = disk_with(dir.path(), LIMIT, io, tuning());
    save(&disk, 0..10);
    let ahead = Need::default();
    // The two threads take the first two.
    let read_ahead = |index| {
        let (disk, ahead) = (&disk, &ahead);
        Box::pin(async move { disk.read(&id(index), ahead).await })
    };
    let mut first: Vec<_> = (0..2).map(read_ahead).collect();
    for read in &mut first {
        assert!(futures_util::poll!(read.as_mut()).is_pending());
    }
    until("both read", || order.lock().unwrap().len() == 2);
    let mut waiting: Vec<_> = (2..6).map(read_ahead).collect();
    for read in &mut waiting {
        assert!(futures_util::poll!(read.as_mut()).is_pending());
    }
    let need = Need::now();
    let mut needed = Box::pin(disk.read("a7@post", &need));
    assert!(futures_util::poll!(needed.as_mut()).is_pending());
    drop(waiting.remove(0));
    gate.store(true, Ordering::SeqCst);
    assert!(needed.await.is_some());
    for read in waiting {
        assert!(read.await.is_some());
    }
    let order = order.lock().unwrap();
    assert_eq!(order[2], 7, "{order:?}");
    assert!(!order.contains(&2), "its reader left: {order:?}");
}
