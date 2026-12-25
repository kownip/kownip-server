//! Bounded, probe-only Matroska metadata. Attachment payloads are never read.
use super::*;
use crate::media::ByteString;
use std::collections::HashMap;

/// How much of one section is read.
const SECTION_LIMIT: i64 = 16 << 20;
const MAX_STRING: usize = 64 << 10;
const MAX_ELEMENTS: usize = 100_000;
const MAX_DEPTH: usize = 8;
const MAX_ATTACHMENTS: usize = 1000;
#[derive(Debug, Default, Clone)]
pub struct Extra {
    pub title: ByteString,
    pub muxing_app: ByteString,
    pub writing_app: ByteString,
    pub date_utc_nanos: Option<i64>,
    pub tags: Vec<Tag>,
    pub chapters: Vec<Chapter>,
    pub attachments: Vec<Attachment>,
}
#[derive(Debug, Default, Clone)]
pub struct Tag {
    pub target_type: ByteString,
    pub target_type_value: i64,
    pub track_number: i64,
    pub items: Vec<SimpleTag>,
}
#[derive(Debug, Default, Clone)]
pub struct SimpleTag {
    pub name: ByteString,
    pub value: ByteString,
    pub language: ByteString,
    pub default: bool,
    pub children: Vec<SimpleTag>,
}
#[derive(Debug, Default, Clone)]
pub struct Chapter {
    pub edition: usize,
    pub uid: u64,
    pub start_ms: u64,
    pub end_ms: u64,
    pub title: ByteString,
    pub language: ByteString,
    pub hidden: bool,
    pub children: Vec<Chapter>,
}
#[derive(Debug, Default, Clone)]
pub struct Attachment {
    pub index: usize,
    pub name: ByteString,
    pub mime_type: ByteString,
    pub description: ByteString,
    pub size_bytes: i64,
    pub offset: i64,
}
#[derive(Clone, Copy)]
struct Header {
    id: u32,
    off: i64,
    size: i64,
    end: i64,
    unknown: bool,
}
impl Header {
    fn fits(self, end: i64) -> bool {
        self.unknown || self.end <= end
    }
}
struct ExtraReader<F> {
    read_at: F,
    size: i64,
    scope: i64,
    visits: usize,
}
impl<F: FnMut(i64, &mut [u8]) -> bool> ExtraReader<F> {
    fn read(&mut self, off: i64, n: i64) -> Option<Vec<u8>> {
        if off < 0 || n < 0 || off.checked_add(n)? > self.size {
            return None;
        }
        let mut b = vec![0; usize::try_from(n).ok()?];
        if !(self.read_at)(off, &mut b) {
            return None;
        }
        Some(b)
    }
    fn header(&mut self, off: i64, limit: i64, exact: bool) -> Option<Header> {
        self.visits += 1;
        if self.visits > MAX_ELEMENTS || off < 0 || off >= limit {
            return None;
        }
        let b = if exact {
            let first = self.read(off, 1)?;
            let id_len = first[0].leading_zeros() as i64 + 1;
            if id_len > 4 {
                return None;
            }
            let mid = self.read(off + 1, id_len)?;
            let size_len = mid[(id_len - 1) as usize].leading_zeros() as i64 + 1;
            if size_len > 8 {
                return None;
            }
            let tail = self.read(off + 1 + id_len, size_len - 1)?;
            [first, mid, tail].concat()
        } else {
            self.read(off, 12.min(limit - off))?
        };
        let h = crate::ebml::read_element_header(&b).ok()?;
        let start = off.checked_add(h.len as i64)?;
        let size = h.size as i64;
        Some(Header {
            id: h.id,
            off: start,
            size,
            end: if h.unknown { limit } else { start + size },
            unknown: h.unknown,
        })
    }
    fn children(
        &mut self,
        start: i64,
        end: i64,
        want: &[u32],
        stop_cluster: bool,
    ) -> HashMap<u32, Header> {
        let mut out = HashMap::new();
        let mut off = start;
        while off < end && out.len() < want.len() {
            let Some(h) = self.header(off, end, false) else {
                break;
            };
            if !h.fits(end) {
                break;
            }
            if want.contains(&h.id) {
                out.insert(h.id, h);
            }
            if (stop_cluster && h.id == ID_CLUSTER) || h.unknown {
                break;
            }
            off = h.end;
        }
        out
    }
    fn payload(&mut self, h: Header) -> Option<(Vec<u8>, bool)> {
        if h.unknown || h.end > self.scope {
            return None;
        }
        Some((
            self.read(h.off, h.size.min(SECTION_LIMIT))?,
            h.size > SECTION_LIMIT,
        ))
    }
    fn text(&mut self, h: Header) -> Option<ByteString> {
        if h.unknown {
            return None;
        }
        Some(trim(&self.read(h.off, h.size.min(MAX_STRING as i64))?))
    }
    /// The attached files up to the first one that is damaged. Only headers and
    /// text are read, so the size of a file does not count: a font can be larger
    /// than all that is read here. The text of all files together has a limit.
    fn attachments(&mut self, h: Header) -> Vec<Attachment> {
        let mut out = Vec::new();
        if h.unknown || h.end > self.scope {
            return out;
        }
        let mut text_left = SECTION_LIMIT;
        let mut off = h.off;
        while off < h.end && out.len() < MAX_ATTACHMENTS {
            let Some(ch) = self.header(off, h.end, true).filter(|ch| ch.fits(h.end)) else {
                break;
            };
            if ch.id == ID_ATTACHED_FILE {
                match self.attached_file(ch, &mut text_left) {
                    Some(Some(a)) => out.push(Attachment {
                        index: out.len(),
                        ..a
                    }),
                    Some(None) => {}
                    None => break,
                }
            }
            off = ch.end;
        }
        out
    }
    /// `None`: the element is damaged, or its text is over the limit.
    /// `Some(None)`: it has no data.
    fn attached_file(&mut self, h: Header, text_left: &mut i64) -> Option<Option<Attachment>> {
        let mut a = Attachment::default();
        let mut found = false;
        let mut p = h.off;
        while p < h.end {
            let c = self.header(p, h.end, true)?;
            if !c.fits(h.end) {
                return None;
            }
            let text = match c.id {
                ID_FILE_NAME => Some(&mut a.name),
                ID_FILE_MEDIA_TYPE => Some(&mut a.mime_type),
                ID_FILE_DESCRIPTION => Some(&mut a.description),
                ID_FILE_DATA => {
                    if c.unknown {
                        return None;
                    }
                    a.offset = c.off;
                    a.size_bytes = c.size;
                    found = true;
                    None
                }
                _ => None,
            };
            if let Some(text) = text {
                *text_left -= c.size.min(MAX_STRING as i64);
                if *text_left < 0 {
                    return None;
                }
                *text = self.text(c)?;
            }
            p = c.end;
        }
        Some(found.then_some(a))
    }
}
fn trim(b: &[u8]) -> ByteString {
    let mut end = b.len();
    while end > 0 && b[end - 1] == 0 {
        end -= 1;
    }
    if end > MAX_STRING {
        end = MAX_STRING;
        while end > 0 && b[end] & 0xc0 == 0x80 {
            end -= 1;
        }
    }
    b[..end].to_vec().into()
}
// Parsing a truncated section keeps complete elements before the cut.
fn each<'a>(
    b: &'a [u8],
    truncated: bool,
    mut f: impl FnMut(u32, &'a [u8]) -> Option<()>,
) -> Option<()> {
    let mut off = 0;
    while off < b.len() {
        let h = match crate::ebml::read_element_header(&b[off..]) {
            Ok(v) => v,
            Err(_) if truncated => break,
            Err(_) => return None,
        };
        let start = off.checked_add(h.len)?;
        let end = if h.unknown {
            b.len()
        } else {
            start.checked_add(usize::try_from(h.size).ok()?)?
        };
        if end > b.len() {
            if truncated {
                break;
            }
            return None;
        }
        if f(h.id, &b[start..end]).is_none() {
            if truncated {
                break;
            }
            return None;
        }
        off = end;
    }
    Some(())
}
fn num(b: &[u8]) -> Option<u64> {
    if b.len() > 8 {
        return None;
    }
    Some(b.iter().fold(0u64, |v, &c| v << 8 | c as u64))
}
fn parse_simple(b: &[u8], depth: usize, count: &mut usize) -> Option<SimpleTag> {
    let mut s = SimpleTag {
        default: true,
        ..Default::default()
    };
    *count += 1;
    each(b, false, |id, v| {
        match id {
            ID_TAG_NAME => s.name = trim(v),
            ID_TAG_STRING => s.value = trim(v),
            ID_TAG_LANGUAGE => s.language = trim(v),
            ID_TAG_DEFAULT => s.default = num(v)? != 0,
            ID_SIMPLE_TAG if depth < MAX_DEPTH && *count < 10000 => {
                s.children.push(parse_simple(v, depth + 1, count)?)
            }
            _ => {}
        }
        Some(())
    })?;
    Some(s)
}
fn parse_tags(b: &[u8], truncated: bool, tracks: &HashMap<u64, i64>) -> Option<Vec<Tag>> {
    let mut out = Vec::new();
    let mut count = 0;
    each(b, truncated, |id, v| {
        if id != ID_TAG {
            return Some(());
        }
        let mut t = Tag {
            target_type_value: 50,
            ..Default::default()
        };
        let mut uid = None;
        each(v, false, |id, v| {
            match id {
                ID_TARGETS => each(v, false, |id, v| {
                    match id {
                        ID_TARGET_VALUE => t.target_type_value = num(v)? as i64,
                        ID_TARGET_TYPE => t.target_type = trim(v),
                        ID_TAG_TRACK_UID => uid = Some(num(v)?),
                        _ => {}
                    }
                    Some(())
                })?,
                ID_SIMPLE_TAG if count < 10000 => t.items.push(parse_simple(v, 1, &mut count)?),
                _ => {}
            }
            Some(())
        })?;
        if let Some(uid) = uid {
            let Some(n) = tracks.get(&uid) else {
                return Some(());
            };
            t.track_number = *n;
        }
        if !t.items.is_empty() {
            out.push(t);
        }
        Some(())
    })?;
    Some(out)
}
fn parse_chapter(b: &[u8], edition: usize, depth: usize, count: &mut usize) -> Option<Chapter> {
    *count += 1;
    let mut c = Chapter {
        edition,
        ..Default::default()
    };
    let mut displayed = false;
    each(b, false, |id, v| {
        match id {
            ID_CHAPTER_UID => c.uid = num(v)?,
            ID_CHAPTER_START => c.start_ms = num(v)? / 1_000_000,
            ID_CHAPTER_END => c.end_ms = num(v)? / 1_000_000,
            ID_CHAPTER_HIDDEN => c.hidden = num(v)? != 0,
            ID_CHAPTER_DISPLAY if !displayed => {
                displayed = true;
                each(v, false, |id, v| {
                    match id {
                        ID_CHAP_STRING => c.title = trim(v),
                        ID_CHAP_LANGUAGE => c.language = trim(v),
                        _ => {}
                    }
                    Some(())
                })?;
            }
            ID_CHAPTER_ATOM if depth < MAX_DEPTH && *count < 10000 => c
                .children
                .push(parse_chapter(v, edition, depth + 1, count)?),
            _ => {}
        }
        Some(())
    })?;
    Some(c)
}
fn parse_chapters(b: &[u8], truncated: bool) -> Option<Vec<Chapter>> {
    let mut out = Vec::new();
    let mut count = 0;
    let mut edition = 0;
    each(b, truncated, |id, v| {
        if id == ID_EDITION_ENTRY {
            edition += 1;
            each(v, false, |id, v| {
                if id == ID_CHAPTER_ATOM && count < 10000 {
                    out.push(parse_chapter(v, edition, 1, &mut count)?);
                }
                Some(())
            })?;
        }
        Some(())
    })?;
    Some(out)
}
/// Reads probe-only data using offset reads. The callback returns true only if
/// it filled the complete buffer; it is never asked for attachment data.
pub fn read_extra<F: FnMut(i64, &mut [u8]) -> bool>(size: i64, read_at: F) -> Extra {
    let mut out = Extra::default();
    let mut x = ExtraReader {
        read_at,
        size,
        scope: 0,
        visits: 0,
    };
    let Some(eb) = x.header(0, size, false) else {
        return out;
    };
    if eb.id != IDEBML || !eb.fits(size) {
        return out;
    }
    let Some(seg) = x.header(eb.end, size, false) else {
        return out;
    };
    if seg.id != ID_SEGMENT {
        return out;
    }
    let end = if seg.unknown || seg.end > size {
        size
    } else {
        seg.end
    };
    x.scope = end;
    let top = x.children(seg.off, end, &[ID_SEEK_HEAD, ID_INFO, ID_TRACKS], true);
    if let Some(&h) = top.get(&ID_INFO) {
        if let Some((b, truncated)) = x.payload(h) {
            let mut title = ByteString::default();
            let mut mux = ByteString::default();
            let mut writing = ByteString::default();
            let mut date = None;
            if each(&b, truncated, |id, v| {
                match id {
                    ID_TITLE => title = trim(v),
                    ID_MUXING_APP => mux = trim(v),
                    ID_WRITING_APP => writing = trim(v),
                    ID_DATE_UTC if !v.is_empty() && v.len() <= 8 => {
                        let n = num(v)?;
                        date = Some(((n << (64 - v.len() * 8)) as i64) >> (64 - v.len() * 8));
                    }
                    _ => {}
                }
                Some(())
            })
            .is_some()
            {
                out.title = title;
                out.muxing_app = mux;
                out.writing_app = writing;
                out.date_utc_nanos = date;
            }
        }
    }
    let mut tracks = HashMap::new();
    if let Some(&h) = top.get(&ID_TRACKS) {
        if let Some((b, truncated)) = x.payload(h) {
            if each(&b, truncated, |id, v| {
                if id == ID_TRACK_ENTRY {
                    let mut n = 0;
                    let mut uid = 0;
                    each(v, false, |id, v| {
                        match id {
                            ID_TRACK_NUMBER => n = num(v)?,
                            ID_TRACK_UID => uid = num(v)?,
                            _ => {}
                        }
                        Some(())
                    })?;
                    if n != 0 && uid != 0 {
                        tracks.insert(uid, n as i64);
                    }
                }
                Some(())
            })
            .is_none()
            {
                tracks.clear();
            }
        }
    }
    let wanted = [ID_TAGS, ID_CHAPTERS, ID_ATTACHMENTS];
    let mut found = HashMap::new();
    let mut cues_at = None;
    if let Some(&h) = top.get(&ID_SEEK_HEAD) {
        if let Some((b, truncated)) = x.payload(h) {
            let mut entries = HashMap::new();
            if each(&b, truncated, |id, v| {
                if id == ID_SEEK_ENTRY {
                    let mut seek_id = 0;
                    let mut pos = 0;
                    each(v, false, |id, v| {
                        match id {
                            ID_SEEK_ID => seek_id = num(v)?,
                            ID_SEEK_POSITION => pos = num(v)?,
                            _ => {}
                        }
                        Some(())
                    })?;
                    let Some(at) = seg.off.checked_add_unsigned(pos) else {
                        return Some(());
                    };
                    if seek_id == ID_CUES as u64 {
                        cues_at = Some(at);
                    } else if seek_id <= u32::MAX as u64 && wanted.contains(&(seek_id as u32)) {
                        entries.insert(seek_id as u32, at);
                    }
                }
                Some(())
            })
            .is_some()
            {
                for (id, pos) in entries {
                    if let Some(h) = x.header(pos, end, false) {
                        if h.id == id {
                            found.insert(id, h);
                        }
                    }
                }
            }
        }
    }
    // Search for what the SeekHead does not list, but never walk the Clusters:
    // on a large remote file each top-level header there costs a seek (and a
    // read-ahead window). Search the head up to the first Cluster, then the
    // tail from the end of the Cues (from the SeekHead) up to the next Cluster.
    // A section between two Clusters is legal but rare; it is not found.
    let missing = |found: &HashMap<u32, Header>| -> Vec<u32> {
        wanted
            .into_iter()
            .filter(|id| !found.contains_key(id))
            .collect()
    };
    let want = missing(&found);
    if !want.is_empty() {
        found.extend(x.children(seg.off, end, &want, true));
    }
    let want = missing(&found);
    if let (false, Some(pos)) = (want.is_empty(), cues_at) {
        if let Some(cues) = x.header(pos, end, false) {
            if cues.id == ID_CUES && !cues.unknown && cues.fits(end) {
                found.extend(x.children(cues.end, end, &want, true));
            }
        }
    }
    if let Some(&h) = found.get(&ID_TAGS) {
        if let Some((b, truncated)) = x.payload(h) {
            out.tags = parse_tags(&b, truncated, &tracks).unwrap_or_default();
        }
    }
    if let Some(&h) = found.get(&ID_CHAPTERS) {
        if let Some((b, truncated)) = x.payload(h) {
            out.chapters = parse_chapters(&b, truncated).unwrap_or_default();
        }
    }
    if let Some(&h) = found.get(&ID_ATTACHMENTS) {
        out.attachments = x.attachments(h);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn el(id: u32, payload: &[u8]) -> Vec<u8> {
        let bytes = id.to_be_bytes();
        let i = bytes.iter().position(|&b| b != 0).unwrap_or(3);
        let mut out = bytes[i..].to_vec();
        let mut w = 1;
        while w < 8 && payload.len() as u64 >= (1u64 << (7 * w)) - 1 {
            w += 1;
        }
        let size = payload.len() as u64 | 1u64 << (7 * w);
        for j in (0..w).rev() {
            out.push((size >> (8 * j)) as u8);
        }
        out.extend(payload);
        out
    }
    fn u(id: u32, n: u64) -> Vec<u8> {
        let b = n.to_be_bytes();
        el(id, &b[b.iter().position(|&v| v != 0).unwrap_or(7)..])
    }
    fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }
    fn file(parts: &[Vec<u8>]) -> Vec<u8> {
        cat(&[
            el(IDEBML, &el(0x4282, b"matroska")),
            el(ID_SEGMENT, &cat(parts)),
        ])
    }
    fn read(b: &[u8]) -> Extra {
        read_extra(b.len() as i64, |off, dst| {
            dst.copy_from_slice(&b[off as usize..off as usize + dst.len()]);
            true
        })
    }
    fn simple(name: &[u8], value: &[u8], child: &[u8]) -> Vec<u8> {
        el(
            ID_SIMPLE_TAG,
            &cat(&[
                el(ID_TAG_NAME, name),
                el(ID_TAG_STRING, value),
                child.to_vec(),
            ]),
        )
    }
    fn tags(item: &[u8]) -> Vec<u8> {
        el(ID_TAGS, &el(ID_TAG, item))
    }
    // A large remote file: the SeekHead lists the Cues but no Tags, Chapters
    // or Attachments. The search must not read a header inside the Clusters
    // (each is a seek); it finds Chapters before the first Cluster and Tags
    // after the Cues.
    #[test]
    fn missing_sections_search_skips_clusters() {
        let seek = |id: u32, pos: u32| {
            el(
                ID_SEEK_ENTRY,
                &cat(&[
                    u(ID_SEEK_ID, id as u64),
                    el(ID_SEEK_POSITION, &pos.to_be_bytes()),
                ]),
            )
        };
        let info = el(ID_INFO, &el(ID_TITLE, b"Feature title"));
        let chapters = el(
            ID_CHAPTERS,
            &el(
                ID_EDITION_ENTRY,
                &el(
                    ID_CHAPTER_ATOM,
                    &cat(&[
                        u(ID_CHAPTER_UID, 1),
                        el(ID_CHAPTER_DISPLAY, &el(ID_CHAP_STRING, b"Intro")),
                    ]),
                ),
            ),
        );
        let mut clusters = Vec::new();
        for _ in 0..2000 {
            clusters.extend(el(ID_CLUSTER, &[0; 64]));
        }
        let cues = el(ID_CUES, &[0; 32]);
        let tag_section = tags(&simple(b"LATE", b"after cues", &[]));
        let head_len = el(ID_SEEK_HEAD, &seek(ID_CUES, 0)).len();
        let cues_pos = head_len + info.len() + chapters.len() + clusters.len();
        for (listed, tags_found) in [(true, true), (false, false)] {
            let head = if listed {
                el(ID_SEEK_HEAD, &seek(ID_CUES, cues_pos as u32))
            } else {
                el(ID_SEEK_HEAD, &seek(ID_INFO, head_len as u32))
            };
            let data = file(&[cat(&[
                head,
                info.clone(),
                chapters.clone(),
                clusters.clone(),
                cues.clone(),
                tag_section.clone(),
            ])]);
            let first_cluster = data
                .windows(4)
                .position(|w| w == ID_CLUSTER.to_be_bytes())
                .unwrap();
            let cues_off = first_cluster + clusters.len();
            let mut reads = Vec::new();
            let x = read_extra(data.len() as i64, |off, dst| {
                reads.push((off as usize, dst.len()));
                dst.copy_from_slice(&data[off as usize..off as usize + dst.len()]);
                true
            });
            assert_eq!(x.title, "Feature title");
            assert_eq!(x.chapters.len(), 1);
            assert_eq!(x.chapters[0].title, "Intro");
            assert_eq!(x.tags.len(), usize::from(tags_found));
            if tags_found {
                assert_eq!(x.tags[0].items[0].value, "after cues");
            }
            for &(off, _) in &reads {
                assert!(
                    off <= first_cluster || off >= cues_off,
                    "read at {off} inside the Clusters [{first_cluster},{cues_off})"
                );
            }
            assert!(reads.len() < 32, "{} reads", reads.len());
        }
    }

    /// A file that is not in memory: the parts that are not zero.
    struct Sparse {
        parts: Vec<(i64, Vec<u8>)>,
        size: i64,
    }
    impl Sparse {
        /// The file, and the bytes that were read.
        fn read(&self) -> (Extra, i64) {
            let mut read = 0;
            let x = read_extra(self.size, |off, dst| {
                read += dst.len() as i64;
                for (i, b) in dst.iter_mut().enumerate() {
                    let at = off + i as i64;
                    let part = self.parts.iter().rev().find(|(start, _)| *start <= at);
                    *b = part
                        .and_then(|(start, bytes)| bytes.get((at - start) as usize))
                        .copied()
                        .unwrap_or(0);
                }
                true
            });
            (x, read)
        }
    }
    /// The header of an element of `size` bytes.
    fn head(id: u32, size: i64) -> Vec<u8> {
        let mut out = id
            .to_be_bytes()
            .into_iter()
            .skip_while(|&b| b == 0)
            .collect::<Vec<_>>();
        out.extend((size as u64 | 1 << 56).to_be_bytes());
        out
    }
    /// A Matroska file with these attachments: the text elements before the
    /// data, and the size of the data.
    fn attached(files: &[(Vec<u8>, i64)]) -> Sparse {
        let ebml = el(IDEBML, &el(0x4282, b"matroska"));
        let mut parts = Vec::new();
        let mut at = ebml.len() as i64 + 2 * 12;
        for (text, data) in files {
            let inner = [text.clone(), head(ID_FILE_DATA, *data)].concat();
            let start = [head(ID_ATTACHED_FILE, inner.len() as i64 + data), inner].concat();
            let len = start.len() as i64;
            parts.push((at, start));
            at += len + data;
        }
        let section = at - ebml.len() as i64 - 2 * 12;
        let front = [
            ebml,
            head(ID_SEGMENT, section + 12),
            head(ID_ATTACHMENTS, section),
        ];
        parts.insert(0, (0, front.concat()));
        Sparse { parts, size: at }
    }
    fn named(i: usize) -> Vec<u8> {
        cat(&[
            el(ID_FILE_NAME, format!("font {i}.ttf").as_bytes()),
            el(ID_FILE_MEDIA_TYPE, b"font/ttf"),
        ])
    }

    /// An episode with 43 fonts of which the ninth has 23 MB, and one with a
    /// font over 4 GB: every font is listed, and their data is not read.
    #[test]
    fn every_attachment_is_listed_whatever_the_size_of_the_others() {
        for big in [23_000_000, 5 << 30] {
            let size = |i| if i == 8 { big } else { 90_000 + i as i64 };
            let fonts: Vec<_> = (0..43).map(|i| (named(i), size(i))).collect();
            let file = attached(&fonts);
            let (x, read) = file.read();
            assert_eq!(x.attachments.len(), 43, "{big}");
            for (i, a) in x.attachments.iter().enumerate() {
                assert_eq!(
                    (a.index, a.name.clone(), a.size_bytes),
                    (i, format!("font {i}.ttf").into_bytes().into(), size(i))
                );
            }
            let last = &x.attachments[42];
            assert_eq!(last.offset + last.size_bytes, file.size);
            assert!(read < 8_000, "{read} bytes read");
        }
    }

    /// Hostile files: too many attachments, and too much text in one or in all.
    #[test]
    fn attachments_have_a_limit_of_files_and_of_text() {
        let many: Vec<_> = (0..1_100).map(|i| (named(i), 1)).collect();
        assert_eq!(attached(&many).read().0.attachments.len(), 1_000);

        let long = el(ID_FILE_NAME, &vec![b'a'; MAX_STRING]);
        let long_names: Vec<_> = (0..300).map(|_| (long.clone(), 1)).collect();
        let (x, read) = attached(&long_names).read();
        assert_eq!(x.attachments.len(), 256);
        assert!(read < SECTION_LIMIT + 100_000, "{read} bytes read");

        let repeated = vec![(long.repeat(300), 1), (named(1), 1)];
        let (x, read) = attached(&repeated).read();
        assert!(x.attachments.is_empty());
        assert!(read < SECTION_LIMIT + 100_000, "{read} bytes read");
    }

    /// A damaged attachment does not hide the ones before it.
    #[test]
    fn the_attachments_before_a_damaged_one_are_listed() {
        let mut file = attached(&[(named(0), 20 << 20), (named(1), 10), (named(2), 10)]);
        let (_, third) = file.parts.last_mut().expect("third");
        third[2..10].copy_from_slice(&(1u64 << 56 | 1 << 40).to_be_bytes());
        let (x, _) = file.read();
        assert_eq!(x.attachments.len(), 2);
    }
}
