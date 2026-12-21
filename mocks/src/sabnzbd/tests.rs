//! The mock's API answers and state machine, on a manual clock: a download
//! of minutes takes no real time and every step is exact. (Paused tokio time
//! would not do here: tokio moves paused time on by itself whenever the
//! runtime waits on a socket, and hyper keeps timers on its connections, so
//! the clock would jump by their timeouts between two calls.)

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use super::*;
use crate::http::{ok, FakeHttp, Seen};

const MIB: u64 = 1024 * 1024;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/media/two-audio.mp4")
}

/// An NZB of `bytes` bytes, named `name` in its head when given.
fn nzb(name: Option<&str>, bytes: u64) -> String {
    let head = name
        .map(|n| format!(r#"<head><meta type="name">{n}</meta></head>"#))
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">{head}
 <file poster="p" date="1700000000" subject="s"><groups><group>alt.binaries.test</group></groups>
  <segments><segment bytes="{bytes}" number="1">part1@mock</segment></segments>
 </file>
</nzb>"#
    )
}

struct T {
    mock: MockSabnzbd,
    http: reqwest::Client,
    /// Serves NZBs: `/<anything>` answers the NZB in the path's query `n`.
    nzbs: FakeHttp,
    _dir: tempfile::TempDir,
}

/// A mock with `behaviour`, seed `seed`, the fixture as its only film, and
/// a server of NZBs.
async fn start_with(behaviour: DownloadBehaviour, seed: u64) -> T {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::new(dir.path().join("complete"), MediaSource::new(fixture()));
    config.behaviour = behaviour;
    config.seed = seed;
    config.clock = Clock::manual();
    let mock = MockSabnzbd::start(config).await;
    let nzbs = FakeHttp::start(|seen: &Seen| match seen.path.as_str() {
        "/missing.nzb" => crate::http::status(http::StatusCode::NOT_FOUND),
        "/junk.nzb" => ok("<html>no</html>"),
        _ => {
            let size: u64 = seen.q("size").parse().unwrap_or(3000 * MIB);
            let name = seen.query.get("meta").map(String::as_str);
            ok(nzb(name, size))
        }
    })
    .await;
    T {
        mock,
        http: reqwest::Client::new(),
        nzbs,
        _dir: dir,
    }
}

async fn start() -> T {
    start_with(DownloadBehaviour::default(), 0).await
}

impl T {
    fn sab(&self) -> &Sabnzbd {
        &self.mock.handle
    }

    /// A GET of the API with `params` and the right key; the status and body.
    async fn raw(&self, params: &[(&str, &str)]) -> (u16, String) {
        let mut query = vec![("apikey", self.mock.api_key.as_str()), ("output", "json")];
        query.extend_from_slice(params);
        let r = self
            .http
            .get(format!("{}/api", self.mock.base_url))
            .query(&query)
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.text().await.unwrap())
    }

    async fn call(&self, params: &[(&str, &str)]) -> Value {
        let (status, body) = self.raw(params).await;
        assert_eq!(status, 200, "{params:?}: {body}");
        serde_json::from_str(&body).unwrap_or_else(|e| panic!("{body}: {e}"))
    }

    /// Adds a job by URL; its id.
    async fn add(&self, meta: Option<&str>, size_mib: u64) -> String {
        let size = (size_mib * MIB).to_string();
        let mut url = format!("{}/get/file.nzb?size={size}", self.nzbs.url());
        if let Some(meta) = meta {
            url.push_str(&format!("&meta={meta}"));
        }
        let answer = self
            .call(&[("mode", "addurl"), ("name", &url), ("cat", "kownip")])
            .await;
        assert_eq!(answer["status"], true, "{answer}");
        answer["nzo_ids"][0].as_str().unwrap().to_string()
    }

    async fn queue_slot(&self, id: &str) -> Option<Value> {
        let q = self.call(&[("mode", "queue")]).await;
        q["queue"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["nzo_id"] == id)
            .cloned()
    }

    async fn history_slot(&self, id: &str) -> Option<Value> {
        let h = self.call(&[("mode", "history")]).await;
        h["history"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["nzo_id"] == id)
            .cloned()
    }

    async fn state(&self, id: &str) -> JobState {
        self.sab().job(id).await.unwrap().state
    }
}

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

// --- the key and the plain calls ---

#[tokio::test]
async fn the_key_is_checked_as_sabnzbd_does() {
    let t = start().await;
    let url = format!("{}/api", t.mock.base_url);
    let get = |q: Vec<(&'static str, String)>| {
        let (http, url) = (t.http.clone(), url.clone());
        async move {
            let r = http.get(url).query(&q).send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let (status, body) = get(vec![("mode", "version".into())]).await;
    assert_eq!((status, body.as_str()), (200, r#"{"version":"4.5.1"}"#));
    assert_eq!(
        get(vec![("mode", "queue".into())]).await,
        (403, "API Key Required".to_string())
    );
    assert_eq!(
        get(vec![("mode", "queue".into()), ("apikey", "nope".into())]).await,
        (403, "API Key Incorrect".to_string())
    );
    let (status, _) = get(vec![
        ("mode", "queue".into()),
        ("apikey", DEFAULT_API_KEY.into()),
    ])
    .await;
    assert_eq!(status, 200);
    let answer = t.call(&[("mode", "nonsense")]).await;
    assert_eq!(
        answer,
        serde_json::json!({"status": false, "error": "not implemented"})
    );
}

#[tokio::test]
async fn the_config_gives_the_complete_folder_and_the_categories() {
    let t = start().await;
    let config = t.call(&[("mode", "get_config")]).await;
    let complete = t.sab().complete_dir().to_str().unwrap();
    assert_eq!(config["config"]["misc"]["complete_dir"], complete);
    let cats = config["config"]["categories"].as_array().unwrap();
    let names: Vec<&str> = cats.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["*", "movies", "tv", "kownip"]);
    assert_eq!(cats[3]["dir"], "kownip");
    assert_eq!(cats[0]["dir"], "");

    let misc = t
        .call(&[
            ("mode", "get_config"),
            ("section", "misc"),
            ("keyword", "complete_dir"),
        ])
        .await;
    assert_eq!(
        misc,
        serde_json::json!({"config": {"misc": {"complete_dir": complete}}})
    );
    let cats = t.call(&[("mode", "get_cats")]).await;
    assert_eq!(cats["categories"][0], "*");

    let status = t.call(&[("mode", "fullstatus")]).await;
    assert_eq!(status["status"]["completedir"], complete);
    assert_eq!(status["status"]["paused"], false);
}

// --- adding ---

#[tokio::test]
async fn addurl_fetches_the_nzb_and_names_the_job() {
    let t = start().await;
    // The NZB's own name first.
    let a = t.add(Some("Big.Buck.Bunny.2008.1080p-MOCK"), 100).await;
    assert!(a.starts_with("SABnzbd_nzo_") && a.len() == "SABnzbd_nzo_".len() + 8);
    let job = t.sab().job(&a).await.unwrap();
    assert_eq!(job.name, "Big.Buck.Bunny.2008.1080p-MOCK");
    assert_eq!(job.size_bytes, 100 * MIB);
    assert_eq!(job.category, "kownip");

    // Then nzbname, then the URL's file name.
    let url = format!("{}/Url.Name.2001.nzb?size=10", t.nzbs.url());
    let named = t
        .call(&[
            ("mode", "addurl"),
            ("name", &url),
            ("nzbname", "Given.Name"),
        ])
        .await;
    let id = named["nzo_ids"][0].as_str().unwrap();
    assert_eq!(t.sab().job(id).await.unwrap().name, "Given.Name");
    let plain = t.call(&[("mode", "addurl"), ("name", &url)]).await;
    let id = plain["nzo_ids"][0].as_str().unwrap();
    let job = t.sab().job(id).await.unwrap();
    assert_eq!(job.name, "Url.Name.2001");
    assert_eq!(job.category, "*", "no category: the default");

    // A URL that does not answer an NZB: a failed job, as in SABnzbd.
    for (path, message) in [
        ("missing.nzb", "URL Fetching failed; Server returned 404"),
        ("junk.nzb", "URL Fetching failed; Unusable NZB file"),
    ] {
        let url = format!("{}/{path}", t.nzbs.url());
        let answer = t
            .call(&[("mode", "addurl"), ("name", &url), ("cat", "kownip")])
            .await;
        assert_eq!(answer["status"], true);
        let id = answer["nzo_ids"][0].as_str().unwrap();
        let slot = t.history_slot(id).await.unwrap();
        assert_eq!(slot["status"], "Failed");
        assert_eq!(slot["fail_message"], message);
    }
}

#[tokio::test]
async fn addfile_takes_a_multipart_upload() {
    let t = start().await;
    let upload = |bytes: String, file: &'static str| {
        let part = reqwest::multipart::Part::bytes(bytes.into_bytes())
            .file_name(file)
            .mime_str("application/x-nzb")
            .unwrap();
        reqwest::multipart::Form::new().part("name", part)
    };
    let send = |form: reqwest::multipart::Form, extra: Vec<(&'static str, &'static str)>| {
        let mut q = vec![
            ("mode", "addfile"),
            ("output", "json"),
            ("apikey", DEFAULT_API_KEY),
            ("cat", "kownip"),
        ];
        q.extend(extra);
        t.http
            .post(format!("{}/api", t.mock.base_url))
            .query(&q)
            .multipart(form)
            .send()
    };
    let answer: Value = send(upload(nzb(None, 5 * MIB), "From.File.2020.nzb"), vec![])
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = answer["nzo_ids"][0].as_str().unwrap();
    assert_eq!(answer["status"], true);
    assert_eq!(t.sab().job(id).await.unwrap().name, "From.File.2020");

    let answer: Value = send(
        upload(nzb(None, 5 * MIB), "x.nzb"),
        vec![("nzbname", "Release.Name.2020")],
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    let id = answer["nzo_ids"][0].as_str().unwrap();
    assert_eq!(t.sab().job(id).await.unwrap().name, "Release.Name.2020");

    let refused: Value = send(upload("not an nzb".into(), "bad.nzb"), vec![])
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(refused, serde_json::json!({"status": false, "nzo_ids": []}));
    assert_eq!(t.sab().counts().await.added, 2);
}

// --- the state machine ---

#[tokio::test]
async fn an_ok_job_moves_through_every_step_and_writes_its_film() {
    let behaviour = DownloadBehaviour {
        queued_secs: 5.0,
        verify_secs: 10.0,
        repair_secs: 20.0,
        extract_secs: 30.0,
        ..DownloadBehaviour::default()
    };
    let t = start_with(behaviour, 0).await;
    // 3000 MiB at 50 MiB/s: 60 s.
    let id = t.add(Some("Big.Buck.Bunny.2008.1080p-MOCK"), 3000).await;
    let slot = t.queue_slot(&id).await.unwrap();
    assert_eq!(slot["status"], "Queued");
    assert_eq!(slot["mb"], "3000.00");
    assert_eq!(slot["mbleft"], "3000.00");
    assert_eq!(slot["timeleft"], "0:00:00");
    assert_eq!(slot["cat"], "kownip");
    assert_eq!(slot["filename"], "Big.Buck.Bunny.2008.1080p-MOCK");

    t.sab().clock().advance(secs(5 + 15));
    let slot = t.queue_slot(&id).await.unwrap();
    assert_eq!(slot["status"], "Downloading");
    assert_eq!(slot["mbleft"], "2250.00");
    assert_eq!(slot["percentage"], "25");
    assert_eq!(slot["timeleft"], "0:00:45");
    let queue = t.call(&[("mode", "queue")]).await;
    assert_eq!(queue["queue"]["status"], "Downloading");
    assert_eq!(queue["queue"]["kbpersec"], "51200.00");
    assert_eq!(queue["queue"]["noofslots"], 1);

    for (after, word) in [(45, "Verifying"), (10, "Repairing"), (20, "Extracting")] {
        t.sab().clock().advance(secs(after));
        assert!(
            t.queue_slot(&id).await.is_none(),
            "{word}: out of the queue"
        );
        let slot = t.history_slot(&id).await.unwrap();
        assert_eq!(slot["status"], word);
        assert_eq!(slot["storage"], "", "{word}: no files yet");
    }
    let history = t.call(&[("mode", "history")]).await;
    assert_eq!(history["history"]["ppslots"], 1);

    t.sab().clock().advance(secs(30));
    let slot = t.history_slot(&id).await.unwrap();
    assert_eq!(slot["status"], "Completed");
    assert_eq!(slot["fail_message"], "");
    assert_eq!(slot["bytes"], 3000 * MIB);
    assert_eq!(slot["category"], "kownip");
    let storage = PathBuf::from(slot["storage"].as_str().unwrap());
    assert_eq!(
        storage,
        t.sab()
            .complete_dir()
            .join("kownip/Big.Buck.Bunny.2008.1080p-MOCK")
    );
    let film = storage.join("Big.Buck.Bunny.2008.1080p-MOCK.mp4");
    assert_eq!(
        std::fs::read(&film).unwrap(),
        std::fs::read(fixture()).unwrap()
    );
    assert_eq!(t.sab().job(&id).await.unwrap().files, [film]);
    let queue = t.call(&[("mode", "queue")]).await;
    assert_eq!(queue["queue"]["status"], "Idle");
    assert_eq!(queue["queue"]["noofslots_total"], 0);
}

#[tokio::test]
async fn a_paused_job_and_a_paused_queue_stand_still() {
    let t = start().await;
    let id = t.add(Some("Held.2020"), 3000).await;
    t.sab().clock().advance(secs(6));
    let answer = t
        .call(&[("mode", "queue"), ("name", "pause"), ("value", &id)])
        .await;
    assert_eq!(answer, serde_json::json!({"status": true, "nzo_ids": [id]}));
    t.sab().clock().advance(secs(600));
    let slot = t.queue_slot(&id).await.unwrap();
    assert_eq!(slot["status"], "Paused");
    assert_eq!(slot["mbleft"], "2700.00");
    assert_eq!(slot["timeleft"], "0:00:00");
    t.call(&[("mode", "queue"), ("name", "resume"), ("value", &id)])
        .await;
    t.sab().clock().advance(secs(6));
    assert_eq!(t.queue_slot(&id).await.unwrap()["mbleft"], "2400.00");

    // The whole queue.
    assert_eq!(
        t.call(&[("mode", "pause")]).await,
        serde_json::json!({"status": true})
    );
    t.sab().clock().advance(secs(600));
    let queue = t.call(&[("mode", "queue")]).await;
    assert_eq!(queue["queue"]["paused"], true);
    assert_eq!(queue["queue"]["status"], "Paused");
    assert_eq!(queue["queue"]["slots"][0]["mbleft"], "2400.00");
    t.call(&[("mode", "resume")]).await;
    t.sab().clock().advance(secs(48));
    assert_eq!(t.state(&id).await, JobState::Verifying);

    // An id the queue does not have: SABnzbd's "nothing done".
    let answer = t
        .call(&[("mode", "queue"), ("name", "pause"), ("value", &id)])
        .await;
    assert_eq!(answer, serde_json::json!({"status": false, "nzo_ids": []}));
}

#[tokio::test]
async fn post_processing_goes_on_while_the_queue_is_paused() {
    let behaviour = DownloadBehaviour {
        verify_secs: 100.0,
        ..DownloadBehaviour::default()
    };
    let t = start_with(behaviour, 0).await;
    let id = t.add(Some("Busy.2020"), 50).await;
    t.sab().clock().advance(secs(2));
    assert_eq!(t.state(&id).await, JobState::Verifying);
    t.call(&[("mode", "pause")]).await;
    t.sab().clock().advance(secs(200));
    assert_eq!(t.state(&id).await, JobState::Completed);
}

#[tokio::test]
async fn deleting_from_the_queue_and_the_history() {
    let t = start().await;
    let busy = t.add(Some("Busy.2020"), 3000).await;
    let done = t.add(Some("Done.2020"), 50).await;
    t.sab().clock().advance(secs(10));
    assert_eq!(t.state(&done).await, JobState::Completed);

    // The finished job is not in the queue: nothing removed.
    let answer = t
        .call(&[
            ("mode", "queue"),
            ("name", "delete"),
            ("value", &done),
            ("del_files", "1"),
        ])
        .await;
    assert_eq!(answer, serde_json::json!({"status": false, "nzo_ids": []}));
    let answer = t
        .call(&[("mode", "queue"), ("name", "delete"), ("value", &busy)])
        .await;
    assert_eq!(
        answer,
        serde_json::json!({"status": true, "nzo_ids": [busy]})
    );

    let storage = t.sab().job(&done).await.unwrap().storage.unwrap();
    let answer = t
        .call(&[
            ("mode", "history"),
            ("name", "delete"),
            ("value", &done),
            ("del_files", "1"),
        ])
        .await;
    assert_eq!(answer, serde_json::json!({"status": true}));
    assert!(storage.exists(), "a completed job's files stay");
    let answer = t
        .call(&[("mode", "history"), ("name", "delete"), ("value", "nope")])
        .await;
    assert_eq!(answer, serde_json::json!({"status": true}), "a missing id");
    assert!(t.sab().jobs().await.is_empty());
    let counts = t.sab().counts().await;
    assert_eq!((counts.added, counts.deleted), (2, 2));
}

#[tokio::test]
async fn lists_filter_by_category_and_page() {
    let t = start().await;
    let a = t.add(Some("A.2020"), 3000).await;
    let b = t.add(Some("B.2020"), 3000).await;
    let url = format!("{}/c.nzb?size=10", t.nzbs.url());
    let c = t
        .call(&[("mode", "addurl"), ("name", &url), ("cat", "TV")])
        .await;
    let c = c["nzo_ids"][0].as_str().unwrap().to_string();
    assert_eq!(t.sab().job(&c).await.unwrap().category, "tv");
    let q = t.call(&[("mode", "queue"), ("cat", "kownip")]).await;
    let ids: Vec<&str> = q["queue"]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["nzo_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [a.as_str(), b.as_str()]);
    assert_eq!(q["queue"]["noofslots_total"], 3);
    let q = t
        .call(&[("mode", "queue"), ("start", "1"), ("limit", "1")])
        .await;
    assert_eq!(q["queue"]["slots"][0]["nzo_id"], b.as_str());
    assert_eq!(q["queue"]["slots"][0]["index"], 1);

    assert_eq!(
        t.call(&[("mode", "change_cat"), ("value", &a), ("value2", "movies")])
            .await,
        serde_json::json!({"status": true})
    );
    assert_eq!(t.sab().job(&a).await.unwrap().category, "movies");
}

// --- outcomes ---

#[tokio::test]
async fn a_stall_holds_the_speed_at_zero_then_resumes() {
    let t = start().await;
    t.sab()
        .next_download(Outcome::Stall(Stall {
            at: 0.5,
            lasts: Some(secs(300)),
        }))
        .await;
    let id = t.add(Some("Slow.2020"), 3000).await;
    t.sab().clock().advance(secs(40));
    let slot = t.queue_slot(&id).await.unwrap();
    assert_eq!(slot["status"], "Downloading");
    assert_eq!(slot["mbleft"], "1500.00");
    assert_eq!(slot["timeleft"], "0:00:00");
    let queue = t.call(&[("mode", "queue")]).await;
    assert_eq!(queue["queue"]["status"], "Idle");
    assert_eq!(queue["queue"]["kbpersec"], "0.00");
    let counts = t.sab().counts().await;
    assert_eq!((counts.downloading, counts.stalled), (1, 1));

    t.sab().clock().advance(secs(280));
    assert_eq!(t.queue_slot(&id).await.unwrap()["mbleft"], "1500.00");
    t.sab().clock().advance(secs(15));
    assert_eq!(t.queue_slot(&id).await.unwrap()["mbleft"], "1250.00");
    t.sab().clock().advance(secs(30));
    assert_eq!(t.state(&id).await, JobState::Completed);
}

#[tokio::test]
async fn a_stall_for_good_never_ends() {
    let t = start().await;
    t.sab()
        .next_download(Outcome::Stall(Stall {
            at: 0.2,
            lasts: None,
        }))
        .await;
    let id = t.add(Some("Stuck.2020"), 1000).await;
    t.sab().clock().advance(secs(86_400 * 30));
    let job = t.sab().job(&id).await.unwrap();
    assert_eq!(job.state, JobState::Downloading);
    assert!(job.stalled);
    assert_eq!(job.done_bytes, 200 * MIB);
}

#[tokio::test]
async fn each_failure_fails_at_its_step_with_sabnzbds_message() {
    let behaviour = DownloadBehaviour {
        verify_secs: 10.0,
        repair_secs: 10.0,
        extract_secs: 10.0,
        ..DownloadBehaviour::default()
    };
    let cases = [
        (Failure::NotOnServer, JobState::Downloading, 0),
        (Failure::VerifyFailed, JobState::Verifying, 10),
        (Failure::RepairFailed, JobState::Repairing, 20),
        (Failure::UnpackFailed, JobState::Extracting, 30),
        (Failure::Password, JobState::Extracting, 30),
    ];
    for (failure, last, post) in cases {
        let t = start_with(behaviour.clone(), 0).await;
        t.sab().next_download(Outcome::Fail(failure)).await;
        // 500 MiB: 10 s.
        let id = t.add(Some("Doomed.2020"), 500).await;
        t.sab().clock().advance(secs(9));
        assert_eq!(t.state(&id).await, JobState::Downloading);
        if post > 0 {
            t.sab().clock().advance(secs(post));
            assert_eq!(t.state(&id).await, last, "{failure:?}");
        }
        t.sab().clock().advance(secs(2));
        let slot = t.history_slot(&id).await.unwrap();
        assert_eq!(slot["status"], "Failed", "{failure:?}");
        assert_eq!(slot["storage"], "");
        let message = slot["fail_message"].as_str().unwrap().to_string();
        let expected = match failure {
            Failure::NotOnServer => {
                "Download failed - Not on your server(s) - https://sabnzbd.org/not-complete"
            }
            Failure::VerifyFailed => {
                "Invalid par2 files or invalid PAR2 parameters, cannot verify or repair"
            }
            Failure::RepairFailed => "",
            Failure::UnpackFailed => "Unpacking failed, CRC error",
            Failure::Password => "Unpacking failed, archive requires a password",
        };
        if failure == Failure::RepairFailed {
            assert!(
                message.starts_with("Repair failed, not enough repair blocks (")
                    && message.ends_with(" short)"),
                "{message}"
            );
        } else {
            assert_eq!(message, expected);
        }
        assert!(t.sab().job(&id).await.unwrap().files.is_empty());
    }
}

#[tokio::test]
async fn each_corrupt_kind_writes_what_it_says() {
    let fixture_bytes = std::fs::read(fixture()).unwrap();
    let release = "Big.Buck.Bunny.2008.1080p-MOCK";
    for kind in [
        CorruptKind::Truncated,
        CorruptKind::WrongExtension,
        CorruptKind::SampleOnly,
        CorruptKind::DifferentTitle,
        CorruptKind::Garbage,
    ] {
        let t = start().await;
        t.sab().next_download(Outcome::Corrupt(kind)).await;
        let id = t.add(Some(release), 50).await;
        t.sab().clock().advance(secs(5));
        let slot = t.history_slot(&id).await.unwrap();
        assert_eq!(
            slot["status"], "Completed",
            "{kind:?}: SABnzbd sees no fault"
        );
        let job = t.sab().job(&id).await.unwrap();
        let [file] = &job.files[..] else {
            panic!("{kind:?}: {:?}", job.files)
        };
        let name = file.file_name().unwrap().to_str().unwrap();
        let bytes = std::fs::read(file).unwrap();
        match kind {
            CorruptKind::Truncated => {
                assert_eq!(name, format!("{release}.mp4"));
                assert_eq!(bytes, fixture_bytes[..fixture_bytes.len() / 2]);
            }
            CorruptKind::WrongExtension => {
                assert_eq!(name, format!("{release}.exe"));
                assert_eq!(bytes, fixture_bytes);
            }
            CorruptKind::SampleOnly => {
                assert_eq!(name, format!("{release}-sample.mp4"));
                assert_eq!(bytes, fixture_bytes);
            }
            CorruptKind::DifferentTitle => {
                assert_eq!(name, "A.Different.Film.1999.mp4");
            }
            CorruptKind::Garbage => {
                assert_eq!(name, format!("{release}.mkv"));
                assert_eq!(bytes.len(), fixture_bytes.len());
                assert_ne!(bytes[..16], fixture_bytes[..16]);
            }
        }
    }
}

#[tokio::test]
async fn a_different_title_is_another_film_of_the_source() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("sintel.mkv");
    std::fs::write(&other, b"sintel bytes").unwrap();
    let media = MediaSource::new(fixture()).with(MediaFile {
        title: "Sintel".into(),
        year: Some(2010),
        path: other,
    });
    let mut config = Config::new(dir.path().join("complete"), media);
    config.clock = Clock::manual();
    let sab = Sabnzbd::new(config);
    sab.next_download(Outcome::Corrupt(CorruptKind::DifferentTitle))
        .await;
    let id = {
        let mut inner = sab.inner.lock().await;
        sab.add(
            &mut inner,
            "Big.Buck.Bunny.2008".into(),
            None,
            Some(MIB),
            false,
        )
    };
    sab.clock().advance(secs(10));
    let job = sab.job(&id).await.unwrap();
    assert_eq!(job.state, JobState::Completed);
    assert_eq!(
        job.files[0].file_name().unwrap().to_str().unwrap(),
        "Sintel.2010.mkv"
    );
    assert_eq!(std::fs::read(&job.files[0]).unwrap(), b"sintel bytes");
    assert_eq!(
        job.storage.unwrap(),
        dir.path().join("complete/Big.Buck.Bunny.2008"),
        "the default category writes into the complete folder"
    );
}

#[tokio::test]
async fn a_second_job_of_the_same_name_gets_its_own_folder() {
    let t = start().await;
    let a = t.add(Some("Twice.2020"), 10).await;
    t.sab().clock().advance(secs(5));
    let b = t.add(Some("Twice.2020"), 10).await;
    t.sab().clock().advance(secs(5));
    let base = t.sab().complete_dir().join("kownip");
    let a = t.sab().job(&a).await.unwrap().storage.unwrap();
    let b = t.sab().job(&b).await.unwrap().storage.unwrap();
    assert_eq!((a, b), (base.join("Twice.2020"), base.join("Twice.2020.1")));
}

// --- choosing outcomes ---

#[tokio::test]
async fn scripted_outcomes_go_first_in_order_then_the_shares() {
    let behaviour = DownloadBehaviour {
        shares: Shares {
            ok: 0.0,
            garbage: 1.0,
            ..Shares::default()
        },
        ..DownloadBehaviour::default()
    };
    let t = start_with(behaviour, 0).await;
    t.sab().next_download(Outcome::Ok).await;
    t.sab()
        .next_download(Outcome::Fail(Failure::Password))
        .await;
    let mut outcomes = Vec::new();
    for _ in 0..3 {
        let id = t.add(None, 10).await;
        outcomes.push(t.sab().job(&id).await.unwrap().outcome);
    }
    assert_eq!(
        outcomes,
        [
            Outcome::Ok,
            Outcome::Fail(Failure::Password),
            Outcome::Corrupt(CorruptKind::Garbage)
        ]
    );

    // A new behaviour applies to the next jobs.
    t.sab().set_behaviour(DownloadBehaviour::default()).await;
    let id = t.add(None, 10).await;
    assert_eq!(t.sab().job(&id).await.unwrap().outcome, Outcome::Ok);
}

/// What a run looks like: each job's id, outcome, speed and state after a
/// while.
async fn run(seed: u64) -> Vec<(String, Outcome, u64, JobState)> {
    let behaviour = DownloadBehaviour {
        speed_jitter: 0.5,
        shares: Shares {
            ok: 1.0,
            stall: 1.0,
            not_on_server: 1.0,
            truncated: 1.0,
            garbage: 1.0,
            ..Shares::default()
        },
        stall: StallShare {
            at: 0.3,
            lasts_secs: 100.0,
            resumes: 0.5,
        },
        ..DownloadBehaviour::default()
    };
    let t = start_with(behaviour, seed).await;
    for _ in 0..12 {
        t.add(None, 1000).await;
    }
    t.sab().clock().advance(secs(25));
    t.sab()
        .jobs()
        .await
        .into_iter()
        .map(|j| (j.nzo_id, j.outcome, j.speed_bytes_per_sec as u64, j.state))
        .collect()
}

#[tokio::test]
async fn the_same_seed_gives_the_same_run() {
    let a = run(7).await;
    assert_eq!(a, run(7).await);
    let b = run(8).await;
    assert_ne!(a, b);
    let kinds: std::collections::HashSet<String> = a
        .iter()
        .map(|(_, o, _, _)| format!("{o:?}").split('(').next().unwrap().to_string())
        .collect();
    assert!(kinds.len() >= 3, "the shares mix outcomes: {kinds:?}");
}

#[test]
fn a_behaviour_reads_from_data_with_defaults_for_what_is_left_out() {
    let b: DownloadBehaviour = serde_json::from_value(serde_json::json!({
        "speed_bytes_per_sec": 1000,
        "shares": {"ok": 3.0, "password": 1.0},
        "stall": {"resumes": 0.0}
    }))
    .unwrap();
    assert_eq!(b.speed_bytes_per_sec, 1000);
    assert_eq!(b.verify_secs, DownloadBehaviour::default().verify_secs);
    assert_eq!(b.shares.password, 1.0);
    assert_eq!(b.shares.garbage, 0.0);
    assert_eq!(b.stall.at, 0.5);
    assert!(serde_json::from_value::<DownloadBehaviour>(serde_json::json!({"sped": 1})).is_err());
    assert_eq!(
        serde_json::from_value::<DownloadBehaviour>(serde_json::json!({})).unwrap(),
        DownloadBehaviour::default()
    );
}

#[test]
fn a_manual_clock_moves_only_when_told() {
    let clock = Clock::manual();
    assert_eq!(clock.now(), 0.0);
    clock.advance(secs(90));
    assert_eq!(clock.now(), 90.0);
}
