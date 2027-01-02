//! Downloading candidate artwork into the data directory. Port of
//! `internal/catalog/metadata/images.go`.
//!
//! A plain GET, no resizing: the provider serves each size, and moss stores
//! the one it asked for.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::{Error, ImageRef, MovieInfo, Result, Service};
use moss_catalog::Image;

/// The largest image moss will store.
pub const MAX_IMAGE_BYTES: usize = 20 << 20;

fn image_exts() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| {
        HashMap::from([
            ("image/jpeg", ".jpg"),
            ("image/png", ".png"),
            ("image/webp", ".webp"),
        ])
    })
}

/// Resolves a stored relative path under the data directory, or `None` if it
/// would escape it.
pub(super) fn safe_rel(data_dir: &str, rel: &str) -> Option<std::path::PathBuf> {
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.split('/').any(|part| part == ".." || part == ".")
    {
        return None;
    }
    Some(std::path::Path::new(data_dir).join(rel))
}

impl Service {
    /// Deletes image files whose rows are gone. A missing file is fine; a path
    /// outside the data directory is skipped.
    pub(super) fn remove_image_files(&self, paths: &[String]) {
        for rel in paths {
            let Some(path) = safe_rel(&self.data_dir, rel) else {
                tracing::warn!(path = rel, "metadata: image path escapes data directory");
                continue;
            };
            moss_catalog::image_sizes::remove_variants(&self.data_dir, rel);
            if let Err(e) = std::fs::remove_file(&path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(path = %path.display(), error = %e, "metadata: remove image");
                }
            }
        }
    }
}

/// Result of a still cleanup pass.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct CleanStats {
    /// Number of files evicted.
    pub evicted: usize,
    /// Known bytes freed.
    pub freed_bytes: i64,
}

impl Service {
    fn remove_still_file(&self, rel: &str) -> Result<()> {
        if rel.is_empty() {
            return Ok(());
        }
        let Some(path) = safe_rel(&self.data_dir, rel) else {
            return Err(Error::message("metadata: invalid still path"));
        };
        moss_catalog::image_sizes::remove_variants(&self.data_dir, rel);
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(Error::Message(error.to_string())),
        }
    }

    /// Applies the current retention policy to stored stills.
    pub async fn clean_stills(&self) -> Result<CleanStats> {
        let policy = self.still_policy.load();
        let mut images = self.store.stored_stills().await?;
        let mut stats = CleanStats::default();
        if policy.off {
            let paths = self
                .store
                .delete_images_of_kind(moss_catalog::IMAGE_STILL)
                .await?;
            for path in &paths {
                if let Err(error) = self.remove_still_file(path) {
                    tracing::warn!(%error, "metadata: could not delete still");
                }
            }
            stats.evicted = images.len();
            stats.freed_bytes = images.iter().map(|i| i.size_bytes.unwrap_or(0)).sum();
        } else {
            let mut total: i64 = images.iter().map(|i| i.size_bytes.unwrap_or(0)).sum();
            let cutoff = (self.now)()
                .0
                .saturating_sub(policy.max_age.nanos() / 1_000_000);
            // Expired ones first, then never viewed, then the least recently viewed.
            images.sort_by_key(|i| {
                (
                    policy.max_age.nanos() <= 0
                        || i.last_viewed_at.unwrap_or(i.created_at).0 >= cutoff,
                    i.last_viewed_at.is_some(),
                    i.last_viewed_at.unwrap_or(i.created_at).0,
                )
            });
            for image in images {
                let expired = policy.max_age.nanos() > 0
                    && image.last_viewed_at.unwrap_or(image.created_at).0 < cutoff;
                if expired || (policy.max_bytes > 0 && total > policy.max_bytes) {
                    // One bad path must not stop the rest of the clean-up.
                    if let Err(error) = self.remove_still_file(&image.file_path) {
                        tracing::warn!(%error, image = %image.id, "metadata: could not delete still");
                        continue;
                    }
                    self.store.evict_image(&image.id).await?;
                    let bytes = image.size_bytes.unwrap_or(0);
                    total -= bytes;
                    stats.evicted += 1;
                    stats.freed_bytes += bytes;
                }
            }
        }
        if stats.evicted > 0 {
            tracing::info!(
                evicted = stats.evicted,
                freed_bytes = stats.freed_bytes,
                "metadata: cleaned stills"
            );
        }
        Ok(stats)
    }
}

/// Keeps host and path only; query strings often carry credentials.
pub(super) fn redact(raw: &str) -> String {
    match reqwest::Url::parse(raw) {
        Ok(url) => format!("{}{}", url.host_str().unwrap_or_default(), url.path()),
        Err(_) => "(invalid url)".to_string(),
    }
}

/// Pairs an image kind with the candidate refs to choose from.
#[derive(Clone)]
pub(super) struct ImageKinds {
    pub kind: String,
    pub refs: Vec<ImageRef>,
}

impl Service {
    /// Downloads the best poster, backdrop and logo of a movie onto its art
    /// owner (see [`moss_catalog::image_owner::art_owner`]).
    pub(super) async fn refresh_images(
        &self,
        owner_kind: &str,
        owner_id: &str,
        m: &MovieInfo,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        self.refresh_images_for(
            owner_kind,
            owner_id,
            vec![
                ImageKinds {
                    kind: moss_catalog::IMAGE_POSTER.to_string(),
                    refs: m.posters.clone(),
                },
                ImageKinds {
                    kind: moss_catalog::IMAGE_BACKDROP.to_string(),
                    refs: m.backdrops.clone(),
                },
                ImageKinds {
                    kind: moss_catalog::IMAGE_LOGO.to_string(),
                    refs: m.logos.clone(),
                },
            ],
            cancel,
        )
        .await
    }

    /// Replaces one owner's credits and brings the credited people's photos
    /// up to date (see [`Self::refresh_person_photos`]).
    pub(super) async fn store_credits(
        &self,
        owner_kind: &str,
        owner_id: &str,
        provider: &str,
        credits: &[moss_catalog::Credit],
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let people = self
            .store
            .replace_credits(owner_kind, owner_id, provider, credits)
            .await
            .map_err(|e| {
                Error::Catalog(e).context(&format!("metadata: replace {owner_kind} credits"))
            })?;
        self.refresh_person_photos(&people, cancel).await
    }

    /// Downloads each person's photo, unless the stored one has the same
    /// source. A person whose URL is now empty loses the stored photo.
    /// Download failures are logged; store errors and cancellation return.
    pub(super) async fn refresh_person_photos(
        &self,
        people: &[moss_catalog::PersonPhoto],
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        for person in people {
            if cancel.is_cancelled() {
                return Err(Error::Canceled);
            }
            if person.profile_url.is_empty() {
                let existing = self
                    .store
                    .list_images(moss_catalog::OWNER_PERSON, &person.person_id)
                    .await
                    .map_err(|e| Error::Catalog(e).context("metadata: list images"))?;
                if let Some(old) = existing
                    .iter()
                    .find(|i| i.kind == moss_catalog::IMAGE_PROFILE)
                {
                    self.store
                        .replace_images(
                            moss_catalog::OWNER_PERSON,
                            &person.person_id,
                            moss_catalog::IMAGE_PROFILE,
                            &[],
                        )
                        .await
                        .map_err(|e| Error::Catalog(e).context("metadata: replace images"))?;
                    self.remove_image_files(std::slice::from_ref(&old.file_path));
                }
                continue;
            }
            self.refresh_images_for(
                moss_catalog::OWNER_PERSON,
                &person.person_id,
                vec![ImageKinds {
                    kind: moss_catalog::IMAGE_PROFILE.to_string(),
                    refs: vec![ImageRef {
                        url: person.profile_url.clone(),
                        ..ImageRef::default()
                    }],
                }],
                cancel,
            )
            .await?;
        }
        Ok(())
    }

    /// Downloads the first candidate of each kind for one owner. Failures are
    /// logged and leave the previous record in place; only store errors are
    /// returned.
    pub(super) async fn refresh_images_for(
        &self,
        owner_kind: &str,
        owner_id: &str,
        kinds: Vec<ImageKinds>,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<()> {
        let existing = self
            .store
            .list_images(owner_kind, owner_id)
            .await
            .map_err(|e| Error::Catalog(e).context("metadata: list images"))?;
        for kind in kinds {
            let old = existing.iter().find(|image| image.kind == kind.kind);
            if kind.kind == moss_catalog::IMAGE_STILL && self.still_policy.load().off {
                if let Some(old) = old {
                    self.remove_image_files(std::slice::from_ref(&old.file_path));
                    self.store
                        .replace_images(owner_kind, owner_id, &kind.kind, &[])
                        .await?;
                }
                continue;
            }
            let Some(source) = kind.refs.first().map(|r| r.url.clone()) else {
                continue;
            };
            if kind.kind == moss_catalog::IMAGE_STILL
                && self.still_policy.load().max_age.nanos() > 0
            {
                if old.is_none_or(|image| image.source_url != source) {
                    if let Some(old) = old {
                        self.remove_image_files(std::slice::from_ref(&old.file_path));
                    }
                    let image = Image {
                        owner_kind: owner_kind.to_owned(),
                        owner_id: owner_id.to_owned(),
                        kind: kind.kind.clone(),
                        source_url: source,
                        ..Image::default()
                    };
                    self.store
                        .replace_images(owner_kind, owner_id, &kind.kind, &[image])
                        .await?;
                }
                continue;
            }
            if let Some(old) = old {
                if old.source_url == source {
                    if let Some(path) = safe_rel(&self.data_dir, &old.file_path) {
                        if let Ok(meta) = tokio::fs::metadata(&path).await {
                            if meta.is_file() {
                                continue;
                            }
                        }
                    }
                }
            }
            let rel = match self.download(owner_id, &kind.kind, &source, cancel).await {
                Ok(rel) => rel,
                Err(e) => {
                    tracing::warn!(
                        owner_kind,
                        owner = owner_id,
                        kind = %kind.kind,
                        url = %redact(&source),
                        "image download failed: {e}"
                    );
                    continue;
                }
            };
            let image = Image {
                owner_kind: owner_kind.to_string(),
                owner_id: owner_id.to_string(),
                kind: kind.kind.clone(),
                file_path: rel.clone(),
                source_url: source.clone(),
                created_at: (self.now)(),
                size_bytes: match safe_rel(&self.data_dir, &rel) {
                    Some(path) => tokio::fs::metadata(path)
                        .await
                        .ok()
                        .and_then(|m| i64::try_from(m.len()).ok()),
                    None => None,
                },
                ..Image::default()
            };
            self.store
                .replace_images(owner_kind, owner_id, &kind.kind, &[image])
                .await
                .map_err(|e| Error::Catalog(e).context("metadata: replace images"))?;
            // The extension may differ from the old file's; drop the orphan.
            // Its smaller copies go either way: they show the old artwork.
            if let Some(old) = old {
                moss_catalog::image_sizes::remove_variants(&self.data_dir, &old.file_path);
                if old.file_path != rel {
                    if let Some(path) = safe_rel(&self.data_dir, &old.file_path) {
                        let _ = tokio::fs::remove_file(path).await;
                    }
                }
            }
        }
        Ok(())
    }

    /// Fetches `src` into `<data_dir>/images/<owner_id>/<kind><ext>` atomically
    /// and returns the slash-separated path relative to the data directory.
    async fn download(
        &self,
        owner_id: &str,
        kind: &str,
        src: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<String> {
        // Go builds the request with the task's context, so a cancelled
        // refresh sends nothing.
        if cancel.is_cancelled() {
            return Err(Error::Canceled);
        }
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(Error::Canceled),
            response = self.client.get(src).send() => response.map_err(|e| {
                // reqwest's error embeds the URL; keep only the cause's text.
                Error::Message(e.to_string())
            })?,
        };
        let status = response.status();
        if status != reqwest::StatusCode::OK {
            return Err(Error::message(format!("status {}", status.as_u16())));
        }
        let media_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(|value| {
                value
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        let Some(ext) = image_exts().get(media_type.as_str()) else {
            return Err(Error::message(format!(
                "unsupported content type {media_type:?}"
            )));
        };
        if response
            .content_length()
            .is_some_and(|length| length as usize > MAX_IMAGE_BYTES)
        {
            return Err(Error::message("image too large"));
        }

        let dir = std::path::Path::new(&self.data_dir)
            .join("images")
            .join(owner_id);
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| Error::Message(e.to_string()))?;
        let tmp = dir.join(format!("{kind}.{}.tmp", random_suffix()));
        let mut body = response;
        let mut written: usize = 0;
        let mut file = tokio::fs::File::create(&tmp)
            .await
            .map_err(|e| Error::Message(e.to_string()))?;
        let result: Result<()> = async {
            while let Some(chunk) = body
                .chunk()
                .await
                .map_err(|e| Error::Message(e.to_string()))?
            {
                written += chunk.len();
                if written > MAX_IMAGE_BYTES {
                    return Err(Error::message("image too large"));
                }
                tokio::io::AsyncWriteExt::write_all(&mut file, &chunk)
                    .await
                    .map_err(|e| Error::Message(e.to_string()))?;
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .map_err(|e| Error::Message(e.to_string()))?;
        drop(file);

        if cancel.is_cancelled() {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(Error::Canceled);
        }
        let final_path = dir.join(format!("{kind}{ext}"));
        if let Err(e) = set_mode_644(&tmp).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(Error::Message(e));
        }
        if let Err(e) = tokio::fs::rename(&tmp, &final_path).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(Error::Message(e.to_string()));
        }
        Ok(format!("images/{owner_id}/{kind}{ext}"))
    }
}

fn random_suffix() -> String {
    moss_platform::random::hex(8)
}

#[cfg(unix)]
async fn set_mode_644(path: &std::path::Path) -> std::result::Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(unix))]
async fn set_mode_644(_path: &std::path::Path) -> std::result::Result<(), String> {
    Ok(())
}

/// The downloads that run, by owner. A receiver closes when its download has
/// ended.
type BusyStills = std::collections::HashMap<(String, String), tokio::sync::watch::Receiver<()>>;

/// Coalesces background requests for missing full-size stills.
pub struct StillDownloads {
    service: std::sync::Arc<Service>,
    busy: std::sync::Arc<std::sync::Mutex<BusyStills>>,
    background: moss_platform::background::Background,
}

impl StillDownloads {
    /// Creates a downloader for the metadata service; downloads run on
    /// `background`.
    pub fn new(
        service: std::sync::Arc<Service>,
        background: moss_platform::background::Background,
    ) -> Self {
        Self {
            service,
            busy: Default::default(),
            background,
        }
    }
}

impl moss_catalog::StillFetcher for StillDownloads {
    fn fetch(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        if self.service.still_policy.load().off || !super::service::safe_id(owner_id) {
            return Box::pin(std::future::ready(()));
        }
        // Nothing is ever sent: the wait is for the sender to go.
        let wait = |mut running: tokio::sync::watch::Receiver<()>| {
            Box::pin(async move { while running.changed().await.is_ok() {} })
        };
        let key = (owner_kind.to_owned(), owner_id.to_owned());
        let (done, running) = tokio::sync::watch::channel(());
        {
            let mut busy = self.busy.lock().expect("still downloads lock");
            if let Some(running) = busy.get(&key) {
                return wait(running.clone());
            }
            busy.insert(key.clone(), running.clone());
        }
        let service = self.service.clone();
        let busy = self.busy.clone();
        self.background.spawn("still.download", async move {
            struct Guard(
                std::sync::Arc<std::sync::Mutex<BusyStills>>,
                (String, String),
            );
            impl Drop for Guard {
                fn drop(&mut self) {
                    self.0.lock().expect("still downloads lock").remove(&self.1);
                }
            }
            // Dropped after the guard: who waits finds the download gone.
            let _done = done;
            let _guard = Guard(busy, key.clone());
            let result: Result<()> = async {
                let images = service.store.list_images(&key.0, &key.1).await?;
                let Some(mut image) = images
                    .into_iter()
                    .find(|i| i.kind == moss_catalog::IMAGE_STILL)
                else {
                    return Ok(());
                };
                if let Some(path) = safe_rel(&service.data_dir, &image.file_path) {
                    if tokio::fs::metadata(path).await.is_ok_and(|m| m.is_file()) {
                        return Ok(());
                    }
                }
                let rel = service
                    .download(
                        &key.1,
                        moss_catalog::IMAGE_STILL,
                        &image.source_url,
                        &tokio_util::sync::CancellationToken::new(),
                    )
                    .await?;
                image.size_bytes = match safe_rel(&service.data_dir, &rel) {
                    Some(path) => tokio::fs::metadata(path)
                        .await
                        .ok()
                        .and_then(|m| i64::try_from(m.len()).ok()),
                    None => None,
                };
                image.file_path = rel;
                image.created_at = (service.now)();
                service
                    .store
                    .replace_images(&key.0, &key.1, moss_catalog::IMAGE_STILL, &[image])
                    .await?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                tracing::warn!(%error, "metadata: still download failed");
            }
        });
        wait(running)
    }
}
