use std::collections::BTreeMap;

use super::*;
use crate::settings::service::Stored;
use moss_platform::config::BoxFuture;

fn open(path: impl Into<PathBuf>) -> Result<FileStore, Error> {
    let settings = moss_config::Registry::new(moss_config::Config::default());
    FileStore::open(path, Arc::new(settings))
}

fn store(dir: &tempfile::TempDir) -> FileStore {
    open(dir.path().join("settings.toml")).expect("open")
}

/// A database stand-in that can be told to fail.
#[derive(Default)]
struct FakeDb {
    rows: std::sync::Mutex<BTreeMap<String, String>>,
    fail: std::sync::atomic::AtomicBool,
}

impl Stored for FakeDb {
    fn all(&self) -> BoxFuture<'_, Result<BTreeMap<String, String>, Error>> {
        Box::pin(async move { Ok(self.rows.lock().unwrap().clone()) })
    }

    fn apply(
        &self,
        set: BTreeMap<String, String>,
        remove: Vec<String>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(Error::new("database down"));
            }
            let mut rows = self.rows.lock().unwrap();
            rows.extend(set);
            for key in remove {
                rows.remove(&key);
            }
            Ok(())
        })
    }
}

fn split(dir: &tempfile::TempDir) -> (Split, std::sync::Arc<FakeDb>) {
    let db = std::sync::Arc::new(FakeDb::default());
    let file = std::sync::Arc::new(store(dir));
    (Split::new(file, db.clone()), db)
}

#[tokio::test]
async fn secrets_go_to_the_database_and_the_rest_to_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let (split, db) = split(&dir);
    let set = BTreeMap::from([
        ("KOWNIP_JOBS_WORKERS".to_string(), "3".to_string()),
        (
            "KOWNIP_METADATA_TMDB_API_KEY".to_string(),
            "abc".to_string(),
        ),
    ]);
    split.apply(set, vec![]).await.unwrap();

    let rows = db.rows.lock().unwrap().clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows["KOWNIP_METADATA_TMDB_API_KEY"], "abc");
    let file = store(&dir).all();
    assert_eq!(file.len(), 1);
    assert_eq!(file["KOWNIP_JOBS_WORKERS"], "3");

    let all = split.all().await.unwrap();
    assert_eq!(all.len(), 2);
}

/// A server that updates itself starts with the settings an earlier version
/// wrote. The next save drops the ones that do not exist any more.
#[test]
fn a_setting_of_an_earlier_version_does_not_stop_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    std::fs::write(
        &path,
        "[transcode]\nmax_concurrent = 2\nmax_streams = 4\n\n[jobs]\nworkers = 3\n",
    )
    .unwrap();
    let store = open(&path).expect("open");
    let workers = BTreeMap::from([("KOWNIP_JOBS_WORKERS".to_string(), "3".to_string())]);
    assert_eq!(store.all(), workers);
    let limit = BTreeMap::from([(
        "KOWNIP_TRANSCODE_MAX_CONVERSIONS".to_string(),
        "-1".to_string(),
    )]);
    store.apply(&limit, &[]).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("max_streams"), "{text}");
    assert_eq!(
        open(&path).expect("open again").all()["KOWNIP_TRANSCODE_MAX_CONVERSIONS"],
        "-1"
    );
}
