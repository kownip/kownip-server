//! What a completed job holds: the film its release names, from a
//! [`MediaSource`], or a corrupt version of it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::behaviour::CorruptKind;
use crate::rng::Rng;

/// The largest sample the mock writes: a longer film gives its first bytes.
const SAMPLE_BYTES: u64 = 8 * 1024 * 1024;
/// The size of a garbage file at most.
const GARBAGE_BYTES: u64 = 1024 * 1024;
/// The name a different film gets when the source knows no other one.
const OTHER_FILM: &str = "A.Different.Film.1999";

/// One film the mock can hand out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFile {
    /// Its title (`Big Buck Bunny`). A release whose name starts with it
    /// (case, dots and spaces aside) gets this file.
    pub title: String,
    /// Its year: when set, the release name must hold it too.
    pub year: Option<u16>,
    /// The file to link (copied where a link fails).
    pub path: PathBuf,
}

/// Where the films a job writes come from: a release name finds its film
/// (the seed cache's sample films), and a release no film matches gets the
/// fallback (a tiny real video for tests, a generated clip for `./dev`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSource {
    files: Vec<MediaFile>,
    fallback: PathBuf,
}

/// Lower-case words of letters and digits.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

impl MediaSource {
    /// A source whose every release gets `fallback`.
    pub fn new(fallback: impl Into<PathBuf>) -> MediaSource {
        MediaSource {
            files: Vec::new(),
            fallback: fallback.into(),
        }
    }

    /// Adds a film.
    pub fn with(mut self, file: MediaFile) -> MediaSource {
        self.files.push(file);
        self
    }

    fn matches(file: &MediaFile, release: &[String]) -> bool {
        let title = words(&file.title);
        !title.is_empty()
            && release.starts_with(&title)
            && file
                .year
                .is_none_or(|y| release.iter().any(|w| *w == y.to_string()))
    }

    /// The film for `release`: the first that matches, else the fallback.
    pub fn file_for(&self, release: &str) -> &Path {
        let release = words(release);
        self.files
            .iter()
            .find(|f| Self::matches(f, &release))
            .map_or(&self.fallback, |f| &f.path)
    }

    /// A film other than `release`'s, with the name it is written under
    /// (`Title.Year`).
    pub fn other_than(&self, release: &str) -> (String, &Path) {
        let words_of_release = words(release);
        match self
            .files
            .iter()
            .find(|f| !Self::matches(f, &words_of_release))
        {
            Some(f) => {
                let mut name = words(&f.title)
                    .iter()
                    .map(|w| {
                        let mut c = w.chars();
                        c.next()
                            .map(|first| first.to_uppercase().chain(c).collect::<String>())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join(".");
                if let Some(y) = f.year {
                    name = format!("{name}.{y}");
                }
                (name, &f.path)
            }
            None => (OTHER_FILM.to_string(), self.file_for(release)),
        }
    }
}

/// The extension of `path` with its dot (`.mkv`), or `.mkv` when it has
/// none.
fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map_or_else(|| ".mkv".to_string(), |e| format!(".{e}"))
}

/// Puts `from` at `to`: a hard link, else a copy.
fn link(from: &Path, to: &Path) -> io::Result<()> {
    if fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    fs::copy(from, to).map(|_| ())
}

/// Writes the first `len` bytes of `from` to `to`.
fn head(from: &Path, to: &Path, len: u64) -> io::Result<()> {
    use io::Read;
    let mut reader = fs::File::open(from)?.take(len);
    let mut writer = fs::File::create(to)?;
    io::copy(&mut reader, &mut writer)?;
    Ok(())
}

/// Writes the files of a completed job named `release` into `dir` (made
/// here), as `corrupt` says; the paths written.
pub(crate) fn write(
    source: &MediaSource,
    release: &str,
    dir: &Path,
    corrupt: Option<CorruptKind>,
    rng: &mut Rng,
) -> io::Result<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let film = source.file_for(release).to_path_buf();
    let ext = extension(&film);
    let len = fs::metadata(&film)?.len();
    let at = |name: String| dir.join(name);
    let path = match corrupt {
        None => {
            let to = at(format!("{release}{ext}"));
            link(&film, &to)?;
            to
        }
        Some(CorruptKind::Truncated) => {
            let to = at(format!("{release}{ext}"));
            head(&film, &to, len / 2)?;
            to
        }
        Some(CorruptKind::WrongExtension) => {
            let to = at(format!("{release}.exe"));
            link(&film, &to)?;
            to
        }
        Some(CorruptKind::SampleOnly) => {
            let to = at(format!("{release}-sample{ext}"));
            if len <= SAMPLE_BYTES {
                link(&film, &to)?;
            } else {
                head(&film, &to, SAMPLE_BYTES)?;
            }
            to
        }
        Some(CorruptKind::DifferentTitle) => {
            let (name, other) = source.other_than(release);
            let to = at(format!("{name}{}", extension(other)));
            link(other, &to)?;
            to
        }
        Some(CorruptKind::Garbage) => {
            let to = at(format!("{release}.mkv"));
            let size = len.clamp(1, GARBAGE_BYTES) as usize;
            let mut bytes = Vec::with_capacity(size + 8);
            while bytes.len() < size {
                bytes.extend_from_slice(&rng.next_u64().to_le_bytes());
            }
            bytes.truncate(size);
            fs::write(&to, bytes)?;
            to
        }
    };
    Ok(vec![path])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_finds_its_film_by_title_and_year() {
        let source = MediaSource::new("/f/fallback.mp4")
            .with(MediaFile {
                title: "Big Buck Bunny".into(),
                year: Some(2008),
                path: "/f/bbb.mp4".into(),
            })
            .with(MediaFile {
                title: "Sintel".into(),
                year: None,
                path: "/f/sintel.mkv".into(),
            });
        assert_eq!(
            source.file_for("Big.Buck.Bunny.2008.1080p.BluRay-MOCK"),
            Path::new("/f/bbb.mp4")
        );
        assert_eq!(
            source.file_for("Big.Buck.Bunny.2009.1080p"),
            Path::new("/f/fallback.mp4"),
            "the year must match"
        );
        assert_eq!(source.file_for("sintel 720p"), Path::new("/f/sintel.mkv"));
        assert_eq!(
            source.other_than("Sintel.2010.720p"),
            ("Big.Buck.Bunny.2008".to_string(), Path::new("/f/bbb.mp4"))
        );
        let lone = MediaSource::new("/f/fallback.mp4");
        assert_eq!(
            lone.other_than("Sintel.2010"),
            (OTHER_FILM.to_string(), Path::new("/f/fallback.mp4"))
        );
    }
}
