//! A text subtitle of a file as a document of its own, in the format the
//! app asks for: SRT, WebVTT, or ASS for an ASS or SSA track.
//!
//! vod builds the documents: the whole WebVTT of any text track (its DASH
//! `sub-tN.vtt` route) and the raw ASS of an ASS or SSA track (`sub-tN.ass`).
//! This module only writes the WebVTT cues as SRT, and drops and shifts the
//! cues before a start position. Every answer has a `Content-Length` and is
//! never compressed: Infuse drops an external subtitle without the length.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::response::Response;
use http::{header, HeaderValue, Method, StatusCode};
use moss_vodengine::VodRequest;

use crate::auth::Caller;
use crate::browse;
use crate::context::Context;
use crate::error::Error;
use crate::media::{self, TrackKind, TICKS_PER_MS};
use crate::playback::playable;
use crate::query::Query;
use crate::routes::Routes;

/// The routes of this area.
pub(crate) fn routes(routes: Routes) -> Routes {
    routes
        .route(
            &[Method::GET],
            "/Videos/{id}/{source}/Subtitles/{index}/Stream.{format}",
            subtitle,
        )
        .route(
            &[Method::GET],
            "/Videos/{id}/{source}/Subtitles/{index}/{ticks}/Stream.{format}",
            subtitle_from,
        )
}

/// A document format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Srt,
    Vtt,
    Ass,
}

impl Format {
    fn of(name: &str) -> Option<Format> {
        match name.to_ascii_lowercase().as_str() {
            "srt" | "subrip" => Some(Format::Srt),
            "vtt" | "webvtt" => Some(Format::Vtt),
            "ass" | "ssa" => Some(Format::Ass),
            _ => None,
        }
    }

    fn content_type(self) -> &'static str {
        match self {
            Format::Srt => "application/x-subrip",
            Format::Vtt => "text/vtt",
            Format::Ass => "text/x-ssa",
        }
    }
}

/// `GET /Videos/{id}/{source}/Subtitles/{index}/Stream.{format}`.
async fn subtitle(
    State(context): State<Context>,
    caller: Caller,
    Path((id, source, index, format)): Path<(String, String, String, String)>,
    query: Query,
) -> Result<Response, Error> {
    let start = query.int("StartPositionTicks").unwrap_or(0);
    document(
        &context, &caller, &id, &source, &index, &format, start, &query,
    )
    .await
}

/// `GET /Videos/{id}/{source}/Subtitles/{index}/{ticks}/Stream.{format}`.
async fn subtitle_from(
    State(context): State<Context>,
    caller: Caller,
    Path((id, source, index, ticks, format)): Path<(String, String, String, String, String)>,
    query: Query,
) -> Result<Response, Error> {
    let start = query
        .int("StartPositionTicks")
        .or_else(|| ticks.parse().ok())
        .unwrap_or(0);
    document(
        &context, &caller, &id, &source, &index, &format, start, &query,
    )
    .await
}

/// The subtitle stream `index` of the file `source` of item `id` in
/// `format`, without the cues that end before `start_ticks`. Their times
/// count from `start_ticks` unless `CopyTimestamps=true`.
#[allow(clippy::too_many_arguments)]
async fn document(
    context: &Context,
    caller: &Caller,
    id: &str,
    source: &str,
    index: &str,
    format: &str,
    start_ticks: i64,
    query: &Query,
) -> Result<Response, Error> {
    let user = browse::identity(caller);
    let found = playable(&context.media, &user, id, Some(source)).await?;
    let file = found.file()?;
    let index: i64 = index.parse().map_err(|_| Error::NotFound)?;
    let track = media::stream_track(file, index)
        .filter(|t| t.kind == TrackKind::Subtitle && t.text)
        .ok_or(Error::NotFound)?;
    let format = Format::of(format)
        .ok_or_else(|| Error::BadRequest("The subtitle format is srt, vtt or ass.".into()))?;
    let ass_track = matches!(track.codec.to_ascii_lowercase().as_str(), "ass" | "ssa");
    if format == Format::Ass && !ass_track {
        return Err(Error::BadRequest(
            "Only an ASS or SSA track is served as ass.".into(),
        ));
    }
    let path = match format {
        Format::Ass => format!("/hls/{}/sub-t{}.ass", file.file.id, track.number),
        Format::Srt | Format::Vtt => format!("/dash/{}/sub-t{}.vtt", file.file.id, track.number),
    };
    let answer = context
        .playback
        .engine
        .serve(VodRequest {
            method: "GET".to_string(),
            path: path.clone(),
            ..VodRequest::default()
        })
        .await;
    match answer.status {
        200 => {}
        404 => return Err(Error::NotFound),
        status => {
            return Err(Error::Internal(format!(
                "subtitle {path}: the video engine answered {status}"
            )))
        }
    }
    let start_ms = start_ticks.max(0) / TICKS_PER_MS;
    let end_ms = query
        .int("EndPositionTicks")
        .filter(|t| *t > 0)
        .map(|t| t / TICKS_PER_MS);
    let shift = query.bool("CopyTimestamps") != Some(true);
    let body = match format {
        Format::Ass => answer.body,
        Format::Vtt if start_ms == 0 && end_ms.is_none() => answer.body,
        Format::Vtt | Format::Srt => {
            let text = String::from_utf8_lossy(&answer.body);
            let cues = window(parse_vtt(&text), start_ms, end_ms, shift);
            if format == Format::Srt {
                write_srt(&cues).into_bytes()
            } else {
                write_vtt(&cues).into_bytes()
            }
        }
    };
    let length = body.len();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(format.content_type()),
    );
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    Ok(response)
}

/// One cue: its times and its text lines.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cue {
    start_ms: i64,
    end_ms: i64,
    text: String,
}

/// The cues of a WebVTT document. Blocks without a timing line (the
/// header, notes, styles) are skipped.
fn parse_vtt(text: &str) -> Vec<Cue> {
    let text = text.replace("\r\n", "\n");
    let mut cues = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    for line in text.split('\n').chain(std::iter::once("")) {
        if !line.trim().is_empty() {
            block.push(line);
            continue;
        }
        if let Some(cue) = cue_of(&block) {
            cues.push(cue);
        }
        block.clear();
    }
    cues
}

fn cue_of(block: &[&str]) -> Option<Cue> {
    let at = block.iter().position(|l| l.contains("-->"))?;
    let (from, to) = block[at].split_once("-->")?;
    let start_ms = timestamp(from.trim())?;
    let end_ms = timestamp(to.split_whitespace().next()?)?;
    Some(Cue {
        start_ms,
        end_ms,
        text: block[at + 1..].join("\n"),
    })
}

/// A WebVTT time (`01:02:03.456` or `02:03.456`) in milliseconds.
fn timestamp(text: &str) -> Option<i64> {
    let (clock, millis) = text.split_once('.')?;
    let millis: i64 = millis.get(..3)?.parse().ok()?;
    let mut seconds = 0;
    for part in clock.split(':') {
        seconds = seconds * 60 + part.parse::<i64>().ok()?;
    }
    Some(seconds * 1000 + millis)
}

/// The cues still on screen at `start_ms` or later and starting before
/// `end_ms`, shifted to count from `start_ms` when `shift`.
fn window(cues: Vec<Cue>, start_ms: i64, end_ms: Option<i64>, shift: bool) -> Vec<Cue> {
    let by = if shift { start_ms } else { 0 };
    cues.into_iter()
        .filter(|c| c.end_ms > start_ms && end_ms.is_none_or(|end| c.start_ms < end))
        .map(|c| Cue {
            start_ms: (c.start_ms - by).max(0),
            end_ms: c.end_ms - by,
            text: c.text,
        })
        .collect()
}

fn clock(ms: i64, separator: char) -> String {
    let ms = ms.max(0);
    format!(
        "{:02}:{:02}:{:02}{separator}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn write_vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n");
    for cue in cues {
        out.push_str(&format!(
            "\n{} --> {}\n{}\n",
            clock(cue.start_ms, '.'),
            clock(cue.end_ms, '.'),
            cue.text
        ));
    }
    out
}

fn write_srt(cues: &[Cue]) -> String {
    let mut out = String::new();
    for (n, cue) in cues.iter().enumerate() {
        out.push_str(&format!(
            "{}\n{} --> {}\n{}\n\n",
            n + 1,
            clock(cue.start_ms, ','),
            clock(cue.end_ms, ','),
            srt_text(&cue.text)
        ));
    }
    out
}

/// WebVTT cue text as SRT text: the `<b>`, `<i>` and `<u>` tags stay,
/// other tags (voices, classes, times) go, and the entities are decoded.
fn srt_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('>') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let tag = &rest[open..open + close + 1];
        let name = tag
            .trim_start_matches('<')
            .trim_start_matches('/')
            .trim_end_matches('>');
        if matches!(name, "b" | "i" | "u") {
            out.push_str(tag);
        }
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", "\u{a0}")
        .replace("&lrm;", "\u{200e}")
        .replace("&rlm;", "\u{200f}")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const VTT: &str = "WEBVTT\n\nNOTE made by vod\n\n1\n00:00:01.000 --> 00:00:02.500 align:start\n<v Anna><i>Hello</i> &amp; bye</v>\n\n01:05.250 --> 01:07.000\nTwo\nlines\n";

    #[test]
    fn webvtt_cues_are_read_and_written_as_srt() {
        let cues = parse_vtt(VTT);
        assert_eq!(cues.len(), 2);
        assert_eq!((cues[1].start_ms, cues[1].end_ms), (65_250, 67_000));
        assert_eq!(
            write_srt(&cues),
            "1\n00:00:01,000 --> 00:00:02,500\n<i>Hello</i> & bye\n\n\
             2\n00:01:05,250 --> 00:01:07,000\nTwo\nlines\n\n"
        );
    }

    #[test]
    fn a_start_drops_and_shifts_the_cues() {
        let cues = window(parse_vtt(VTT), 2_000, None, true);
        assert_eq!(cues[0].start_ms, 0);
        assert_eq!(cues[0].end_ms, 500);
        assert_eq!(cues[1].start_ms, 63_250);
        let kept = window(parse_vtt(VTT), 3_000, Some(66_000), false);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].start_ms, 65_250);
        assert_eq!(
            write_vtt(&kept),
            "WEBVTT\n\n00:01:05.250 --> 00:01:07.000\nTwo\nlines\n"
        );
    }
}
