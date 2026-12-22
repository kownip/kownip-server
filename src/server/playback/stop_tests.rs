use std::collections::BTreeMap;

use super::*;
use moss_platform::timestamp::Duration;

fn open(registry: &Registry, user: &str, file: &str, mode: &str, now: Timestamp) -> String {
    let mut session = sessions::Session::default();
    session.user.id = user.to_string();
    session.file_id = file.to_string();
    session.mode = mode.to_string();
    session.expires_at = now.add(Duration(3600 * 1_000_000_000));
    registry.start(session, now)
}

/// The last viewer of a transcoded file releases its runs; a viewer with
/// company and a remux do not.
#[tokio::test]
async fn stop_releases_only_after_the_last_transcode_viewer() {
    let now = Timestamp(1_793_275_200_000);
    let registry = Registry::new(Duration(30 * 1_000_000_000), Duration(300 * 1_000_000_000));
    let engine = Arc::new(kownip_mocks::vod::new(BTreeMap::new()).build());
    let h = PlaybackStop::new(engine.clone());
    let ada_1 = open(&registry, "ada", "f1", "transcode", now);
    let ada_2 = open(&registry, "ada", "f1", "transcode", now);
    let bo = open(&registry, "bo", "f2", "remux", now);

    let stop = |who: &str, id: &str| registry.stop(id, who, now).expect("stopped");

    h.stopped("ada", &stop("ada", &ada_1)).await;
    assert!(engine.released().is_empty(), "ada still plays f1 elsewhere");
    h.stopped("ada", &stop("ada", &ada_2)).await;
    assert_eq!(engine.released(), vec!["f1".to_string()]);
    h.stopped("bo", &stop("bo", &bo)).await;
    assert_eq!(
        engine.released(),
        vec!["f1".to_string()],
        "a remux has no runs"
    );
}
