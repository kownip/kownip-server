//! The glue between the built-in engines, the importer and storage for
//! on-demand files: [`EngineStreams`] lists an on-demand download's files
//! for the importer and keeps their post lists, and [`EngineOpener`] opens an
//! on-demand file's bytes for vod.

use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

use super::import::{Placed, StreamFile, StreamFiles, StreamSource};
use crate::clients::store::Store as ClientStore;
use crate::downloaders;
use moss_download::{engine_torrent, engine_usenet, ClientKind, STREAM_PREFIX};
use moss_vodengine::storage::stream::{
    CheckError, OnDemand, OpenError, Opener, Stream, Unavailable,
};

/// How long opening a stream may take (a torrent may need peers first).
const OPEN_TIMEOUT: Duration = Duration::from_secs(60);

/// Lists on-demand downloads of the built-in engines.
pub struct EngineStreams {
    usenet: Arc<engine_usenet::UsenetRuntimes>,
    db: moss_platform::db::Db,
}

impl EngineStreams {
    /// Lists on-demand downloads using `usenet` for built-in Usenet jobs;
    /// post lists are kept for the files of `db`.
    pub fn new(
        usenet: Arc<engine_usenet::UsenetRuntimes>,
        db: moss_platform::db::Db,
    ) -> EngineStreams {
        EngineStreams { usenet, db }
    }

    /// The built-in torrent client, which every torrent stream file belongs to.
    async fn torrent_client(&self) -> Result<Option<String>, String> {
        Ok(ClientStore::new(self.db.clone())
            .list_clients()
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|c| c.settings.client_kind() == ClientKind::BuiltinTorrent)
            .map(|c| c.id))
    }
}

#[async_trait]
impl StreamFiles for EngineStreams {
    async fn files(&self, output: &str) -> Result<Vec<StreamFile>, String> {
        if let Some(id) = output.strip_prefix(engine_usenet::STREAM_PREFIX) {
            let engine = self
                .usenet
                .with_job(id)
                .await
                .ok_or_else(|| "the Usenet engine no longer has the job".to_string())?;
            let files = engine
                .files(id)
                .ok_or_else(|| "the job's files are not known".to_string())?;
            return Ok(files
                .into_iter()
                .map(|(path, layout)| StreamFile {
                    path,
                    size: layout.size(),
                    source: StreamSource::Usenet {
                        layout,
                        job: Some(id.to_string()),
                        client: Some(engine.id().to_string()),
                    },
                })
                .collect());
        }
        let hash = output
            .strip_prefix(STREAM_PREFIX)
            .ok_or_else(|| "not an on-demand download".to_string())?;
        let engine = engine_torrent::engine().await.map_err(|e| e.to_string())?;
        let files = engine
            .files(hash)
            .ok_or_else(|| "the torrent's files are not known yet".to_string())?;
        let client = self.torrent_client().await?;
        Ok(files
            .into_iter()
            .map(|f| StreamFile {
                path: f.path,
                size: f.size,
                source: StreamSource::Torrent {
                    hash: hash.to_string(),
                    file: f.index,
                    client: client.clone(),
                },
            })
            .collect())
    }

    async fn keep(&self, file: &StreamFile, at: Placed<'_>) -> Result<(), String> {
        let StreamSource::Usenet { layout, job, .. } = &file.source else {
            return Ok(());
        };
        let database = crate::database_id::get(&self.db)
            .await
            .map_err(|e| e.to_string())?;
        let header = engine_usenet::LayoutHeader {
            database,
            file_id: at.file_id.to_string(),
            library_id: at.library_id.to_string(),
            library_root: at.library_root.to_string(),
            rel_path: at.rel_path.to_string(),
            name: file.path.clone(),
            size: layout.size(),
            job: job.clone(),
            layout_key: layout.key().to_string(),
            target: at.target.and_then(|t| serde_json::from_str(t).ok()),
        };
        let (usenet, layout) = (Arc::clone(&self.usenet), layout.clone());
        tokio::task::spawn_blocking(move || usenet.store_layout(&header, &layout))
            .await
            .map_err(|e| e.to_string())?
            .map(|_| ())
            .map_err(|e| format!("cannot keep the post list: {e}"))
    }
}

/// Opens on-demand files on the app's runtime.
pub struct EngineOpener {
    runtime: tokio::runtime::Handle,
    usenet: Arc<engine_usenet::UsenetRuntimes>,
    clients: Option<ClientStore>,
}

impl EngineOpener {
    /// An opener that drives the engines on `runtime`, using the downloaders
    /// in `usenet` for Usenet files.
    pub fn new(
        runtime: tokio::runtime::Handle,
        usenet: Arc<engine_usenet::UsenetRuntimes>,
    ) -> EngineOpener {
        EngineOpener {
            runtime,
            usenet,
            clients: None,
        }
    }

    /// Checks files against the download clients in `clients`: a Usenet file
    /// is served by its own on-demand Usenet client, else by any enabled one
    /// ([`downloaders::for_stream`]); a torrent file requires the built-in
    /// torrent client. Without a store, a Usenet file reads through its own
    /// downloader when it runs, else any running one with an account.
    pub fn with_clients(mut self, clients: ClientStore) -> EngineOpener {
        self.clients = Some(clients);
        self
    }
}

/// What a file's source is, once [`source`] found it set up.
enum Source {
    /// The downloader that serves the Usenet file.
    Usenet(Arc<engine_usenet::UsenetRuntime>),
    /// A torrent file with the built-in torrent client set up.
    Torrent,
}

/// Finds the source of `stream` without network: the engine must be set up
/// in this process and its download client must still exist. A client store
/// that cannot be read is an error (not [`Unavailable`]).
async fn source(
    clients: Option<&ClientStore>,
    usenet: &engine_usenet::UsenetRuntimes,
    stream: &OnDemand,
) -> Result<Source, OpenError> {
    match stream {
        OnDemand::Usenet { client, .. } => {
            let Some(clients) = clients else {
                let own = match client {
                    Some(id) => usenet.get(id).await,
                    None => None,
                };
                let runtime = match own {
                    Some(own) => Some(own),
                    None => usenet.all().await.into_iter().find(|r| r.has_providers()),
                };
                return runtime
                    .map(Source::Usenet)
                    .ok_or(Unavailable::ProviderRemoved.into());
            };
            match downloaders::for_stream(&clients.db(), usenet, client.as_deref()).await {
                Ok((runtime, _)) => Ok(Source::Usenet(runtime)),
                Err(downloaders::Unserved::NoDownloader) => {
                    Err(Unavailable::ProviderRemoved.into())
                }
                Err(downloaders::Unserved::Failed(e)) => Err(OpenError::Failed(e)),
            }
        }
        OnDemand::Torrent { hash, .. } => {
            if !engine_torrent::configured() {
                return Err(Unavailable::EngineStopped.into());
            }
            if let Some(clients) = clients {
                let list = clients.list_clients().await.map_err(|e| {
                    OpenError::Failed(format!("cannot read the download clients: {e}"))
                })?;
                if !list
                    .iter()
                    .any(|c| c.settings.client_kind() == ClientKind::BuiltinTorrent)
                {
                    return Err(Unavailable::TorrentRemoved.into());
                }
            }
            // A running engine knows its torrents; one not started yet is
            // asked when the file opens.
            if engine_torrent::running().is_some_and(|e| !e.has(hash)) {
                return Err(Unavailable::TorrentRemoved.into());
            }
            Ok(Source::Torrent)
        }
    }
}

#[async_trait]
impl Opener for EngineOpener {
    async fn check(&self, stream: &OnDemand) -> Result<(), CheckError> {
        match source(self.clients.as_ref(), &self.usenet, stream).await {
            Ok(Source::Usenet(_)) => {
                if let OnDemand::Usenet {
                    file_id,
                    layout_key,
                    ..
                } = stream
                {
                    // Loads the post list once; the open then finds it cached.
                    self.usenet
                        .load_layout(file_id, layout_key)
                        .await
                        .map_err(|e| CheckError::InvalidLayout(e.to_string()))?;
                }
                Ok(())
            }
            Ok(Source::Torrent) => Ok(()),
            Err(OpenError::Unavailable(u)) => Err(u.into()),
            // Not a fact about the source: the open reports it.
            Err(OpenError::Failed(e)) => {
                tracing::warn!(error = %e, "stream: cannot check the file's source");
                Ok(())
            }
        }
    }

    fn open(
        &self,
        stream: &OnDemand,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError> {
        self.open_as(stream, false)
    }

    fn open_for_save(
        &self,
        stream: &OnDemand,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError> {
        self.open_as(stream, true)
    }
}

impl EngineOpener {
    /// Opens `stream` to play it, or for a `save`.
    fn open_as(
        &self,
        stream: &OnDemand,
        save: bool,
    ) -> Result<(Pin<Box<dyn Stream>>, tokio::runtime::Handle), OpenError> {
        let stream = stream.clone();
        let clients = self.clients.clone();
        let usenet = Arc::clone(&self.usenet);
        let (tx, rx) = std::sync::mpsc::channel();
        self.runtime.spawn(async move {
            let result = async {
                let found = source(clients.as_ref(), &usenet, &stream).await?;
                match (stream, found) {
                    (OnDemand::Torrent { hash, file, .. }, _) => {
                        let engine = engine_torrent::engine()
                            .await
                            .map_err(|e| OpenError::Failed(e.to_string()))?;
                        if !engine.has(&hash) {
                            return Err(Unavailable::TorrentRemoved.into());
                        }
                        engine
                            .open_file(&hash, file)
                            .await
                            .map_err(|e| OpenError::Failed(e.to_string()))
                    }
                    (
                        OnDemand::Usenet {
                            file_id,
                            layout_key,
                            name,
                            job,
                            ..
                        },
                        Source::Usenet(runtime),
                    ) => {
                        let job = job.as_deref();
                        match save {
                            true => {
                                runtime
                                    .open_for_save(&file_id, &layout_key, &name, job)
                                    .await
                            }
                            false => runtime.open_stream(&file_id, &layout_key, &name, job).await,
                        }
                        .map_err(|e| OpenError::Failed(e.to_string()))
                    }
                    (OnDemand::Usenet { .. }, Source::Torrent) => {
                        unreachable!("a Usenet file checked as a torrent")
                    }
                }
            }
            .await;
            let _ = tx.send(result);
        });
        // An engine that cannot open in time is waiting for peers or a
        // provider that does not answer.
        let stream = rx.recv_timeout(OPEN_TIMEOUT).map_err(|e| match e {
            std::sync::mpsc::RecvTimeoutError::Timeout => {
                OpenError::Unavailable(Unavailable::ProviderUnreachable)
            }
            std::sync::mpsc::RecvTimeoutError::Disconnected => {
                OpenError::Failed("the engine stopped opening the file".to_string())
            }
        })??;
        Ok((stream, self.runtime.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> (tempfile::TempDir, Arc<engine_usenet::UsenetRuntimes>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let rt = Arc::new(engine_usenet::UsenetRuntimes::new(dir.path().to_path_buf()));
        (dir, rt)
    }

    fn usenet_file(file_id: &str, key: &str) -> OnDemand {
        OnDemand::Usenet {
            file_id: file_id.to_string(),
            layout_key: key.to_string(),
            size: 10,
            name: "a.mkv".to_string(),
            job: None,
            client: None,
        }
    }

    #[tokio::test]
    async fn check_loads_the_post_list_only_when_a_provider_is_present() {
        let (_dir, usenet) = runtime();
        let opener = EngineOpener::new(tokio::runtime::Handle::current(), Arc::clone(&usenet));

        // Without any provider configured, availability wins over the post list.
        assert_eq!(
            opener.check(&usenet_file("file-1", "k")).await,
            Err(CheckError::Unavailable(Unavailable::ProviderRemoved))
        );

        usenet
            .ensure(&engine_usenet::DownloaderConfig {
                id: "od".to_string(),
                servers: vec![engine_usenet::Server {
                    id: "a".to_string(),
                    host: "news.example".to_string(),
                    port: 563,
                    tls: true,
                    username: String::new(),
                    password: String::new(),
                    connections: 2,
                    idle_connections: 0,
                    priority: 0,
                }],
                active_jobs: moss_download::ActiveJobs::All,
                pause: None,
                speed_limit: None,
            })
            .await
            .expect("start the downloader");

        // No blob kept for the file: its post list cannot be read.
        assert!(matches!(
            opener.check(&usenet_file("file-1", "k")).await,
            Err(CheckError::InvalidLayout(_))
        ));

        // A kept post list passes without the network.
        let layout = engine_usenet::StoredLayout::from_json(
            r#"{"kind":"plain","layout":{"version":1,"segments":[{"message_id":"a@b","size":10}]}}"#,
        )
        .expect("layout");
        let header = engine_usenet::LayoutHeader {
            database: "db".into(),
            file_id: "file-2".into(),
            library_id: "lib".into(),
            library_root: "/media".into(),
            rel_path: "a.mkv".into(),
            name: "a.mkv".into(),
            size: 10,
            job: None,
            layout_key: layout.key().to_string(),
            target: None,
        };
        usenet.store_layout(&header, &layout).expect("keep");
        assert_eq!(
            opener.check(&usenet_file("file-2", layout.key())).await,
            Ok(())
        );
        // A row naming another list than the blob holds is refused.
        assert!(matches!(
            opener.check(&usenet_file("file-2", "0000")).await,
            Err(CheckError::InvalidLayout(_))
        ));
    }
}
