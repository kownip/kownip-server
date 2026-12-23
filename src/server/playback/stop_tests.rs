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

/// Each stop releases what that session used, also while the user or somebody
/// else plays the same file: vod knows which runs are shared.
#[tokio::test]
async fn a_stop_releases_the_sessions_own_runs() {
    let now = Timestamp(1_793_275_200_000);
    let registry = Registry::new(Duration(30 * 1_000_000_000), Duration(300 * 1_000_000_000));
    let engine = Arc::new(kownip_mocks::vod::new(BTreeMap::new()).build());
    let h = PlaybackStop::new(engine.clone());
    let ada_1 = open(&registry, "ada", "f1", "transcode", now);
    let _ada_2 = open(&registry, "ada", "f1", "transcode", now);
    let bo = open(&registry, "bo", "f1", "transcode", now);

    let stop = |who: &str, id: &str| registry.stop(id, who, now).expect("stopped");

    h.stopped("ada", &stop("ada", &ada_1)).await;
    assert_eq!(engine.released(), vec![ada_1.clone()]);
    h.stopped("bo", &stop("bo", &bo)).await;
    assert_eq!(engine.released(), vec![ada_1, bo]);
}
