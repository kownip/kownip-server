//! Native detection: intro and credits from what episodes of a season share.
//!
//! Each file is read once, in two windows (the intro window at the start and
//! the end window at the tail): [`extract`] runs one ffmpeg pass and keeps
//! compact [`Features`] (Chromaprint frames, loudness, small frame hashes).
//! [`detect`] then works on stored features only: it aligns each episode's
//! prints with other episodes' ([`align`]), takes the span most comparisons
//! agree on, and snaps the edges to silence or a cut ([`snap`]). Episodes
//! whose end audio matches no other get their credits from the picture when
//! the season's credits are dark text cards ([`cards`]).

pub mod align;
pub mod cards;
pub mod extract;
pub mod frames;
pub mod score;
pub mod snap;
pub mod subs;

use rusty_chromaprint::Configuration;

use super::{Candidate, Kind, Source};

/// PCM sample rate fed to Chromaprint (its native rate).
pub const SAMPLE_RATE: u32 = 11_025;
/// Video frames kept per second.
pub const FPS: i64 = 2;
/// Size of the grey frame that [`Frame::dark`] is measured on.
pub const STATS_W: usize = 64;
pub const STATS_H: usize = 36;
/// A pixel darker than this counts as dark (ffmpeg `blackframe` uses 28 on
/// full frames; area scaling lifts dark pixels next to text a little).
pub const DARK_LUMA: u8 = 24;
/// Loudness is kept per this many ms.
pub const LOUDNESS_STEP_MS: i64 = 100;

/// The intro window is the first quarter, at most this long.
pub const INTRO_WINDOW_MAX_MS: i64 = 600_000;
/// The end window of an episode is the last quarter, at most this long.
pub const END_WINDOW_MAX_MS: i64 = 300_000;
/// The end window of a film (a file at least [`FILM_MS`] long).
pub const END_WINDOW_FILM_MS: i64 = 600_000;
/// Files this long get the film end window.
pub const FILM_MS: i64 = 4_800_000;

/// The length of one Chromaprint item in ms (about 124).
pub fn item_ms() -> f64 {
    f64::from(Configuration::default().item_duration_in_seconds()) * 1000.0
}

/// Which part of the file a window covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowKind {
    Intro,
    End,
}

/// A span of the file that extraction reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Window {
    pub kind: WindowKind,
    pub start_ms: i64,
    pub len_ms: i64,
}

/// The intro and end windows of a file `duration_ms` long.
pub fn windows(duration_ms: i64) -> [Window; 2] {
    let intro = (duration_ms / 4).min(INTRO_WINDOW_MAX_MS);
    let cap = if duration_ms >= FILM_MS {
        END_WINDOW_FILM_MS
    } else {
        END_WINDOW_MAX_MS
    };
    let end = (duration_ms / 4).min(cap);
    [
        Window {
            kind: WindowKind::Intro,
            start_ms: 0,
            len_ms: intro,
        },
        Window {
            kind: WindowKind::End,
            start_ms: duration_ms - end,
            len_ms: end,
        },
    ]
}

/// The late intro window of a file `duration_ms` long: right after the
/// intro window, as long as it (at most [`INTRO_WINDOW_MAX_MS`]) and never
/// into the end window. It is read only for an episode whose intro the intro
/// window missed while most of its season has one (a long cold open).
/// `None` when less than a minute fits.
pub fn late_window(duration_ms: i64) -> Option<Window> {
    let [intro, end] = windows(duration_ms);
    let start = intro.len_ms;
    let len = intro.len_ms.min(end.start_ms - start);
    (len >= 60_000).then_some(Window {
        kind: WindowKind::Intro,
        start_ms: start,
        len_ms: len,
    })
}

/// One kept video frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// 64-bit difference hash of a 9x8 grey thumbnail.
    pub hash: u64,
    /// Mean luma, 0-255.
    pub luma: u8,
    /// Brightest thumbnail pixel.
    pub peak: u8,
    /// Share of dark pixels (luma < [`DARK_LUMA`]) in a [`STATS_W`]x[`STATS_H`]
    /// grey frame, scaled to 0-255. Credits cards are almost all dark (about
    /// 90-97%); a dim scene is not (50-85%).
    pub dark: u8,
    /// Credits score from [`Features::scorer`] (0-255); 0 when the window
    /// was not scored.
    pub score: u8,
}

impl Frame {
    /// A black frame: dark everywhere, so no text either.
    pub fn is_black(&self) -> bool {
        self.luma < 20 && self.peak < 40
    }
}

/// What extraction keeps of one window.
#[derive(Clone, Debug, PartialEq)]
pub struct Features {
    pub window: Window,
    /// Chromaprint items, one per [`item_ms`].
    pub prints: Vec<u32>,
    /// dBFS per [`LOUDNESS_STEP_MS`], -100 for digital silence.
    pub loudness: Vec<i8>,
    /// [`FPS`] frames per second.
    pub frames: Vec<Frame>,
    /// The [`score::FrameScorer`] id that filled [`Frame::score`]; empty when
    /// the window was not scored (only end windows are).
    pub scorer: String,
}

const MAGIC: &[u8; 4] = b"MSF1";

impl Features {
    /// A window with nothing read.
    pub fn empty(kind: WindowKind) -> Features {
        Features {
            window: Window {
                kind,
                start_ms: 0,
                len_ms: 0,
            },
            prints: Vec::new(),
            loudness: Vec::new(),
            frames: Vec::new(),
            scorer: String::new(),
        }
    }

    /// A compact binary form (stored per file and window).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            32 + self.prints.len() * 4
                + self.loudness.len()
                + self.frames.len() * 12
                + self.scorer.len(),
        );
        out.extend_from_slice(MAGIC);
        out.push(match self.window.kind {
            WindowKind::Intro => 0,
            WindowKind::End => 1,
        });
        out.extend_from_slice(&self.window.start_ms.to_le_bytes());
        out.extend_from_slice(&self.window.len_ms.to_le_bytes());
        out.extend_from_slice(&(self.prints.len() as u32).to_le_bytes());
        for p in &self.prints {
            out.extend_from_slice(&p.to_le_bytes());
        }
        out.extend_from_slice(&(self.loudness.len() as u32).to_le_bytes());
        out.extend(self.loudness.iter().map(|l| *l as u8));
        out.extend_from_slice(&(self.frames.len() as u32).to_le_bytes());
        for f in &self.frames {
            out.extend_from_slice(&f.hash.to_le_bytes());
            out.push(f.luma);
            out.push(f.peak);
            out.push(f.dark);
            out.push(f.score);
        }
        let id = &self.scorer.as_bytes()[..self.scorer.len().min(255)];
        out.push(id.len() as u8);
        out.extend_from_slice(id);
        out
    }

    /// The inverse of [`Features::to_bytes`]; `None` for anything else.
    pub fn from_bytes(b: &[u8]) -> Option<Features> {
        let mut r = Reader { b, at: 0 };
        if r.take(4)? != MAGIC {
            return None;
        }
        let kind = match r.take(1)?[0] {
            0 => WindowKind::Intro,
            1 => WindowKind::End,
            _ => return None,
        };
        let start_ms = i64::from_le_bytes(r.take(8)?.try_into().ok()?);
        let len_ms = i64::from_le_bytes(r.take(8)?.try_into().ok()?);
        let n = r.u32()? as usize;
        let prints = r
            .take(n.checked_mul(4)?)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect();
        let n = r.u32()? as usize;
        let loudness = r.take(n)?.iter().map(|b| *b as i8).collect();
        let n = r.u32()? as usize;
        let frames = r
            .take(n.checked_mul(12)?)?
            .as_chunks::<12>()
            .0
            .iter()
            .map(|c| Frame {
                hash: u64::from_le_bytes(c[..8].try_into().unwrap_or_default()),
                luma: c[8],
                peak: c[9],
                dark: c[10],
                score: c[11],
            })
            .collect();
        let n = r.take(1)?[0] as usize;
        let scorer = String::from_utf8(r.take(n)?.to_vec()).ok()?;
        if r.at != b.len() {
            return None;
        }
        Some(Features {
            window: Window {
                kind,
                start_ms,
                len_ms,
            },
            prints,
            loudness,
            frames,
            scorer,
        })
    }

    /// The file time (ms) of Chromaprint item `i`.
    pub fn item_time(&self, i: usize) -> i64 {
        self.window.start_ms + (i as f64 * item_ms()).round() as i64
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
}

/// The two windows of one file, and its late intro window when it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct FileFeatures {
    pub duration_ms: i64,
    pub intro: Features,
    pub end: Features,
    /// The [`late_window`], stored on its own (not in [`Self::to_bytes`]):
    /// the caller attaches it.
    pub late: Option<Features>,
    /// Dialogue cues inside the windows ([`subs`]), stored on its own;
    /// `None` when the file has no text subtitles or they were not read.
    pub dialogue: Option<Vec<(i64, i64)>>,
}

/// The stored feature format. Bump it when extraction changes what it
/// produces (windows, sample rate, decode mode): stored features of another
/// version are read again.
pub const FEATURES_VERSION: u32 = 3;

impl FileFeatures {
    /// The stored form: magic, [`FEATURES_VERSION`], duration, the intro
    /// window's length, then both windows.
    pub fn to_bytes(&self) -> Vec<u8> {
        let (i, e) = (self.intro.to_bytes(), self.end.to_bytes());
        let mut out = b"MSFF".to_vec();
        out.extend_from_slice(&FEATURES_VERSION.to_le_bytes());
        out.extend_from_slice(&self.duration_ms.to_le_bytes());
        out.extend_from_slice(&(i.len() as u32).to_le_bytes());
        out.extend_from_slice(&i);
        out.extend_from_slice(&e);
        out
    }

    /// Parses [`FileFeatures::to_bytes`]; `None` when the data is damaged or
    /// of another version.
    pub fn from_bytes(b: &[u8]) -> Option<FileFeatures> {
        if b.get(..4)? != b"MSFF" {
            return None;
        }
        if u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) != FEATURES_VERSION {
            return None;
        }
        let duration_ms = i64::from_le_bytes(b.get(8..16)?.try_into().ok()?);
        let n = u32::from_le_bytes(b.get(16..20)?.try_into().ok()?) as usize;
        let intro = Features::from_bytes(b.get(20..20usize.checked_add(n)?)?)?;
        let end = Features::from_bytes(b.get(20 + n..)?)?;
        Some(FileFeatures {
            duration_ms,
            intro,
            end,
            late: None,
            dialogue: None,
        })
    }
}

/// Tuning knobs of [`detect`].
#[derive(Clone, Debug)]
pub struct Params {
    pub align: align::Params,
    /// Shortest and longest intro, ms.
    pub intro_min_ms: i64,
    pub intro_max_ms: i64,
    /// Shortest credits span, ms.
    pub credits_min_ms: i64,
    /// How many other episodes each one is compared with.
    pub partners: usize,
    /// Spans whose starts and ends are this close count as the same.
    pub cluster_ms: i64,
    /// Edge snapping reach, ms.
    pub snap_in_ms: i64,
    pub snap_out_ms: i64,
    /// Content after the credits longer than this is a post-credits scene.
    pub post_credits_min_ms: i64,
    /// Credits from dark text cards.
    pub cards: cards::Params,
    /// Picture-only credits with more dialogue than this inside them
    /// ([`subs`]) are a dark scene, not credits, ms.
    pub dialogue_max_ms: i64,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            align: align::Params::default(),
            intro_min_ms: 15_000,
            intro_max_ms: 120_000,
            credits_min_ms: 15_000,
            partners: 8,
            cluster_ms: 5_000,
            snap_in_ms: 5_000,
            snap_out_ms: 2_000,
            post_credits_min_ms: 20_000,
            cards: cards::Params::default(),
            dialogue_max_ms: 3_000,
        }
    }
}

/// Detects segments in the files of one season (or one show), given in
/// episode order. Returns one candidate list per file.
pub fn detect(files: &[&FileFeatures], p: &Params) -> Vec<Vec<Candidate>> {
    let item = item_ms();
    let items = |ms: i64| ((ms as f64) / item).round() as usize;
    let cluster = items(p.cluster_ms);
    let mut out = Vec::with_capacity(files.len());
    for (i, f) in files.iter().enumerate() {
        let mut cands = Vec::new();
        let others = partners(i, files.len(), p.partners);

        // The intro window first; the late window (a long cold open) only
        // when the intro window finds nothing.
        let intro_spans = |w: &Features| -> Vec<(usize, usize)> {
            others
                .iter()
                .filter_map(|&j| align::align(&w.prints, &files[j].intro.prints, &p.align))
                .map(|m| m.a)
                .filter(|&(s, e)| e - s >= items(p.intro_min_ms) && e - s <= items(p.intro_max_ms))
                .collect()
        };
        let mut found = consensus(&intro_spans(&f.intro), cluster).map(|c| (&f.intro, c, false));
        if found.is_none() {
            if let Some(late) = &f.late {
                found = consensus(&intro_spans(late), cluster).map(|c| (late, c, true));
            }
        }
        if let Some((w, (s, e, support), late)) = found {
            let start = snap::snap(
                w,
                w.item_time(s),
                snap::Edge::Start,
                p.snap_in_ms,
                p.snap_out_ms,
            );
            let end = snap::snap(
                w,
                w.item_time(e),
                snap::Edge::End,
                p.snap_in_ms,
                p.snap_out_ms,
            );
            if end > start {
                let mut c = Candidate::new(
                    Source::Fingerprint,
                    Kind::Intro,
                    start,
                    Some(end),
                    conf(support),
                );
                let mut detail = serde_json::json!({ "support": support });
                if late {
                    detail["late"] = true.into();
                }
                c.detail = Some(detail.to_string());
                cands.push(c);
            }
        }

        let spans: Vec<(usize, usize)> = others
            .iter()
            .filter_map(|&j| align::align(&f.end.prints, &files[j].end.prints, &p.align))
            .map(|m| m.a)
            .filter(|&(s, e)| e - s >= items(p.credits_min_ms))
            .collect();
        if let Some((s, e, support)) = consensus(&spans, cluster) {
            let start = snap::snap(
                &f.end,
                f.end.item_time(s),
                snap::Edge::Start,
                p.snap_in_ms,
                p.snap_out_ms,
            );
            let end = snap::snap(
                &f.end,
                f.end.item_time(e),
                snap::Edge::End,
                p.snap_in_ms,
                p.snap_out_ms,
            );
            let detail = serde_json::json!({ "support": support });
            cands.extend(credits(
                f,
                start,
                end,
                Source::Fingerprint,
                conf(support),
                detail,
                p,
            ));
        }
        out.push(cands);
    }
    fill_from_cards(files, &mut out, p);
    out
}

/// The window a movie read takes: the end window only, since a movie has
/// no season to find an intro with.
pub fn movie_window(duration_ms: i64) -> Window {
    windows(duration_ms)[1]
}

/// Features for a movie read: `end` and an empty intro window.
pub fn movie_features(duration_ms: i64, end: Features) -> FileFeatures {
    FileFeatures {
        duration_ms,
        intro: Features::empty(WindowKind::Intro),
        end,
        late: None,
        dialogue: None,
    }
}

/// How a late intro window is stored: as the intro of features with an
/// empty end window.
pub fn late_features(duration_ms: i64, late: Features) -> FileFeatures {
    FileFeatures {
        duration_ms,
        intro: late,
        end: Features::empty(WindowKind::End),
        late: None,
        dialogue: None,
    }
}

/// The files of a season, by index, whose late intro window is worth
/// reading: no intro found while at least two files and half of the season
/// have one.
pub fn wants_late(found: &[Vec<Candidate>]) -> Vec<usize> {
    let has = |c: &Vec<Candidate>| c.iter().any(|c| c.kind == Kind::Intro);
    let n = found.iter().filter(|c| has(c)).count();
    if n < 2 || n * 2 < found.len() {
        return Vec::new();
    }
    (0..found.len()).filter(|&i| !has(&found[i])).collect()
}

/// Detects the credits of one movie. A movie has no season to compare with,
/// so only credits scores ([`score`]) can find them: the last scored card run
/// that ends at most [`cards::Params::sole_end_ms`] before the file end, with
/// a post-credits scene when a long one follows. Unscored features give
/// nothing.
pub fn detect_movie(f: &FileFeatures, p: &Params) -> Vec<Candidate> {
    if f.end.scorer.is_empty() {
        return Vec::new();
    }
    let cp = cards::Params {
        use_scores: true,
        ..p.cards.clone()
    };
    let runs = cards::runs(&f.end, &cp);
    let Some((start, end)) = cards::last_near_end(&runs, f.duration_ms, &cp) else {
        return Vec::new();
    };
    if talks(f, start, end, p) {
        return Vec::new();
    }
    let mut detail = serde_json::json!({
        "cards": true,
        "scorer": f.end.scorer,
        "sole": true,
        "movie": true,
    });
    note_subs(f, &mut detail);
    credits(f, start, end, Source::Visual, 0.5, detail, p)
}

/// Credits from `start` to `end`, and a post-credits candidate when a long
/// scene follows them. Credits that end at, or with only quiet after, the
/// file end run to the end.
fn credits(
    f: &FileFeatures,
    start: i64,
    mut end: i64,
    source: Source,
    confidence: f64,
    detail: serde_json::Value,
    p: &Params,
) -> Vec<Candidate> {
    let tail = f.duration_ms - end;
    let mut post = None;
    if tail <= p.snap_out_ms || snap::is_quiet(&f.end, end, f.duration_ms) {
        end = f.duration_ms;
    } else if tail >= p.post_credits_min_ms {
        post = Some(end);
    }
    if end <= start {
        return Vec::new();
    }
    let mut c = Candidate::new(
        source,
        Kind::Credits,
        start,
        (end < f.duration_ms).then_some(end),
        confidence,
    );
    c.is_final = true;
    c.detail = Some(detail.to_string());
    let mut out = vec![c];
    if let Some(p_start) = post {
        let mut c = Candidate::new(source, Kind::PostCredits, p_start, None, confidence - 0.2);
        c.detail = Some(detail.to_string());
        out.push(c);
    }
    out
}

/// Gives credits to the episodes audio matching found none for, from dark
/// text cards, when the season's audio credits show that look ([`cards`]).
/// With credits scores from one scorer on every file ([`score`]), the scores
/// pick the card frames, and a season whose cards are not trusted still gets
/// credits from a scored run that ends near the file end (lower confidence).
fn fill_from_cards(files: &[&FileFeatures], out: &mut [Vec<Candidate>], p: &Params) {
    let scorer = season_scorer(files);
    let cp = cards::Params {
        use_scores: scorer.is_some(),
        ..p.cards.clone()
    };
    let runs: Vec<Vec<(i64, i64)>> = files.iter().map(|f| cards::runs(&f.end, &cp)).collect();
    let audio = |cands: &[Candidate]| {
        cands
            .iter()
            .find(|c| c.kind == Kind::Credits)
            .map(|c| (c.start_ms, c.end_ms.unwrap_or(i64::MAX)))
    };
    let anchors: Vec<Option<(i64, i64)>> = out
        .iter()
        .zip(&runs)
        .filter_map(|(cands, r)| audio(cands).map(|span| cards::within(r, span)))
        .collect();
    let length = cards::season_length(&anchors, &cp);
    if length.is_none() && scorer.is_none() {
        return;
    }
    let agree = anchors.iter().flatten().count();
    for ((f, cands), r) in files.iter().zip(out.iter_mut()).zip(&runs) {
        if let Some(span) = audio(cands) {
            if length.is_some() {
                text_hint(cands, cards::within(r, span), &cp);
            }
            continue;
        }
        let (picked, confidence) = match length {
            Some(length) => (cards::pick(r, length, &cp), 0.6),
            None => (cards::last_near_end(r, f.duration_ms, &cp), 0.5),
        };
        let Some((start, end)) = picked else {
            continue;
        };
        if talks(f, start, end, p) {
            continue;
        }
        let mut detail = serde_json::json!({
            "cards": true,
            "support": agree,
            "anchors": anchors.len(),
        });
        note_subs(f, &mut detail);
        if let Some(id) = scorer {
            detail["scorer"] = id.into();
            if length.is_none() {
                detail["sole"] = true.into();
            }
        }
        cands.extend(credits(
            f,
            start,
            end,
            Source::Visual,
            confidence,
            detail,
            p,
        ));
    }
}

/// Whether the file's subtitles show more than [`Params::dialogue_max_ms`]
/// of dialogue between `start` and `end`. Files without cues pass.
fn talks(f: &FileFeatures, start: i64, end: i64, p: &Params) -> bool {
    f.dialogue
        .as_deref()
        .is_some_and(|cues| subs::dialogue_in(cues, start, end) > p.dialogue_max_ms)
}

/// Marks a picture-only candidate's detail when subtitles were checked.
fn note_subs(f: &FileFeatures, detail: &mut serde_json::Value) {
    if f.dialogue.is_some() {
        detail["subs"] = true.into();
    }
}

/// The scorer id every file's end window was scored by, if they all share one.
fn season_scorer<'a>(files: &[&'a FileFeatures]) -> Option<&'a str> {
    let first = files.first()?.end.scorer.as_str();
    (!first.is_empty() && files.iter().all(|f| f.end.scorer == first)).then_some(first)
}

/// Notes where the credits text starts, when a card run in the audio credits
/// starts before them (text over the last scene): `"text_ms"` in the audio
/// credits' detail. The start itself stays at the audio, so a skip never cuts
/// dialogue.
fn text_hint(cands: &mut [Candidate], run: Option<(i64, i64)>, p: &cards::Params) {
    let Some((text, _)) = run else { return };
    let Some(c) = cands.iter_mut().find(|c| c.kind == Kind::Credits) else {
        return;
    };
    // Under a second is the same start, give or take a frame or a snap.
    let lead = c.start_ms - text;
    if lead < 1_000 || lead > p.text_lead_ms {
        return;
    }
    let mut detail = c
        .detail
        .as_deref()
        .and_then(|d| serde_json::from_str::<serde_json::Value>(d).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    detail["text_ms"] = text.into();
    c.detail = Some(detail.to_string());
}

fn conf(support: usize) -> f64 {
    (0.5 + 0.1 * support.min(4) as f64).min(0.9)
}

/// Up to `n` other indexes nearest to `i` (episode order), nearest first.
fn partners(i: usize, len: usize, n: usize) -> Vec<usize> {
    let mut out = Vec::with_capacity(n);
    let mut d = 1;
    while out.len() < n && (i >= d || i + d < len) {
        if i + d < len {
            out.push(i + d);
        }
        if out.len() < n && i >= d {
            out.push(i - d);
        }
        d += 1;
    }
    out
}

/// The span most of `spans` agree on (start and end each within `tol`
/// items): the median of the agreeing spans, and how many agree. Ties go to
/// the longer span.
fn consensus(spans: &[(usize, usize)], tol: usize) -> Option<(usize, usize, usize)> {
    let near = |a: usize, b: usize| a.abs_diff(b) <= tol;
    let best = spans.iter().max_by_key(|&&(s, e)| {
        let n = spans
            .iter()
            .filter(|&&(s2, e2)| near(s, s2) && near(e, e2))
            .count();
        (n, e - s)
    })?;
    let mut starts: Vec<usize> = Vec::new();
    let mut ends: Vec<usize> = Vec::new();
    for &(s, e) in spans {
        if near(best.0, s) && near(best.1, e) {
            starts.push(s);
            ends.push(e);
        }
    }
    starts.sort_unstable();
    ends.sort_unstable();
    Some((starts[starts.len() / 2], ends[ends.len() / 2], starts.len()))
}

#[cfg(test)]
pub(crate) mod tests;
