//! Dev tool for media segments: fills `segment_sources` from chapters, the
//! IntroDB export and a Plex database, resolves, exports candidates, and runs
//! the evaluation harness. Not part of the product.
//!
//! It never migrates a database unless given `--migrate`: a moss database
//! with this branch's migration cannot be opened by an older moss. Work on a
//! copy.

use std::path::Path;
use std::process::ExitCode;

use moss_metadata::segments::detect::{self, FileFeatures};
use moss_metadata::segments::introdb::{self, Index};
use moss_metadata::segments::plex::{self, PathMap};
use moss_metadata::segments::{eval, store, Source};
use moss_platform::db::{self, Db};

const USAGE: &str = "usage:
  segments-dev import-chapters --db DB [--migrate]
  segments-dev import-introdb  --db DB --export segments.csv.gz [--manifest manifest.json] [--migrate]
  segments-dev import-plex     --db DB --plex PLEX_DB [--map PLEX_PREFIX=LOCAL_PREFIX]... [--migrate]
  segments-dev resolve         --db DB [--migrate]
  segments-dev export          --db DB --source NAME           (candidates CSV on stdout)
  segments-dev eval            --plex PLEX_DB --introdb segments.csv.gz [--manifest manifest.json]
                               [--score NAME=CANDIDATES.csv]... [--db DB] [--disagreements N]
                               (--db: also score every source stored in a moss database)
  segments-dev detect          --imdb SERIES_IMDB_ID --dir SHOW_DIR... [--cache DIR] [--jobs N]
                               [--ffmpeg PATH] [--ffprobe PATH] [--hwaccel NAME [--hwaccel-device DEV]]
                               [--scorer MODEL] [--explain]   (per-partner matches on stderr)
                               (candidates CSV on stdout)
  segments-dev frames          --dir SHOW_DIR... [--cache DIR] [--ffmpeg PATH] [--ffprobe PATH] [--scorer MODEL]
                               (per-frame luma, peak, dark share, credits score and loudness of every end window, TSV)

Work on copies: --migrate applies this build's migrations, after which an older
moss refuses the database. Copy a Plex database before reading it.";

#[derive(Default)]
struct Args {
    db: Option<String>,
    export: Option<String>,
    manifest: Option<String>,
    plex: Option<String>,
    introdb: Option<String>,
    source: Option<String>,
    maps: Vec<String>,
    scores: Vec<String>,
    disagreements: usize,
    migrate: bool,
    imdb: Option<String>,
    dirs: Vec<String>,
    cache: Option<String>,
    jobs: usize,
    ffmpeg: Option<String>,
    ffprobe: Option<String>,
    hwaccel: Option<String>,
    hwaccel_device: Option<String>,
    scorer: Option<String>,
    explain: bool,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut a = Args {
        disagreements: 20,
        jobs: 2,
        ..Args::default()
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        if flag == "--migrate" {
            a.migrate = true;
            continue;
        }
        if flag == "--explain" {
            a.explain = true;
            continue;
        }
        let value = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?
            .clone();
        match flag.as_str() {
            "--db" => a.db = Some(value),
            "--export" => a.export = Some(value),
            "--manifest" => a.manifest = Some(value),
            "--plex" => a.plex = Some(value),
            "--introdb" => a.introdb = Some(value),
            "--source" => a.source = Some(value),
            "--map" => a.maps.push(value),
            "--score" => a.scores.push(value),
            "--imdb" => a.imdb = Some(value),
            "--dir" => a.dirs.push(value),
            "--cache" => a.cache = Some(value),
            "--ffmpeg" => a.ffmpeg = Some(value),
            "--ffprobe" => a.ffprobe = Some(value),
            "--hwaccel" => a.hwaccel = Some(value),
            "--hwaccel-device" => a.hwaccel_device = Some(value),
            "--scorer" => a.scorer = Some(value),
            "--jobs" => {
                a.jobs = value
                    .parse()
                    .map_err(|_| format!("--jobs: bad number {value:?}"))?
            }
            "--disagreements" => {
                a.disagreements = value
                    .parse()
                    .map_err(|_| format!("--disagreements: bad number {value:?}"))?
            }
            _ => return Err(format!("unknown flag {flag}")),
        }
    }
    Ok(a)
}

fn need<'a>(v: &'a Option<String>, flag: &str) -> Result<&'a str, String> {
    v.as_deref().ok_or_else(|| format!("{flag} is required"))
}

async fn open_db(path: &str, migrate: bool) -> Result<Db, String> {
    if !Path::new(path).exists() {
        return Err(format!("{path}: no such file"));
    }
    let db = db::open_sqlite(path).await.map_err(|e| e.to_string())?;
    let plan = db::plan(&db).await.map_err(|e| e.to_string())?;
    if !plan.pending.is_empty() {
        if !migrate {
            return Err(format!(
                "{path} lacks migrations {}; run on a copy with --migrate",
                plan.pending.join(", ")
            ));
        }
        db::migrate(&db).await.map_err(|e| e.to_string())?;
    }
    Ok(db)
}

fn read_introdb(export: &str, manifest: Option<&str>) -> Result<Index, String> {
    let bytes = std::fs::read(export).map_err(|e| format!("{export}: {e}"))?;
    if let Some(m) = manifest {
        let text = std::fs::read_to_string(m).map_err(|e| format!("{m}: {e}"))?;
        let name = Path::new(export)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("segments.csv.gz");
        introdb::verify_sha256(&bytes, &text, name).map_err(|e| e.to_string())?;
    }
    let rows = if export.ends_with(".gz") {
        introdb::parse_gz(&bytes)
    } else {
        introdb::parse_csv(&String::from_utf8_lossy(&bytes))
    }
    .map_err(|e| e.to_string())?;
    Ok(Index::new(rows))
}

async fn run(args: Vec<String>) -> Result<(), String> {
    let Some((command, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let a = parse(rest)?;
    match command.as_str() {
        "import-chapters" => {
            let db = open_db(need(&a.db, "--db")?, a.migrate).await?;
            let n = store::import_chapters(&db)
                .await
                .map_err(|e| e.to_string())?;
            println!("files with chapter segments: {n}");
        }
        "import-introdb" => {
            let index = read_introdb(need(&a.export, "--export")?, a.manifest.as_deref())?;
            let db = open_db(need(&a.db, "--db")?, a.migrate).await?;
            let n = store::import_introdb(&db, &index)
                .await
                .map_err(|e| e.to_string())?;
            println!("files with IntroDB segments: {n}");
            println!("{}", introdb::ATTRIBUTION);
        }
        "import-plex" => {
            let maps: Vec<PathMap> = a
                .maps
                .iter()
                .map(|m| PathMap::parse(m).ok_or_else(|| format!("--map {m:?}: want PLEX=MOSS")))
                .collect::<Result<_, _>>()?;
            let items =
                plex::read(Path::new(need(&a.plex, "--plex")?)).map_err(|e| e.to_string())?;
            let db = open_db(need(&a.db, "--db")?, a.migrate).await?;
            let s = store::import_plex(&db, &items, &maps)
                .await
                .map_err(|e| e.to_string())?;
            println!(
                "plex files with markers: {}; matched {}, stale {}, unmatched {}, duplicate path {}, empty path {}",
                s.parts, s.matched, s.stale, s.unmatched, s.duplicate_path, s.empty_path
            );
        }
        "resolve" => {
            let db = open_db(need(&a.db, "--db")?, a.migrate).await?;
            let n = store::resolve_all(&db).await.map_err(|e| e.to_string())?;
            println!("files with segments: {n}");
        }
        "export" => {
            let name = need(&a.source, "--source")?;
            let source = Source::parse(name).ok_or_else(|| format!("unknown source {name:?}"))?;
            let db = open_db(need(&a.db, "--db")?, false).await?;
            let cands = store::export_episode_candidates(&db, source)
                .await
                .map_err(|e| e.to_string())?;
            print!("{}", eval::candidates_csv(&cands));
        }
        "eval" => {
            let items =
                plex::read(Path::new(need(&a.plex, "--plex")?)).map_err(|e| e.to_string())?;
            let index = read_introdb(need(&a.introdb, "--introdb")?, a.manifest.as_deref())?;
            let harness = eval::Harness::new(&items, &index);
            println!("{}", eval::report(&harness));
            let mut scored = Vec::new();
            for spec in &a.scores {
                let (name, file) = spec
                    .split_once('=')
                    .ok_or_else(|| format!("--score {spec:?}: want NAME=FILE"))?;
                let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
                let cands = eval::parse_candidates_csv(&text, Source::Fingerprint)
                    .map_err(|e| format!("{file}: {e}"))?;
                let durations = eval::parse_durations(&text);
                println!(
                    "{}",
                    eval::score_report(name, &harness.score_files(&cands, &durations))
                );
                scored.push((name.to_string(), cands));
            }
            if let Some(path) = &a.db {
                // Every stored source but Plex (the gold set) and admin edits.
                let db = open_db(path, false).await?;
                for source in Source::ALL {
                    if matches!(source, Source::Plex | Source::Manual) {
                        continue;
                    }
                    let cands = store::export_episode_candidates(&db, source)
                        .await
                        .map_err(|e| e.to_string())?;
                    if cands.is_empty() {
                        continue;
                    }
                    let name = source.as_str();
                    println!("{}", eval::score_report(name, &harness.score(&cands)));
                    scored.push((name.to_string(), cands));
                }
            }
            if a.disagreements > 0 {
                println!(
                    "{}",
                    eval::disagreements(&harness, &scored, a.disagreements)
                );
            }
            println!("{}", introdb::ATTRIBUTION);
        }
        "detect" => {
            let imdb = need(&a.imdb, "--imdb")?.to_string();
            if a.dirs.is_empty() {
                return Err("--dir is required".into());
            }
            let tools = tools_from(&a)?;
            let (cands, durations) = detect_dirs(&tools, &imdb, &a.dirs, a.jobs.max(1), a.explain)?;
            print!(
                "{}",
                eval::candidates_csv_with_durations(&cands, &durations)
            );
        }
        "frames" => {
            if a.dirs.is_empty() {
                return Err("--dir is required".into());
            }
            let tools = tools_from(&a)?;
            println!("season\tepisode\tt_ms\tluma\tpeak\tdark\tscore\tblack\tdb");
            for (season, ep, path) in episode_files(&a.dirs) {
                let f = file_features(&tools, &path).await?;
                let w = &f.end;
                for (i, fr) in w.frames.iter().enumerate() {
                    let t = w.window.start_ms + i as i64 * 1000 / detect::FPS;
                    let k = ((t - w.window.start_ms) / detect::LOUDNESS_STEP_MS) as usize;
                    let db = w.loudness.get(k..k + 5).map_or(-100, |s| {
                        (s.iter().map(|d| i32::from(*d)).sum::<i32>() / 5) as i8
                    });
                    println!(
                        "{season}\t{ep}\t{t}\t{}\t{}\t{}\t{}\t{}\t{db}",
                        fr.luma,
                        fr.peak,
                        fr.dark,
                        fr.score,
                        u8::from(fr.is_black())
                    );
                }
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn tools_from(a: &Args) -> Result<Tools, String> {
    let scorer = match &a.scorer {
        Some(path) => Some(detect::score::load(Path::new(path))?),
        None => None,
    };
    Ok(Tools {
        ffmpeg: a.ffmpeg.clone().unwrap_or_else(|| "ffmpeg".into()),
        ffprobe: a.ffprobe.clone().unwrap_or_else(|| "ffprobe".into()),
        cache: a
            .cache
            .clone()
            .unwrap_or_else(|| "/tmp/segments-cache".into())
            .into(),
        decode: detect::extract::Decode {
            hwaccel: a.hwaccel.clone(),
            device: a.hwaccel_device.clone(),
        },
        scorer,
    })
}

struct Tools {
    ffmpeg: String,
    ffprobe: String,
    cache: std::path::PathBuf,
    decode: detect::extract::Decode,
    /// The credits model (`--scorer`), if any.
    scorer: Option<std::sync::Arc<dyn detect::score::FrameScorer>>,
}

/// Every video file under `dirs` with a season and episode in its name.
fn episode_files(dirs: &[String]) -> Vec<(i64, i64, std::path::PathBuf)> {
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if moss_catalog::parse::is_video_file(&p.to_string_lossy()) {
                out.push(p);
            }
        }
    }
    let mut paths = Vec::new();
    for d in dirs {
        walk(Path::new(d), &mut paths);
    }
    let mut out: Vec<(i64, i64, std::path::PathBuf)> = paths
        .into_iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            let ep = moss_catalog::parse::parse_show(&name)
                .episodes
                .into_iter()
                .next()?;
            Some((ep.season, ep.number, p))
        })
        .collect();
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    out
}

fn probe_duration(ffprobe: &str, path: &Path) -> Result<i64, String> {
    let out = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.trim()
        .parse::<f64>()
        .map(|s| (s * 1000.0).round() as i64)
        .map_err(|_| format!("ffprobe {}: no duration", path.display()))
}

/// Features of one file, from the cache or one ffmpeg pass.
async fn file_features(tools: &Tools, path: &Path) -> Result<FileFeatures, String> {
    use sha2::Digest as _;
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let key = format!(
        "{}|{}|{:?}|{}",
        path.display(),
        meta.len(),
        meta.modified().ok(),
        tools.scorer.as_ref().map_or("nokey", |s| s.id())
    );
    let digest = sha2::Sha256::digest(key.as_bytes());
    let name: String = digest[..12].iter().map(|b| format!("{b:02x}")).collect();
    let cached = tools.cache.join(format!("{name}.bin"));
    if let Some(f) = std::fs::read(&cached)
        .ok()
        .and_then(|b| FileFeatures::from_bytes(&b).or_else(|| decode_legacy(&b)))
    {
        return Ok(f);
    }
    let duration_ms = probe_duration(&tools.ffprobe, path)?;
    let ws = detect::windows(duration_ms);
    let mut got = detect::extract::extract(
        Path::new(&tools.ffmpeg),
        path,
        &ws,
        &tools.decode,
        tools.scorer.clone(),
        &tokio_util::sync::CancellationToken::new(),
    )
    .await
    .map_err(|e| format!("{}: {e}", path.display()))?;
    let end = got.pop().ok_or("extract: no end window")?;
    let intro = got.pop().ok_or("extract: no intro window")?;
    let f = FileFeatures {
        duration_ms,
        intro,
        end,
        late: None,
        dialogue: None,
    };
    let _ = std::fs::create_dir_all(&tools.cache);
    let _ = std::fs::write(&cached, f.to_bytes());
    Ok(f)
}

/// The cache format before [`FileFeatures::to_bytes`] (`MSC1`), so old
/// cache entries are not read again.
fn decode_legacy(b: &[u8]) -> Option<FileFeatures> {
    if b.get(..4)? != b"MSC1" {
        return None;
    }
    let duration_ms = i64::from_le_bytes(b.get(4..12)?.try_into().ok()?);
    let n = u32::from_le_bytes(b.get(12..16)?.try_into().ok()?) as usize;
    let intro = detect::Features::from_bytes(b.get(16..16 + n)?)?;
    let end = detect::Features::from_bytes(b.get(16 + n..)?)?;
    Some(FileFeatures {
        duration_ms,
        intro,
        end,
        late: None,
        dialogue: None,
    })
}

/// Candidates, and each episode file's duration.
type Detected = (
    Vec<(introdb::EpisodeKey, moss_metadata::segments::Candidate)>,
    std::collections::HashMap<introdb::EpisodeKey, i64>,
);

fn detect_dirs(
    tools: &Tools,
    imdb: &str,
    dirs: &[String],
    jobs: usize,
    explain: bool,
) -> Result<Detected, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let files = episode_files(dirs);
    eprintln!("{} episode files", files.len());
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(i64, i64, FileFeatures)>> = Mutex::new(Vec::new());
    let runtime = tokio::runtime::Handle::current();
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((season, ep, path)) = files.get(i) else {
                    break;
                };
                let t = std::time::Instant::now();
                match runtime.block_on(file_features(tools, path)) {
                    Ok(f) => {
                        eprintln!(
                            "S{season:02}E{ep:02} {:.1}s {}",
                            t.elapsed().as_secs_f64(),
                            path.file_name()
                                .map(|n| n.to_string_lossy())
                                .unwrap_or_default()
                        );
                        if let Ok(mut d) = done.lock() {
                            d.push((*season, *ep, f));
                        }
                    }
                    Err(e) => eprintln!("S{season:02}E{ep:02} failed: {e}"),
                }
            });
        }
    });
    let mut done = done.into_inner().map_err(|_| "worker panicked")?;
    done.sort_by_key(|(s, e, _)| (*s, *e));
    let params = detect::Params::default();
    let mut out = Vec::new();
    let durations = done
        .iter()
        .map(|(s, e, f)| ((imdb.to_string(), *s, *e), f.duration_ms))
        .collect();
    let seasons: std::collections::BTreeSet<i64> = done.iter().map(|d| d.0).collect();
    for season in seasons {
        let eps: Vec<&(i64, i64, FileFeatures)> = done.iter().filter(|d| d.0 == season).collect();
        let refs: Vec<&FileFeatures> = eps.iter().map(|d| &d.2).collect();
        if explain {
            explain_season(&eps, &params);
        }
        for (d, cands) in eps.iter().zip(detect::detect(&refs, &params)) {
            for mut c in cands {
                // The CSV is scored against gold sets that give ends in ms;
                // an open end runs to the end of the file.
                c.end_ms = c.end_ms.or(Some(d.2.duration_ms));
                out.push(((imdb.to_string(), d.0, d.1), c));
            }
        }
    }
    Ok((out, durations))
}

/// Prints, per episode and window, the span matched with each partner.
fn explain_season(eps: &[&(i64, i64, FileFeatures)], p: &detect::Params) {
    let secs = |ms: i64| ms as f64 / 1000.0;
    for (i, a) in eps.iter().enumerate() {
        for (name, fa) in [("intro", &a.2.intro), ("end", &a.2.end)] {
            let mut line = format!("S{:02}E{:02} {name:5}", a.0, a.1);
            for b in eps
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, b)| b)
            {
                let fb = if name == "intro" {
                    &b.2.intro
                } else {
                    &b.2.end
                };
                match detect::align::align(&fa.prints, &fb.prints, &p.align) {
                    Some(m) => line.push_str(&format!(
                        " E{:02}:{:.0}-{:.0}",
                        b.1,
                        secs(fa.item_time(m.a.0)),
                        secs(fa.item_time(m.a.1))
                    )),
                    None => line.push_str(&format!(" E{:02}:-", b.1)),
                }
            }
            eprintln!("{line}");
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("segments-dev: {e}");
            ExitCode::FAILURE
        }
    }
}
