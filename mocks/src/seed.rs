//! What the mocks take from the seed: the indexer's titles from the
//! catalogue the TMDB fake serves, and the films and episodes a completed
//! download gets from the seed media cache's library tree
//! (`scripts/dev/seed-media.mjs` lays it out; see `seed/base/README.md`).

use std::path::{Path, PathBuf};

use crate::indexer::IndexerTitle;
use crate::sabnzbd::{MediaFile, MediaSource};
use crate::tmdb::Title;

/// The titles the indexer lists releases for: every film and show of the
/// catalogue, shows with all their seasons (season 0 too). A record with
/// no date makes releases with no year; one whose ids do not fit is left out.
pub fn indexer_titles(titles: &[Title]) -> Vec<IndexerTitle> {
    let mut out = Vec::with_capacity(titles.len());
    for title in titles {
        let Ok(id) = u32::try_from(title.id) else {
            continue;
        };
        let year = year_of(&title.date).unwrap_or(0);
        let mut made = match title.kind.as_str() {
            "movie" => IndexerTitle::movie(&title.title, year, id),
            "tv" => {
                let Ok(tvdb) = u32::try_from(title.tvdb()) else {
                    continue;
                };
                let seasons: Vec<(u32, u32)> = title
                    .seasons
                    .iter()
                    .filter_map(|(season, episodes)| {
                        let season = u32::try_from(*season).ok()?;
                        // The indexer numbers episodes from 1, so the count
                        // covers the highest number.
                        let count = episodes
                            .iter()
                            .filter_map(|e| u32::try_from(e.number).ok())
                            .max()?;
                        Some((season, count))
                    })
                    .collect();
                IndexerTitle::show(&title.title, year, tvdb, &seasons).with_tmdb(id)
            }
            _ => continue,
        };
        let imdb = match &title.imdb_id {
            Some(imdb) => Some(imdb.clone()),
            // As the TMDB fake answers for a built-in title.
            None if !title.from_catalogue => Some(format!("tt{:07}", title.id)),
            None => None,
        };
        if let Some(imdb) = imdb {
            made = made.with_imdb(imdb);
        }
        if let Some(minutes) = title.runtime.and_then(|m| u32::try_from(m).ok()) {
            made = made.with_runtime(minutes);
        }
        out.push(made);
    }
    out
}

fn year_of(date: &str) -> Option<u32> {
    date.get(..4)?.parse().ok()
}

/// The seed media cache: `KOWNIP_SEED_MEDIA_CACHE` (`env_cache`), else
/// `.seed-cache` in the main checkout of the git repository that holds
/// `cwd` (a worktree finds its main checkout), as `seed-media.mjs` resolves
/// it. `None` when neither is known.
pub fn seed_cache(env_cache: Option<&str>, cwd: &Path) -> Option<PathBuf> {
    if let Some(dir) = env_cache.filter(|d| !d.is_empty()) {
        return Some(cwd.join(dir));
    }
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(cwd)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let common = PathBuf::from(String::from_utf8(out.stdout).ok()?.trim());
    Some(common.parent()?.join(".seed-cache"))
}

/// What [`media_from_library`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryFound {
    /// Film files.
    pub films: usize,
    /// Episode files.
    pub episodes: usize,
    /// Video files whose name says nothing usable (no `S01E02` or absolute
    /// number the catalogue knows).
    pub skipped: usize,
}

const VIDEO: &[&str] = &["mkv", "mp4", "m4v", "avi", "webm", "mov", "ts"];

fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VIDEO.iter().any(|v| v.eq_ignore_ascii_case(e)))
}

/// The entries of `dir`, sorted, so a run repeats.
fn sorted(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    entries.sort();
    entries
}

fn name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// The films and episodes of a library tree in moss's naming
/// (`Movies/Title (Year)/Title (Year).mkv`,
/// `Shows/Title/Season 1/Title - S01E02 - Name.mkv`, `Specials` for season
/// 0, `S01E01-E02` for a double episode, `Title - 003 - Name.mkv` for an
/// absolute number, which `titles` turns into its season and episode), each
/// release that names one getting it, the rest `fallback`.
pub fn media_from_library(
    library: &Path,
    titles: &[Title],
    fallback: PathBuf,
) -> (MediaSource, LibraryFound) {
    let mut source = MediaSource::new(fallback);
    let mut found = LibraryFound::default();
    for folder in sorted(&library.join("Movies")) {
        let (title, year) = movie_folder(name(&folder));
        let Some(file) = sorted(&folder).into_iter().find(|p| is_video(p)) else {
            continue;
        };
        source = source.with(MediaFile::film(title, year, file));
        found.films += 1;
    }
    for show in sorted(&library.join("Shows")) {
        let series = name(&show).to_string();
        for season_dir in sorted(&show) {
            let Some(season) = season_number(name(&season_dir)) else {
                continue;
            };
            for file in sorted(&season_dir).into_iter().filter(|p| is_video(p)) {
                let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                match episodes_of(stem, season, &series, titles) {
                    Some(episodes) => {
                        source = source.with(MediaFile::episode(&series, &episodes, file));
                        found.episodes += 1;
                    }
                    None => found.skipped += 1,
                }
            }
        }
    }
    (source, found)
}

/// `Title (2010)` → (`Title`, 2010); a folder without a year is all title.
fn movie_folder(folder: &str) -> (String, Option<u16>) {
    if let Some(open) = folder.rfind(" (") {
        let inside = &folder[open + 2..];
        if let Some(year) = inside.strip_suffix(')').and_then(|y| y.parse::<u16>().ok()) {
            return (folder[..open].to_string(), Some(year));
        }
    }
    (folder.to_string(), None)
}

/// `Season 3` → 3, `Specials` → 0.
fn season_number(folder: &str) -> Option<u32> {
    if folder == "Specials" {
        return Some(0);
    }
    folder.strip_prefix("Season ")?.trim().parse().ok()
}

/// The episodes a file's name holds: ` - S01E02 - ` or ` - S01E01-E02`, or
/// an absolute ` - 003 - ` (` - 003-004`) looked up in the show's
/// catalogue record.
fn episodes_of(stem: &str, season: u32, series: &str, titles: &[Title]) -> Option<Vec<(u32, u32)>> {
    let number = stem.split(" - ").nth(1)?.trim();
    if let Some(rest) = number.strip_prefix('S') {
        let (s, eps) = rest.split_once('E')?;
        let s: u32 = s.parse().ok()?;
        let (first, last) = match eps.split_once("-E") {
            Some((a, b)) => (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?),
            None => {
                let e = eps.parse::<u32>().ok()?;
                (e, e)
            }
        };
        return (first <= last).then(|| (first..=last).map(|e| (s, e)).collect());
    }
    let (first, last) = match number.split_once('-') {
        Some((a, b)) => (a.parse::<i64>().ok()?, b.parse::<i64>().ok()?),
        None => {
            let n = number.parse::<i64>().ok()?;
            (n, n)
        }
    };
    let show = titles.iter().find(|t| {
        t.kind == "tv" && crate::indexer::scene_name(&t.title) == crate::indexer::scene_name(series)
    })?;
    let mut out = Vec::new();
    for absolute in first..=last {
        let (s, episode) = show.seasons.iter().find_map(|(s, episodes)| {
            episodes
                .iter()
                .find(|e| e.absolute == Some(absolute))
                .map(|e| (*s, e.number))
        })?;
        let s = u32::try_from(s).ok()?;
        if s != season {
            // The folder and the catalogue disagree: trust neither.
            return None;
        }
        out.push((s, u32::try_from(episode).ok()?));
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmdb::Catalogue;

    fn base() -> Catalogue {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../seed/base/catalogue");
        Catalogue::with_layers(&[dir]).unwrap()
    }

    #[test]
    fn every_seed_title_has_releases() {
        let catalogue = base();
        let titles = indexer_titles(catalogue.titles());
        let seeded: Vec<&Title> = catalogue
            .titles()
            .iter()
            .filter(|t| t.from_catalogue)
            .collect();
        assert!(!seeded.is_empty());
        let indexer = crate::indexer::MockIndexer::new_at("k", titles, 1, 1_700_000_000);
        for title in seeded {
            let named = |r: &&crate::indexer::MockRelease| {
                let t = &indexer.titles()[r.title];
                t.tmdb_id == Some(title.id as u32)
                    && (t.kind == crate::indexer::TitleKind::Movie) == (title.kind == "movie")
            };
            let releases: Vec<_> = indexer.releases().iter().filter(named).collect();
            assert!(
                !releases.is_empty(),
                "{} {} ({}) has no release",
                title.kind,
                title.id,
                title.title
            );
            if title.kind == "tv" {
                for (season, episodes) in &title.seasons {
                    for episode in episodes {
                        assert!(
                            releases.iter().any(|r| r.season == Some(*season as u32)
                                && r.episode == Some(episode.number as u32)),
                            "{} S{season:02}E{:02} has no release",
                            title.title,
                            episode.number
                        );
                    }
                }
            }
        }
        let sintel = indexer
            .releases()
            .iter()
            .find(|r| indexer.titles()[r.title].tmdb_id == Some(45745))
            .unwrap();
        assert!(sintel.name.starts_with("Sintel.2010."), "{}", sintel.name);
        let undated = catalogue.title_by_case("missing-release-date").unwrap();
        let undated = indexer
            .releases()
            .iter()
            .find(|r| indexer.titles()[r.title].tmdb_id == Some(undated.id as u32))
            .unwrap();
        assert!(
            !undated.name.contains(".0."),
            "no year 0 in {}",
            undated.name
        );
    }

    #[test]
    fn a_library_tree_gives_films_and_episodes() {
        let catalogue = base();
        let anime = catalogue.title_by_case("absolute-numbering").unwrap();
        // An absolute number in season 2 of the anime-style show.
        let (abs_season, abs_episode, absolute) = anime
            .seasons
            .iter()
            .filter(|(s, _)| **s == 2)
            .find_map(|(s, eps)| {
                eps.first()
                    .map(|e| (*s as u32, e.number as u32, e.absolute))
            })
            .unwrap();
        let absolute = absolute.unwrap();

        let dir = tempfile::tempdir().unwrap();
        let lib = dir.path();
        let touch = |rel: &str| {
            let path = lib.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, rel).unwrap();
            path
        };
        let sintel = touch("Movies/Sintel (2010)/Sintel (2010).mkv");
        touch("Movies/Sintel (2010)/Sintel (2010).en.srt");
        let p102 = touch("Shows/Pioneer One/Season 1/Pioneer One - S01E02 - Two.mp4");
        let double =
            touch("Shows/Pioneer One/Season 1/Pioneer One - S01E03-E04 - Three + Four.mp4");
        let special = touch("Shows/Pioneer One/Specials/Pioneer One - S00E01 - Extra.mp4");
        let anime_file = touch(&format!(
            "Shows/{0}/Season {abs_season}/{0} - {absolute:03} - Name.mkv",
            anime.title
        ));
        touch("Shows/Pioneer One/Season 1/notes.txt");
        touch("Shows/Pioneer One/Season 1/Pioneer One - pilot.mp4");

        let fallback = lib.join("fallback.mp4");
        let (source, found) = media_from_library(lib, catalogue.titles(), fallback.clone());
        assert_eq!(
            found,
            LibraryFound {
                films: 1,
                episodes: 4,
                skipped: 1
            }
        );
        assert_eq!(source.file_for("Sintel.2010.1080p.BluRay.x264-DON"), sintel);
        assert_eq!(
            source.file_for("Pioneer.One.S01E02.720p.HDTV.x264-LOL"),
            p102
        );
        assert_eq!(
            source.file_for("Pioneer.One.S01E04.720p.HDTV.x264-LOL"),
            double
        );
        assert_eq!(
            source.file_for("Pioneer.One.S00E01.720p.HDTV.x264-LOL"),
            special
        );
        let scene = crate::indexer::scene_name(&anime.title);
        assert_eq!(
            source.file_for(&format!(
                "{scene}.S{abs_season:02}E{abs_episode:02}.720p-GRP"
            )),
            anime_file
        );
        assert_eq!(source.file_for("Big.Buck.Bunny.2008.720p"), fallback);
    }

    #[test]
    fn the_cache_follows_the_variable_then_git() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            seed_cache(Some("/x/cache"), dir.path()),
            Some(PathBuf::from("/x/cache"))
        );
        // A folder outside any repository has no main checkout.
        assert_eq!(seed_cache(None, dir.path()), None);
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let cache = seed_cache(None, here).unwrap();
        assert_eq!(cache.file_name().unwrap(), ".seed-cache");
    }
}
