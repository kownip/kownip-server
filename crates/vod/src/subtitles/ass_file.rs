use super::Block;

pub const DEFAULT_ASS_HEADER: &str = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

/// The columns of the rows [`ass_events`] writes.
const EVENTS_HEAD: &str =
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

fn timestamp(ms: i64) -> String {
    let cs = ms.max(0) / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        cs / 360000,
        cs / 6000 % 60,
        cs / 100 % 60,
        cs % 100
    )
}
pub(super) fn normalized(data: &[u8]) -> Vec<u8> {
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        if data[i] == b'\r' {
            out.push(b'\n');
            if data.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
        } else {
            out.push(data[i]);
        }
        i += 1;
    }
    out
}
/// A whole ASS/SSA document: [`ass_header`] then [`ass_events`].
pub fn build_ass_file(codec_private: &[u8], blocks: &[Block]) -> Vec<u8> {
    let mut out = ass_header(codec_private);
    out.extend_from_slice(&ass_events(blocks));
    out
}

/// The document head of an ASS/SSA track: its CodecPrivate (script info,
/// styles, the `[Events]` format line) without trailing line breaks, plus one
/// `\n`; [`DEFAULT_ASS_HEADER`] when CodecPrivate is blank. A CodecPrivate that
/// does not end in an `[Events]` section with its format line (some stop after
/// the styles) gets one: without it a client cannot read the rows.
pub fn ass_header(codec_private: &[u8]) -> Vec<u8> {
    let blank = std::str::from_utf8(codec_private).is_ok_and(|s| s.trim().is_empty());
    if blank {
        return DEFAULT_ASS_HEADER.as_bytes().to_vec();
    }
    let end = codec_private
        .iter()
        .rposition(|&b| b != b'\r' && b != b'\n')
        .map_or(0, |i| i + 1);
    let mut h = codec_private[..end].to_vec();
    h.push(b'\n');
    if !ends_in_events(&h) {
        h.push(b'\n');
        h.extend_from_slice(EVENTS_HEAD.as_bytes());
    }
    h
}

/// Whether the last section of a script is `[Events]` and has a format line.
fn ends_in_events(script: &[u8]) -> bool {
    let (mut events, mut format) = (false, false);
    for line in script.split(|&b| b == b'\n' || b == b'\r') {
        let line = line.trim_ascii();
        if line.starts_with(b"[") && line.ends_with(b"]") {
            events = line.eq_ignore_ascii_case(b"[Events]");
            format = false;
        } else if line.len() >= 7 && line[..7].eq_ignore_ascii_case(b"Format:") {
            format = true;
        }
    }
    events && format
}

/// The `Dialogue:` rows of `blocks` (Matroska ASS/SSA block payloads), one
/// per line, in ReadOrder. A block without a duration ends at the next later
/// start among `blocks`, else 5 s after its start: for a part of a track
/// (a segment) that next start is looked up in that part only.
pub fn ass_events(blocks: &[Block]) -> Vec<u8> {
    let mut starts: Vec<_> = blocks.iter().map(|b| b.start_ms).collect();
    starts.sort_unstable();
    let mut rows: Vec<(i64, Vec<u8>)> = Vec::new();
    for block in blocks {
        let end = if block.duration_ms > 0 {
            block.start_ms.saturating_add(block.duration_ms)
        } else {
            starts
                .get(starts.partition_point(|&s| s <= block.start_ms))
                .copied()
                .unwrap_or_else(|| block.start_ms.saturating_add(5000))
        };
        let data = normalized(&block.data);
        for mut line in data.split(|&b| b == b'\n') {
            if line.is_empty() || line.starts_with(b"Comment:") {
                continue;
            }
            if let Some(rest) = line.strip_prefix(b"Dialogue:") {
                line = rest;
                while line.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
                    line = &line[1..];
                }
            }
            let fields: Vec<_> = line.splitn(9, |&b| b == b',').collect();
            if fields.len() != 9 {
                continue;
            }
            let order = std::str::from_utf8(fields[0])
                .ok()
                .and_then(|s| s.trim().parse::<i64>().ok())
                .unwrap_or(0);
            let mut row = b"Dialogue: ".to_vec();
            row.extend_from_slice(fields[1]);
            row.push(b',');
            row.extend_from_slice(timestamp(block.start_ms).as_bytes());
            row.push(b',');
            row.extend_from_slice(timestamp(end).as_bytes());
            for field in &fields[2..] {
                row.push(b',');
                row.extend_from_slice(field);
            }
            rows.push((order, row));
        }
    }
    rows.sort_by_key(|r| r.0);
    let mut out = Vec::new();
    for (_, row) in rows {
        out.extend_from_slice(&row);
        out.push(b'\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn block(start_ms: i64, duration_ms: i64, data: &str) -> Block {
        Block {
            start_ms,
            duration_ms,
            data: data.as_bytes().to_vec(),
        }
    }

    /// Seven Samurai's CodecPrivate stops after the styles. Players that read
    /// the columns from the header then show no line at all.
    #[test]
    fn a_header_always_ends_in_the_events_format() {
        let styles =
            "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\nFormat: Name\nStyle: Default";
        let complete = format!("{styles}\n\n{EVENTS_HEAD}");
        let head = |private: &str| String::from_utf8(ass_header(private.as_bytes())).unwrap();
        for private in [
            styles.to_string(),
            format!("{styles}\r\n\r\n"),
            complete.clone(),
        ] {
            assert_eq!(head(&private), complete);
        }
        // The section without its columns, and another section after it.
        for tail in [
            "[Events]",
            "[events]\nFormat: Text\n[Fonts]\nfontname: a.ttf",
        ] {
            let private = format!("{styles}\n{tail}");
            assert_eq!(head(&private), format!("{private}\n\n{EVENTS_HEAD}"));
        }
        // A script with its own columns keeps them.
        let own = format!("{styles}\r\n[EVENTS]\r\nFormat: Marked, Start, End, Text\n");
        assert_eq!(head(&own), own);
        let blocks = [block(0, 1000, "0,0,Default,,0,0,0,,Hello")];
        let file = String::from_utf8(build_ass_file(styles.as_bytes(), &blocks)).unwrap();
        assert!(file.ends_with("Text\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Hello\n"));
        assert!(DEFAULT_ASS_HEADER.ends_with(EVENTS_HEAD));
    }
}
