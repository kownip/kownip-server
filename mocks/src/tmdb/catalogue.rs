//! Seed catalogues: `<dir>/titles.json` and the images in `<dir>/images/`,
//! loaded beside the built-in titles (see `seed/base/README.md` for the
//! format). A record whose kind and TMDB id a built-in title (or an earlier
//! layer) already has replaces it.
//!
//! Everything is checked at load, so a bad layer stops the start and names
//! itself: a file that does not parse (the error gives line and column), a
//! record without a kind or id, the same record twice in one file, an image
//! file that is missing or not webp, png or jpeg, a `changes_to` that does not
//! make a valid record, and two titles of one kind with the same TVDB id.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use super::{default_catalogue, ImageBytes, Slot, Title};

/// Why a catalogue layer cannot be loaded: the file and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogueError {
    /// The file (or image) at fault.
    pub path: PathBuf,
    /// What is wrong, with serde's line and column for a parse error.
    pub message: String,
}

impl std::fmt::Display for CatalogueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path.display(), self.message)
    }
}

impl std::error::Error for CatalogueError {}

fn error(path: &Path, message: impl Into<String>) -> CatalogueError {
    CatalogueError {
        path: path.to_path_buf(),
        message: message.into(),
    }
}

/// The titles the stub serves: the built-in ones and any seed layers loaded
/// over them, with the bytes of every image file they name.
#[derive(Debug, Clone)]
pub struct Catalogue {
    titles: Vec<Title>,
}

impl Default for Catalogue {
    fn default() -> Self {
        Catalogue::builtin()
    }
}

/// The largest side and the most pixels a generated image may have.
const MAX_SIDE: u32 = 20_000;
const MAX_PIXELS: u64 = 50_000_000;

impl Catalogue {
    /// The built-in titles ([`default_catalogue`]).
    pub fn builtin() -> Catalogue {
        Catalogue {
            titles: default_catalogue(),
        }
    }

    /// The built-in titles with each of `dirs` loaded over them, in order.
    pub fn with_layers<P: AsRef<Path>>(dirs: &[P]) -> Result<Catalogue, CatalogueError> {
        let mut catalogue = Catalogue::builtin();
        for dir in dirs {
            catalogue.load(dir.as_ref())?;
        }
        Ok(catalogue)
    }

    /// Loads `<dir>/titles.json` over the titles already here. Nothing changes
    /// when it fails.
    pub fn load(&mut self, dir: &Path) -> Result<(), CatalogueError> {
        let path = dir.join("titles.json");
        let text = std::fs::read_to_string(&path).map_err(|e| error(&path, e.to_string()))?;

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct File {
            titles: Vec<Title>,
        }
        #[derive(Deserialize)]
        struct Raw {
            titles: Vec<Value>,
        }
        let file: File = serde_json::from_str(&text).map_err(|e| error(&path, e.to_string()))?;
        // The same text as plain JSON, to apply each `changes_to` to.
        let raw: Raw = serde_json::from_str(&text).map_err(|e| error(&path, e.to_string()))?;

        let images = dir.join("images");
        let mut loaded = Vec::with_capacity(file.titles.len());
        let mut seen = BTreeSet::new();
        for (mut title, raw) in file.titles.into_iter().zip(raw.titles) {
            let what = format!("{} {}", title.kind, title.id);
            if title.kind != "movie" && title.kind != "tv" {
                return Err(error(
                    &path,
                    format!("title {:?}: kind must be movie or tv", title.title),
                ));
            }
            if title.id <= 0 {
                return Err(error(
                    &path,
                    format!("title {:?}: id must be above 0", title.title),
                ));
            }
            if !seen.insert((title.kind.clone(), title.id)) {
                return Err(error(&path, format!("{what}: listed twice")));
            }
            if let Some(changes) = &title.changes_to {
                let mut changed = changed_record(&raw, changes)
                    .map_err(|message| error(&path, format!("{what}: changes_to: {message}")))?;
                prepare(&mut changed, &images, &what)?;
                title.changed = Some(Box::new(changed));
            }
            prepare(&mut title, &images, &what)?;
            loaded.push(title);
        }

        let mut titles = self.titles.clone();
        for title in loaded {
            match titles
                .iter_mut()
                .find(|t| t.kind == title.kind && t.id == title.id)
            {
                Some(slot) => *slot = title,
                None => titles.push(title),
            }
        }
        let mut tvdb: BTreeMap<(&str, i64), i64> = BTreeMap::new();
        for title in &titles {
            if let Some(other) = tvdb.insert((&title.kind, title.tvdb()), title.id) {
                return Err(error(
                    &path,
                    format!(
                        "{} {} and {} {} have the same TVDB id {}",
                        title.kind,
                        other,
                        title.kind,
                        title.id,
                        title.tvdb()
                    ),
                ));
            }
        }
        self.titles = titles;
        Ok(())
    }

    /// Every title.
    pub fn titles(&self) -> &[Title] {
        &self.titles
    }

    /// The titles, to hand to [`super::Server::start`] or [`super::serve`].
    pub fn into_titles(self) -> Vec<Title> {
        self.titles
    }

    /// The first title whose record names `case` (`"no-poster"`).
    pub fn title_by_case(&self, case: &str) -> Option<&Title> {
        self.titles.iter().find(|t| t.case == case)
    }

    /// Every title whose record names `case` (`same-name` has two).
    pub fn titles_by_case(&self, case: &str) -> Vec<&Title> {
        self.titles.iter().filter(|t| t.case == case).collect()
    }

    /// The title of `kind` (`movie` or `tv`) with TMDB id `id`.
    pub fn find(&self, kind: &str, id: i64) -> Option<&Title> {
        self.titles.iter().find(|t| t.kind == kind && t.id == id)
    }
}

/// The record `raw` with the fields of `changes` in place of its own (a
/// shallow merge), as a title.
fn changed_record(raw: &Value, changes: &serde_json::Map<String, Value>) -> Result<Title, String> {
    let mut merged = raw.clone();
    let Some(object) = merged.as_object_mut() else {
        return Err("the record is not an object".to_string());
    };
    for (key, value) in changes {
        if matches!(key.as_str(), "id" | "kind" | "changes_to") {
            return Err(format!("cannot change {key}"));
        }
        object.insert(key.clone(), value.clone());
    }
    object.remove("changes_to");
    serde_json::from_value(merged).map_err(|e| e.to_string())
}

/// Marks `title` as loaded from a catalogue, checks its image slots and reads
/// the files they name from `images`.
fn prepare(title: &mut Title, images: &Path, what: &str) -> Result<(), CatalogueError> {
    title.from_catalogue = true;
    let mut slots: Vec<(String, &mut Slot)> = Vec::new();
    if let Some(slot) = title.images.poster.as_mut() {
        slots.push(("poster".to_string(), slot));
    }
    if let Some(slot) = title.images.backdrop.as_mut() {
        slots.push(("backdrop".to_string(), slot));
    }
    for (season, episodes) in title.seasons.iter_mut() {
        for episode in episodes {
            let number = episode.number;
            if let Some(slot) = episode.still.as_mut() {
                slots.push((format!("S{season:02}E{number:02} still"), slot));
            }
        }
    }
    for (name, slot) in slots {
        let bad = |message: String| error(images, format!("{what}: {name}: {message}"));
        match slot {
            Slot::File { file, bytes } => {
                let plain = !file.is_empty()
                    && !file.starts_with('.')
                    && !file.contains(['/', '\\'])
                    && Path::new(file.as_str()).file_name() == Some(file.as_ref());
                if !plain {
                    return Err(bad(format!("{file:?} is not a file name in images/")));
                }
                if super::pictures::content_type(file).is_none() {
                    return Err(bad(format!("{file}: not a .webp, .png or .jpg file")));
                }
                let path = images.join(file.as_str());
                let read = std::fs::read(&path)
                    .map_err(|e| error(&path, format!("{what}: {name}: {e}")))?;
                *bytes = ImageBytes(Some(Arc::from(read)));
            }
            Slot::Status { status } => {
                if !(400..=599).contains(status) {
                    return Err(bad(format!("status {status} is not 400 to 599")));
                }
            }
            Slot::Generate { width, height, .. } => {
                let pixels = u64::from(*width) * u64::from(*height);
                if *width == 0
                    || *height == 0
                    || *width > MAX_SIDE
                    || *height > MAX_SIDE
                    || pixels > MAX_PIXELS
                {
                    return Err(bad(format!(
                        "{width}x{height}: each side 1 to {MAX_SIDE}, at most {MAX_PIXELS} pixels"
                    )));
                }
            }
        }
    }
    Ok(())
}
