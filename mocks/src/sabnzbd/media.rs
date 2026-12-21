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

/// One film or episode file the mock can hand out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaFile {
    /// Its title (`Big Buck Bunny`), or its show's. A release whose name
    /// starts with it (written as scene groups write titles: case, dots,
    /// spaces and apostrophes aside, `&` as `and`) gets this file.
    pub title: String,
    /// Its year: when set, the release name must hold it too (films).
    pub year: Option<u16>,
    /// The episodes it holds, `(season, episode)`: empty for a film; two
    /// for a double episode. A release of one of them (`S01E02`), or of their
    /// season (`S01`), gets it.
    pub episodes: Vec<(u32, u32)>,
    /// The file to link (copied where a link fails).
    pub path: PathBuf,
}

impl MediaFile {
    /// A film.
    pub fn film(
        title: impl Into<String>,
        year: Option<u16>,
        path: impl Into<PathBuf>,
    ) -> MediaFile {
        MediaFile {
            title: title.into(),
            year,
            episodes: Vec::new(),
            path: path.into(),
        }
    }

    /// The file of `episodes` (`(season, episode)`) of the show `title`.
    pub fn episode(
        title: impl Into<String>,
        episodes: &[(u32, u32)],
        path: impl Into<PathBuf>,
    ) -> MediaFile {
        MediaFile {
            title: title.into(),
            year: None,
            episodes: episodes.to_vec(),
            path: path.into(),
        }
    }
}

/// Where the files a job writes come from: a release name finds its film or
/// episodes (the seed cache's sample media), and a release nothing matches
/// gets the fallback (a tiny real video).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSource {
    files: Vec<MediaFile>,
    fallback: PathBuf,
}

/// Lower-case words of letters, digits and marks, composed (NFC) so a name
/// and its title compare alike however their accents were written.
fn words(text: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization;
    text.nfc()
        .collect::<String>()
        .split(|c: char| !crate::indexer::is_word_char(c))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// What a release holds, read from the word after its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// A film (no `S01E02` or `S01` after the title).
    Film,
    /// One episode: `s01e02`.
    Episode(u32, u32),
    /// A season pack: `s01`.
    Season(u32),
}

impl Holds {
    fn read(word: Option<&String>) -> Holds {
        let Some(rest) = word.and_then(|w| w.strip_prefix('s')) else {
            return Holds::Film;
        };
        let digits =
            |t: &str| !t.is_empty() && t.len() <= 4 && t.bytes().all(|b| b.is_ascii_digit());
        match rest.split_once('e') {
            Some((s, e)) if digits(s) && digits(e) => match (s.parse(), e.parse()) {
                (Ok(s), Ok(e)) => Holds::Episode(s, e),
                _ => Holds::Film,
            },
            None if digits(rest) => rest.parse().map_or(Holds::Film, Holds::Season),
            _ => Holds::Film,
        }
    }
}

impl MediaSource {
    /// A source whose every release gets `fallback`.
    pub fn new(fallback: impl Into<PathBuf>) -> MediaSource {
        MediaSource {
            files: Vec::new(),
            fallback: fallback.into(),
        }
    }

    /// Adds a film or episode file.
    pub fn with(mut self, file: MediaFile) -> MediaSource {
        self.files.push(file);
        self
    }

    /// The files it knows, besides the fallback.
    pub fn files(&self) -> &[MediaFile] {
        &self.files
    }

    /// The file a release nothing matches gets.
    pub fn fallback(&self) -> &Path {
        &self.fallback
    }

    /// What `release` (its words) holds when `file` is one of its files.
    fn holds(file: &MediaFile, release: &[String]) -> Option<Holds> {
        let title = words(&crate::indexer::scene_name(&file.title));
        if title.is_empty() || !release.starts_with(&title) {
            return None;
        }
        let holds = Holds::read(release.get(title.len()));
        let fits = match holds {
            Holds::Film => {
                file.episodes.is_empty()
                    && file
                        .year
                        .is_none_or(|y| release.iter().any(|w| *w == y.to_string()))
            }
            Holds::Episode(s, e) => file.episodes.contains(&(s, e)),
            Holds::Season(s) => file.episodes.iter().any(|&(fs, _)| fs == s),
        };
        fits.then_some(holds)
    }

    /// The files `release` holds, each with the name it is written under
    /// (no extension): a film or an episode is one file under the release's
    /// name; a season pack is each episode file of the season, under the
    /// release's name with the episode in place of the season
    /// (`Show.S01E02.1080p-GRP`). Nothing matched: the fallback.
    pub fn files_for(&self, release: &str) -> Vec<(String, &Path)> {
        let release_words = words(release);
        let mut found: Vec<(&MediaFile, Holds)> = Vec::new();
        for file in &self.files {
            if let Some(holds) = Self::holds(file, &release_words) {
                found.push((file, holds));
                if !matches!(holds, Holds::Season(_)) {
                    break;
                }
            }
        }
        match found.first().map(|(file, holds)| (*file, *holds)) {
            None => vec![(release.to_string(), self.fallback.as_path())],
            Some((_, Holds::Season(season))) => {
                found.sort_by_key(|(f, _)| f.episodes.first().copied());
                found
                    .iter()
                    .map(|(f, _)| {
                        (
                            pack_part_name(release, season, &f.episodes),
                            f.path.as_path(),
                        )
                    })
                    .collect()
            }
            Some((file, _)) => vec![(release.to_string(), file.path.as_path())],
        }
    }

    /// The file for `release`: the first it holds, else the fallback.
    pub fn file_for(&self, release: &str) -> &Path {
        self.files_for(release)
            .first()
            .map_or(self.fallback.as_path(), |(_, path)| path)
    }

    /// A film other than `release`'s, with the name it is written under
    /// (`Title.Year`).
    pub fn other_than(&self, release: &str) -> (String, &Path) {
        let words_of_release = words(release);
        match self
            .files
            .iter()
            .find(|f| f.episodes.is_empty() && Self::holds(f, &words_of_release).is_none())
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

/// The name of one file of the season pack `release` that holds `episodes`:
/// the pack's `S01` becomes `S01E02` (`S01E01-E02` for a double episode).
fn pack_part_name(release: &str, season: u32, episodes: &[(u32, u32)]) -> String {
    let numbers: Vec<u32> = episodes
        .iter()
        .filter(|(s, _)| *s == season)
        .map(|(_, e)| *e)
        .collect();
    let mut label = format!("S{season:02}");
    if let Some(first) = numbers.first() {
        label.push_str(&format!("E{first:02}"));
    }
    if let Some(last) = numbers.last().filter(|_| numbers.len() > 1) {
        label.push_str(&format!("-E{last:02}"));
    }
    let pack = format!("S{season:02}");
    let mut parts: Vec<String> = release.split('.').map(str::to_string).collect();
    match parts.iter_mut().find(|p| p.eq_ignore_ascii_case(&pack)) {
        Some(part) => {
            *part = label;
            parts.join(".")
        }
        None => format!("{release}.{label}"),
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
/// here), as `corrupt` says; the paths written. A season pack writes one
/// file per episode file; a different title is one film in its place.
pub(crate) fn write(
    source: &MediaSource,
    release: &str,
    dir: &Path,
    corrupt: Option<CorruptKind>,
    rng: &mut Rng,
) -> io::Result<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let mut parts = source.files_for(release);
    if corrupt == Some(CorruptKind::DifferentTitle) {
        parts.truncate(1);
    }
    let mut written = Vec::with_capacity(parts.len());
    for (name, film) in parts {
        written.push(write_one(source, &name, film, dir, corrupt, rng)?);
    }
    Ok(written)
}

/// Writes `film` into `dir` under `name`, as `corrupt` says; the path.
fn write_one(
    source: &MediaSource,
    name: &str,
    film: &Path,
    dir: &Path,
    corrupt: Option<CorruptKind>,
    rng: &mut Rng,
) -> io::Result<PathBuf> {
    let ext = extension(film);
    let len = fs::metadata(film)?.len();
    let at = |file: String| dir.join(file);
    let path = match corrupt {
        None => {
            let to = at(format!("{name}{ext}"));
            link(film, &to)?;
            to
        }
        Some(CorruptKind::Truncated) => {
            let to = at(format!("{name}{ext}"));
            head(film, &to, len / 2)?;
            to
        }
        Some(CorruptKind::WrongExtension) => {
            let to = at(format!("{name}.exe"));
            link(film, &to)?;
            to
        }
        Some(CorruptKind::SampleOnly) => {
            let to = at(format!("{name}-sample{ext}"));
            if len <= SAMPLE_BYTES {
                link(film, &to)?;
            } else {
                head(film, &to, SAMPLE_BYTES)?;
            }
            to
        }
        Some(CorruptKind::DifferentTitle) => {
            let (other_name, other) = source.other_than(name);
            let to = at(format!("{other_name}{}", extension(other)));
            link(other, &to)?;
            to
        }
        Some(CorruptKind::Garbage) => {
            let to = at(format!("{name}.mkv"));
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
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_finds_its_film_by_title_and_year() {
        let source = MediaSource::new("/f/fallback.mp4")
            .with(MediaFile::film("Big Buck Bunny", Some(2008), "/f/bbb.mp4"))
            .with(MediaFile::film("Sintel", None, "/f/sintel.mkv"));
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

    #[test]
    fn an_episode_release_finds_its_episode_and_a_pack_its_season() {
        let source = MediaSource::new("/f/fallback.mp4")
            .with(MediaFile::episode("Pioneer One", &[(1, 1)], "/s/p101.mp4"))
            .with(MediaFile::episode("Pioneer One", &[(1, 2)], "/s/p102.mp4"))
            .with(MediaFile::episode("Pioneer One", &[(2, 1)], "/s/p201.mp4"))
            .with(MediaFile::episode(
                "Don't Panic & Co",
                &[(1, 1), (1, 2)],
                "/s/d.mkv",
            ))
            .with(MediaFile::film("Pioneer One", None, "/f/film.mkv"));
        assert_eq!(
            source.file_for("Pioneer.One.S01E02.720p.HDTV.x264-LOL"),
            Path::new("/s/p102.mp4")
        );
        assert_eq!(
            source.file_for("Pioneer.One.S03E01.720p.HDTV.x264-LOL"),
            Path::new("/f/fallback.mp4"),
            "an episode not on disk"
        );
        assert_eq!(
            source.file_for("Pioneer.One.2010.1080p"),
            Path::new("/f/film.mkv"),
            "no episode number: the film"
        );
        assert_eq!(
            source.files_for("Pioneer.One.S01.1080p.BluRay.x264-DON"),
            vec![
                (
                    "Pioneer.One.S01E01.1080p.BluRay.x264-DON".to_string(),
                    Path::new("/s/p101.mp4")
                ),
                (
                    "Pioneer.One.S01E02.1080p.BluRay.x264-DON".to_string(),
                    Path::new("/s/p102.mp4")
                ),
            ]
        );
        // Scene names drop the apostrophe and spell `&` out.
        assert_eq!(
            source.files_for("Dont.Panic.and.Co.S01.720p-GRP"),
            vec![(
                "Dont.Panic.and.Co.S01E01-E02.720p-GRP".to_string(),
                Path::new("/s/d.mkv")
            )]
        );
        assert_eq!(
            source.file_for("Dont.Panic.and.Co.S01E02.720p-GRP"),
            Path::new("/s/d.mkv"),
            "either half of a double episode"
        );
    }

    #[test]
    fn a_release_finds_its_film_in_any_script() {
        let source = MediaSource::new("/f/fallback.mp4")
            .with(MediaFile::film("לילה בעיר", Some(2014), "/f/rtl.mkv"))
            .with(MediaFile::film("静かな川", Some(2013), "/f/cjk.mkv"))
            // An accent written as its own character (`e` + U+0301).
            .with(MediaFile::film(
                "Cafe\u{301} 👩\u{200d}🚀 Nights",
                Some(2022),
                "/f/emoji.mkv",
            ))
            .with(MediaFile::episode("שָׁלוֹם", &[(1, 1)], "/s/shalom.mkv"));
        assert_eq!(
            source.file_for("לילה.בעיר.2014.1080p.WEB-DL.x264-GRP"),
            Path::new("/f/rtl.mkv")
        );
        assert_eq!(
            source.file_for("静かな川.2013.720p.BluRay-GRP"),
            Path::new("/f/cjk.mkv")
        );
        assert_eq!(
            source.file_for("Cafe.Nights.2022.1080p-GRP"),
            Path::new("/f/emoji.mkv")
        );
        assert_eq!(
            source.file_for("שָׁלוֹם.S01E01.720p-GRP"),
            Path::new("/s/shalom.mkv"),
            "the points stay part of the word"
        );
        assert_eq!(
            source.file_for("静かな川.2014.720p-GRP"),
            Path::new("/f/fallback.mp4"),
            "the year must match"
        );
        assert_eq!(
            source.file_for(".2014.1080p.WEB-DL.x264-GRP"),
            Path::new("/f/fallback.mp4"),
            "a name with no title matches nothing"
        );
    }

    #[test]
    fn a_pack_writes_one_file_per_episode() {
        let dir = tempfile::tempdir().unwrap();
        let one = dir.path().join("one.mkv");
        let two = dir.path().join("two.mkv");
        fs::write(&one, b"one").unwrap();
        fs::write(&two, b"two").unwrap();
        let source = MediaSource::new(&one)
            .with(MediaFile::episode("Show", &[(1, 1)], &one))
            .with(MediaFile::episode("Show", &[(1, 2)], &two));
        let out = dir.path().join("out");
        let written = write(&source, "Show.S01.720p-GRP", &out, None, &mut Rng::new(1)).unwrap();
        assert_eq!(
            written,
            vec![
                out.join("Show.S01E01.720p-GRP.mkv"),
                out.join("Show.S01E02.720p-GRP.mkv")
            ]
        );
        assert_eq!(fs::read(&written[1]).unwrap(), b"two");
    }
}
