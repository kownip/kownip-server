//! Smaller copies of stored artwork, made on request (`?w=` on the image
//! routes) and kept on disk.
//!
//! A copy of the image stored at `<data_dir>/<rel>` lives in the folder
//! `<data_dir>/cache/<rel>/`, named `w<width>-<mtime_ms>-<bytes>.<jpg|png>`.
//! The source's modification time and size are part of the name: a refresh
//! writes the new artwork over the same path, and the old copies must not be
//! served for it. Making a copy deletes the folder's copies of an older
//! source; deleting the source deletes the folder ([`remove_variants`]).

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageReader};

use moss_platform::api::{self, Failure};

/// The widths a copy can have. A requested width snaps up to the next one.
pub const WIDTHS: [u32; 5] = [320, 640, 960, 1280, 1920];

/// The folder under the data directory that holds the copies, each at the path of its image
/// (`images/...`), and beside them what else kownip can make or fetch again.
pub const CACHE_DIR: &str = "cache";

const JPEG_QUALITY: u8 = 82;
const FILTER: FilterType = FilterType::CatmullRom;

/// Parses the `w` query value. `Ok(None)` serves the original: `w` is absent
/// or above the largest width. Otherwise the smallest width in [`WIDTHS`]
/// that is at least `w`. A `w` that is not a positive integer is a 400
/// `invalid_width`.
pub fn requested_width(raw: Option<&str>) -> Result<Option<u32>, Failure> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let bad = |got: api::Got| -> Failure {
        api::Invalid::new("w", api::Expected::Integer, got)
            .min(1)
            .error(crate::codes::INVALID_WIDTH, "w must be a positive integer")
            .into()
    };
    if raw.is_empty() {
        return Err(bad(api::Got::Missing));
    }
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad(api::Got::of_integer(raw)));
    }
    // All digits: only an overflow fails, and that is above every width.
    let value = raw.parse::<u64>().unwrap_or(u64::MAX);
    if value == 0 {
        return Err(bad(api::Got::OutOfRange));
    }
    Ok(snap(value))
}

/// The smallest width in [`WIDTHS`] that is at least `w`, or `None` above them.
pub fn snap(w: u64) -> Option<u32> {
    WIDTHS.iter().copied().find(|&width| u64::from(width) >= w)
}

/// What identifies one version of a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// Modification time, milliseconds since the epoch.
    pub modified_ms: i64,
    /// Size in bytes.
    pub len: u64,
}

impl Stamp {
    /// The stamp of a file's metadata.
    pub fn of(metadata: &std::fs::Metadata) -> Stamp {
        let modified_ms = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or_default();
        Stamp {
            modified_ms,
            len: metadata.len(),
        }
    }

    fn suffix(self) -> String {
        format!("-{}-{}.", self.modified_ms, self.len)
    }
}

/// A smaller copy of an image.
#[derive(Debug, Clone)]
pub struct Variant {
    /// The encoded image.
    pub bytes: Vec<u8>,
    /// `image/jpeg` or `image/png`.
    pub content_type: &'static str,
}

/// The copy of the image stored at `rel` (relative to `data_dir`, already
/// checked to be local) at `width`, made on first use and read from the
/// cache after. `Ok(None)` when the original should be served: the source is
/// not wider than `width` (no upscaling), or it does not decode.
pub async fn variant(
    data_dir: &Path,
    rel: &str,
    stamp: Stamp,
    width: u32,
) -> std::io::Result<Option<Variant>> {
    let source = data_dir.join(rel);
    let dir = data_dir.join(CACHE_DIR).join(rel);
    let base = format!("w{width}{}", stamp.suffix());
    if let Some(found) = read_cached(&dir, &base).await? {
        return Ok(Some(found));
    }
    // One maker per copy; the others wait for it and read its file.
    let key = dir.join(&base);
    let lock = key_lock(&key);
    let made = {
        let _guard = lock.lock().await;
        match read_cached(&dir, &base).await? {
            Some(found) => Ok(Some(found)),
            None => {
                let (dir, base) = (dir.clone(), base.clone());
                tokio::task::spawn_blocking(move || make(&source, &dir, &base, stamp, width))
                    .await
                    .map_err(std::io::Error::other)?
            }
        }
    };
    release_lock(&key, lock);
    made
}

/// Deletes every cached copy of the image stored at `rel`. For the places
/// that delete a source file. A path that is not local is skipped.
pub fn remove_variants(data_dir: &str, rel: &str) {
    let rel_path = Path::new(rel);
    if rel.is_empty()
        || rel_path.is_absolute()
        || !rel_path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return;
    }
    let dir = Path::new(data_dir).join(CACHE_DIR).join(rel_path);
    if let Err(error) = std::fs::remove_dir_all(&dir) {
        if error.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(path = %dir.display(), %error, "images: remove cached sizes");
        }
    }
}

async fn read_cached(dir: &Path, base: &str) -> std::io::Result<Option<Variant>> {
    for (ext, content_type) in [("jpg", "image/jpeg"), ("png", "image/png")] {
        match tokio::fs::read(dir.join(format!("{base}{ext}"))).await {
            Ok(bytes) => {
                return Ok(Some(Variant {
                    bytes,
                    content_type,
                }))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

type LockMap = Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>;

fn locks() -> &'static LockMap {
    static LOCKS: OnceLock<LockMap> = OnceLock::new();
    LOCKS.get_or_init(Default::default)
}

fn key_lock(key: &Path) -> Arc<tokio::sync::Mutex<()>> {
    let mut map = locks().lock().expect("image size locks");
    Arc::clone(map.entry(key.to_path_buf()).or_default())
}

/// Drops the map's entry once no other request holds it.
fn release_lock(key: &Path, lock: Arc<tokio::sync::Mutex<()>>) {
    let mut map = locks().lock().expect("image size locks");
    // Clones are only taken under the map lock: two means the map and us.
    if Arc::strong_count(&lock) == 2 {
        map.remove(key);
    }
}

/// Decodes, resizes, encodes and stores one copy. Blocking.
fn make(
    source: &Path,
    dir: &Path,
    base: &str,
    stamp: Stamp,
    width: u32,
) -> std::io::Result<Option<Variant>> {
    let decoded = (|| -> image::ImageResult<Option<(DynamicImage, bool)>> {
        let decoder = ImageReader::open(source)?
            .with_guessed_format()?
            .into_decoder()?;
        let (source_width, _) = decoder.dimensions();
        if width >= source_width {
            return Ok(None);
        }
        let alpha = decoder.color_type().has_alpha();
        Ok(Some((DynamicImage::from_decoder(decoder)?, alpha)))
    })();
    let (image, alpha) = match decoded {
        Ok(Some(found)) => found,
        Ok(None) => return Ok(None),
        Err(error) => {
            tracing::warn!(path = %source.display(), %error, "images: cannot decode for resizing");
            return Ok(None);
        }
    };
    let height = ((u64::from(image.height()) * u64::from(width) + u64::from(image.width()) / 2)
        / u64::from(image.width()))
    .max(1) as u32;
    let resized = image.resize_exact(width, height, FILTER);
    let mut bytes = Vec::new();
    let (ext, content_type) = if alpha {
        resized
            .to_rgba8()
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .map_err(std::io::Error::other)?;
        ("png", "image/png")
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
            .encode_image(&resized.to_rgb8())
            .map_err(std::io::Error::other)?;
        ("jpg", "image/jpeg")
    };
    #[cfg(test)]
    count_encode(dir);
    std::fs::create_dir_all(dir)?;
    let name = format!("{base}{ext}");
    let tmp = dir.join(format!("{name}.{}.tmp", temp_suffix()));
    if let Err(error) = std::fs::write(&tmp, &bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&tmp, dir.join(&name)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error);
    }
    prune_older(dir, stamp);
    Ok(Some(Variant {
        bytes,
        content_type,
    }))
}

/// Deletes the folder's copies of an older version of the source.
fn prune_older(dir: &Path, stamp: Stamp) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let current = stamp.suffix();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // A temp file belongs to a maker still at work.
        if name.ends_with(".tmp") || name.contains(&current) {
            continue;
        }
        let _ = std::fs::remove_file(entry.path());
    }
}

fn temp_suffix() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
fn encodes_map() -> &'static Mutex<HashMap<PathBuf, usize>> {
    static ENCODES: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    ENCODES.get_or_init(Default::default)
}

#[cfg(test)]
fn count_encode(dir: &Path) {
    *encodes_map()
        .lock()
        .expect("encodes")
        .entry(dir.to_path_buf())
        .or_default() += 1;
}

#[cfg(any(test, feature = "testing"))]
pub mod testing;
#[cfg(test)]
mod tests;
