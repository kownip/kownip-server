//! The chapters in the stored probe (`video_file_media.media_info`, vod's
//! MediaInfo JSON: `extra.chapters`), and the segments the named ones give.
//! Zero media reads.
//!
//! The JSON is read as plain `serde_json::Value`, so this module does not name
//! vod types (only the moss-vodengine crate may).

use serde::Serialize;
use serde_json::Value;

use super::{Candidate, Kind, Source};

/// Confidence of a named chapter mark: the release author placed it on this
/// exact file.
const CHAPTER_CONFIDENCE: f64 = 0.9;

/// One chapter of a file, as a player shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chapter {
    /// Where it starts.
    pub start_ms: i64,
    /// Where it ends: its own end mark, else the start of the next chapter.
    /// `None` when it runs to the end of the file.
    pub end_ms: Option<i64>,
    /// The name the file gives it; empty for none.
    pub title: String,
}

/// The chapters in a `media_info` JSON, in time order: those of the first
/// edition (ordered chapters can hold alternate cuts) that are not hidden and
/// start before the end of the file. A bad document gives nothing.
pub fn list(media_info: &str) -> Vec<Chapter> {
    let Ok(doc) = serde_json::from_str::<Value>(media_info) else {
        return Vec::new();
    };
    let Some(list) = doc
        .get("extra")
        .and_then(|e| e.get("chapters"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let edition_of = |c: &Value| c.get("edition").and_then(Value::as_i64).unwrap_or(0);
    let Some(edition) = list.iter().map(edition_of).min() else {
        return Vec::new();
    };
    let duration = doc.get("duration_ms").and_then(Value::as_i64).unwrap_or(0);
    let mut out: Vec<Chapter> = list
        .iter()
        .filter(|c| edition_of(c) == edition)
        .filter(|c| !c.get("hidden").and_then(Value::as_bool).unwrap_or(false))
        .filter_map(|c| {
            let start_ms = c.get("start_ms").and_then(Value::as_i64)?;
            let end_ms = c.get("end_ms").and_then(Value::as_i64);
            let title = c.get("title").and_then(Value::as_str).unwrap_or("");
            Some(Chapter {
                start_ms,
                end_ms: end_ms.filter(|end| *end > start_ms),
                title: title.to_string(),
            })
        })
        .filter(|c| duration <= 0 || c.start_ms < duration)
        .collect();
    out.sort_by_key(|c| c.start_ms);
    let starts: Vec<i64> = out.iter().map(|c| c.start_ms).collect();
    for (chapter, next) in out.iter_mut().zip(starts.iter().skip(1)) {
        chapter.end_ms = chapter.end_ms.or(Some(*next));
    }
    out
}

/// The candidates named chapters give, from a `media_info` JSON. Unnamed or
/// unrecognised chapters give nothing; a bad document gives nothing.
pub fn from_media_info(media_info: &str) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = Vec::new();
    for Chapter {
        start_ms,
        end_ms,
        title,
    } in list(media_info)
    {
        let Some(kind) = kind_of(&title) else {
            continue;
        };
        let mut c = Candidate::new(Source::Chapter, kind, start_ms, end_ms, CHAPTER_CONFIDENCE);
        c.detail = Some(serde_json::json!({ "title": title }).to_string());
        out.push(c);
    }
    // Neighbouring chapters of the same kind ("Opening" + "Opening (cont.)")
    // become one span.
    let mut merged: Vec<Candidate> = Vec::new();
    for c in out {
        if let Some(prev) = merged.last_mut() {
            if prev.kind == c.kind && prev.end_ms == Some(c.start_ms) {
                prev.end_ms = c.end_ms;
                continue;
            }
        }
        merged.push(c);
    }
    if let Some(last_credits) = merged.iter_mut().rev().find(|c| c.kind == Kind::Credits) {
        last_credits.is_final = true;
    }
    merged
}

/// The kind a chapter title names, if any. Titles are compared after
/// lowercasing and turning punctuation into spaces.
pub fn kind_of(title: &str) -> Option<Kind> {
    let norm: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    let words: Vec<&str> = norm.split_whitespace().collect();
    // "Chapter 3: Opening" names the opening; a bare "Chapter 3" names nothing.
    let words: Vec<&str> = match words.as_slice() {
        ["chapter", n, rest @ ..] if n.chars().all(|c| c.is_ascii_digit()) => rest.to_vec(),
        _ => words,
    };
    let text = words.join(" ");
    let first = words.first().copied().unwrap_or("");
    // "OP", "OP1", "OP 2", "ED", "ED2": anime release conventions.
    let numbered = |tag: &str| {
        words.len() <= 2
            && first.starts_with(tag)
            && first[tag.len()..].chars().all(|c| c.is_ascii_digit())
            && words
                .get(1)
                .is_none_or(|w| w.chars().all(|c| c.is_ascii_digit()))
    };

    const POST: &[&str] = &[
        "post credits",
        "post credits scene",
        "post credit scene",
        "mid credits",
        "mid credits scene",
        "after credits",
        "after the credits",
        "stinger",
    ];
    const INTRO: &[&str] = &[
        "intro",
        "introduction",
        "opening",
        "opening credits",
        "opening titles",
        "opening theme",
        "opening song",
        "title sequence",
        "main title",
        "main titles",
        "theme song",
    ];
    const RECAP: &[&str] = &["recap", "previously", "previously on", "last time"];
    const CREDITS: &[&str] = &[
        "credits",
        "end credits",
        "ending credits",
        "closing credits",
        "end titles",
        "ending",
        "ending theme",
        "ending song",
        "outro",
    ];
    const PREVIEW: &[&str] = &[
        "preview",
        "next episode",
        "next episode preview",
        "next time",
        "next on",
        "coming up next",
    ];

    if POST.contains(&text.as_str()) {
        Some(Kind::PostCredits)
    } else if INTRO.contains(&text.as_str()) || numbered("op") || numbered("opening") {
        Some(Kind::Intro)
    } else if RECAP.contains(&text.as_str()) || text.starts_with("previously on ") {
        Some(Kind::Recap)
    } else if CREDITS.contains(&text.as_str()) || numbered("ed") || numbered("ending") {
        Some(Kind::Credits)
    } else if PREVIEW.contains(&text.as_str()) || text.starts_with("next episode ") {
        Some(Kind::Preview)
    } else {
        None
    }
}
