//! The SABnzbd adapter against the mock SABnzbd (`kownip_mocks::sabnzbd`),
//! whose answers follow SABnzbd's own code: every call the adapter makes,
//! read with the adapter's own parsing, while a job moves on the mock's
//! clock.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;
use kownip_mocks::http::{ok, FakeHttp, Seen};
use kownip_mocks::sabnzbd::{
    Clock, Config, CorruptKind, Failure, MediaSource, MockSabnzbd, Outcome, Stall,
};

const MIB: u64 = 1024 * 1024;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/media/two-audio.mp4")
}

struct T {
    mock: MockSabnzbd,
    nzbs: FakeHttp,
    _dir: tempfile::TempDir,
}

impl T {
    async fn start() -> T {
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::new(dir.path().join("complete"), MediaSource::new(fixture()));
        config.clock = Clock::manual();
        let mock = MockSabnzbd::start(config).await;
        // `/<name>.nzb?size=<MiB>`: an NZB of that size, named by the path.
        let nzbs = FakeHttp::start(|seen: &Seen| {
            let mib: u64 = seen.q("size").parse().unwrap_or(1);
            ok(format!(
                r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
                <file subject="s"><segments><segment bytes="{}" number="1">a@b</segment></segments></file></nzb>"#,
                mib * MIB
            ))
        })
        .await;
        T {
            mock,
            nzbs,
            _dir: dir,
        }
    }

    fn adapter_with(&self, key: &str) -> Box<dyn DownloadClient> {
        let connection = Connection {
            host: "127.0.0.1".into(),
            port: self.mock.port,
            url_base: kownip_mocks::sabnzbd::URL_BASE.into(),
            secret: key.into(),
            ..Connection::default()
        };
        build(ClientKind::Sabnzbd, connection, http_client())
    }

    fn adapter(&self) -> Box<dyn DownloadClient> {
        self.adapter_with(&self.mock.api_key)
    }

    fn advance(&self, secs: u64) {
        self.mock.handle.clock().advance(Duration::from_secs(secs));
    }

    /// Adds `release` (`size_mib` MiB) by URL through the adapter; its id.
    async fn grab(&self, release: &str, size_mib: u64) -> String {
        let url = format!("{}/{release}.nzb?size={size_mib}", self.nzbs.url());
        self.adapter()
            .add(&Grab {
                name: release.into(),
                source: GrabSource::Url(url),
                info_hash: None,
            })
            .await
            .unwrap()
    }

    async fn item(&self, id: &str) -> Option<DownloadItem> {
        let items = self.adapter().items().await.unwrap();
        items.into_iter().find(|i| i.id == id)
    }
}

#[tokio::test]
async fn the_adapter_reads_a_job_from_the_queue_to_the_history() {
    let t = T::start().await;
    let status = t.adapter().test().await.unwrap();
    assert_eq!(status.version, "4.5.1");
    let complete = t.mock.handle.complete_dir().join("kownip");
    assert_eq!(status.output_dirs, [complete.to_str().unwrap()]);

    // 3000 MiB at the mock's 50 MiB/s: 60 s.
    let id = t.grab("The.Movie.2021.1080p.WEB-DL-GRP", 3000).await;
    let item = t.item(&id).await.unwrap();
    assert_eq!(
        item.title, "The.Movie.2021.1080p.WEB-DL-GRP",
        "named by nzbname"
    );
    assert_eq!(item.category, "kownip");
    assert_eq!(item.total_bytes, Some(3000 * MIB));

    t.advance(15);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Downloading);
    assert_eq!(item.remaining_bytes, Some(2250 * MIB));
    assert_eq!(item.eta, Some(Duration::from_secs(45)));
    assert_eq!(item.output_path, None);

    // Post-processing reads as downloading, with no path yet.
    t.advance(45);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Downloading);
    assert_eq!(item.output_path, None);

    t.advance(5);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Completed);
    assert_eq!(item.remaining_bytes, Some(0));
    let folder = complete.join("The.Movie.2021.1080p.WEB-DL-GRP");
    assert_eq!(item.output_path.as_deref(), folder.to_str());
    assert!(folder.join("The.Movie.2021.1080p.WEB-DL-GRP.mp4").is_file());
}

#[tokio::test]
async fn the_adapter_uploads_an_nzb_file() {
    let t = T::start().await;
    let nzb = r#"<nzb><head><meta type="name">From.Upload.2020</meta></head>
        <file subject="s"><segments><segment bytes="100" number="1">a@b</segment></segments></file></nzb>"#;
    let id = t
        .adapter()
        .add(&Grab {
            name: "Ignored.For.The.Meta.Name".into(),
            source: GrabSource::File {
                file_name: "x.nzb".into(),
                bytes: nzb.as_bytes().to_vec(),
            },
            info_hash: None,
        })
        .await
        .unwrap();
    assert_eq!(t.item(&id).await.unwrap().title, "From.Upload.2020");

    let refused = t
        .adapter()
        .add(&Grab {
            name: "Bad".into(),
            source: GrabSource::File {
                file_name: "bad.nzb".into(),
                bytes: b"not an nzb".to_vec(),
            },
            info_hash: None,
        })
        .await;
    assert_eq!(
        refused,
        Err(Error::Refused("SABnzbd did not add the NZB".into()))
    );
}

#[tokio::test]
async fn a_wrong_key_is_refused_credentials() {
    let t = T::start().await;
    assert_eq!(t.adapter_with("nope").test().await, Err(Error::Auth));
    assert_eq!(t.adapter_with("nope").items().await, Err(Error::Auth));
}

#[tokio::test]
async fn a_failed_job_reads_failed_with_sabnzbds_message() {
    let t = T::start().await;
    t.mock
        .handle
        .next_download(Outcome::Fail(Failure::Password))
        .await;
    let id = t.grab("Locked.2020", 50).await;
    t.advance(10);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Failed);
    assert_eq!(
        item.message.as_deref(),
        Some("Unpacking failed, archive requires a password")
    );
    assert_eq!(item.output_path, None);
}

#[tokio::test]
async fn pause_and_resume_reach_the_job() {
    let t = T::start().await;
    let id = t.grab("Held.2020", 3000).await;
    t.advance(6);
    t.adapter().pause(&id).await.unwrap();
    t.advance(600);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Paused);
    assert_eq!(item.remaining_bytes, Some(2700 * MIB));
    t.adapter().resume(&id).await.unwrap();
    t.advance(6);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Downloading);
    assert_eq!(item.remaining_bytes, Some(2400 * MIB));
}

/// SABnzbd answers a queue action on an id its queue does not hold with
/// `{"status": false, "nzo_ids": []}`: nothing was done, which is no error.
/// A finished job is only in the history, so removing it must go on to the
/// history; pausing or resuming it does nothing.
#[tokio::test]
async fn a_finished_job_is_removed_from_the_history() {
    let t = T::start().await;
    let done = t.grab("Done.2020", 50).await;
    let busy = t.grab("Busy.2020", 3000).await;
    t.advance(10);
    assert_eq!(t.item(&done).await.unwrap().status, ItemStatus::Completed);
    t.adapter().pause(&done).await.unwrap();
    t.adapter().resume(&done).await.unwrap();
    t.adapter().remove(&done, true).await.unwrap();
    assert!(t.item(&done).await.is_none(), "gone from the history");
    t.adapter().remove(&busy, true).await.unwrap();
    assert!(t.item(&busy).await.is_none(), "gone from the queue");
    assert!(t.mock.handle.jobs().await.is_empty());
    // An id SABnzbd never had.
    t.adapter().remove("SABnzbd_nzo_none", false).await.unwrap();
}

#[tokio::test]
async fn a_corrupt_job_completes_as_sabnzbd_sees_no_fault() {
    let t = T::start().await;
    t.mock
        .handle
        .next_download(Outcome::Corrupt(CorruptKind::Garbage))
        .await;
    let id = t.grab("Noise.2020", 50).await;
    t.advance(10);
    assert_eq!(t.item(&id).await.unwrap().status, ItemStatus::Completed);
}

/// A download that gets no data shows as stalled (moss's `Warning`), and
/// goes back to downloading when the data comes again. SABnzbd has no
/// stalled state: its queue says `Idle` (speed 0) while the job still says
/// `Downloading`.
#[tokio::test]
async fn a_stalled_download_reads_as_a_warning_until_it_moves_again() {
    let t = T::start().await;
    t.mock
        .handle
        .next_download(Outcome::Stall(Stall {
            at: 0.5,
            lasts: Some(Duration::from_secs(300)),
        }))
        .await;
    let id = t.grab("Slow.2020", 3000).await;
    t.advance(40);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Warning);
    assert_eq!(
        item.message.as_deref(),
        Some("stalled: SABnzbd gets no data for it")
    );
    assert_eq!(item.remaining_bytes, Some(1500 * MIB));
    assert_eq!(item.eta, None);

    // The data comes again.
    t.advance(300);
    let item = t.item(&id).await.unwrap();
    assert_eq!(item.status, ItemStatus::Downloading);
    assert_eq!(item.message, None);
    assert_eq!(item.eta, Some(Duration::from_secs(20)));

    // A paused queue is paused, not stalled.
    t.mock
        .handle
        .next_download(Outcome::Stall(Stall {
            at: 0.0,
            lasts: None,
        }))
        .await;
    let stuck = t.grab("Stuck.2020", 3000).await;
    t.advance(30);
    assert_eq!(t.item(&stuck).await.unwrap().status, ItemStatus::Warning);
    let url = format!(
        "{}/api?mode=pause&output=json&apikey={}",
        t.mock.base_url, t.mock.api_key
    );
    reqwest::get(url).await.unwrap();
    assert_eq!(t.item(&stuck).await.unwrap().status, ItemStatus::Paused);
}
