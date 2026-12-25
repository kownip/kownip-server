//! What a slow conversion sends before its segment ([`super::OnWait`]), and what
//! a player gets that goes on after a broken line.
//!
//! AVPlayer and Media3 count every byte they got, and ask for the rest from that
//! count on. So the bytes sent early belong to the segment for the rest of the
//! session: each of its answers begins with the same ones, and a range counts
//! them. A range over other bytes than the player has gets a 416.
use super::server::{generated_response, range_refused, single_range};
use super::{Request, Response};
use crate::lru::LruMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};

/// How many segments of a session are remembered. A range follows within
/// seconds, and players load few segments at once.
const SEGMENTS: usize = 64;
/// More than play at once. A session is forgotten when it ends; this bounds what
/// a request leaves that came in at that moment.
const SESSIONS: usize = 1000;

#[derive(Default)]
pub(super) struct Fillers(Mutex<LruMap<String, Session>>);

#[derive(Default)]
struct Session {
    segments: LruMap<String, Arc<Mutex<Known>>>,
    /// Filler was forgotten, so a range can be over bytes that nobody knows.
    forgot: bool,
}

/// What a session was sent of one segment.
#[derive(Default)]
struct Known {
    /// The filler pieces that an answer begins with.
    pieces: usize,
    /// The segment that followed them.
    segment: Option<u64>,
    /// How often an answer got as far as the segment.
    ready: usize,
    /// `pieces` and `segment` before the segment had to be converted again.
    before: Option<(usize, u64)>,
    /// There were answers with other bytes: a range can continue any of them.
    mixed: bool,
}

impl Fillers {
    fn known(&self, request: &Request, range: bool) -> Arc<Mutex<Known>> {
        if request.viewer.is_empty() {
            return Arc::default();
        }
        let mut sessions = self.0.lock().unwrap();
        if sessions.touch(&request.viewer).is_none() {
            sessions.insert(request.viewer.clone(), Session::default());
            if sessions.len() > SESSIONS {
                sessions.pop_oldest();
            }
        }
        let session = sessions.touch(&request.viewer).unwrap();
        if let Some(known) = session.segments.touch(&request.path) {
            return known.clone();
        }
        let known = Arc::new(Mutex::new(Known {
            mixed: range && session.forgot,
            ..Known::default()
        }));
        session.segments.insert(request.path.clone(), known.clone());
        if session.segments.len() > SEGMENTS {
            if let Some((_, old)) = session.segments.pop_oldest() {
                let old = old.lock().unwrap();
                session.forgot |= old.pieces > 0 || old.mixed;
            }
        }
        known
    }

    pub(super) fn release(&self, viewer: &str) {
        self.0.lock().unwrap().remove(&viewer.to_string());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ts,
    Init,
    Fmp4,
}

impl Kind {
    /// An empty `free` box. Not of 8 bytes: the Android app takes those out
    /// before it counts.
    const FREE: &'static [u8] = b"\0\0\0\x10free\0\0\0\0\0\0\0\0";
    /// AVPlayer refuses an init segment that does not begin with this box.
    const FTYP: &'static [u8] = b"\0\0\0\x18ftypiso6\0\0\x02\0iso6mp41";

    fn piece(self, index: usize) -> Vec<u8> {
        match self {
            Kind::Ts => {
                // A null packet.
                let mut packet = vec![0xff; 188];
                packet[..4].copy_from_slice(&[0x47, 0x1f, 0xff, 0x10]);
                packet
            }
            Kind::Init if index == 0 => Self::FTYP.to_vec(),
            Kind::Init | Kind::Fmp4 => Self::FREE.to_vec(),
        }
    }

    fn pieces(self, from: usize, to: usize) -> Vec<u8> {
        (from..to).flat_map(|index| self.piece(index)).collect()
    }

    /// The segment as it follows `pieces`.
    fn after(self, pieces: usize, segment: &[u8]) -> &[u8] {
        if self == Kind::Init && pieces > 0 {
            &segment[ftyp_len(segment)..]
        } else {
            segment
        }
    }
}

/// The length of the `ftyp` box that `init` begins with.
fn ftyp_len(init: &[u8]) -> usize {
    match init {
        [a, b, c, d, b'f', b't', b'y', b'p', ..] => {
            (u32::from_be_bytes([*a, *b, *c, *d]) as usize).min(init.len())
        }
        _ => 0,
    }
}

/// One request for a converted segment.
pub(super) struct Filler<'a> {
    request: &'a Request,
    content_type: &'static str,
    kind: Kind,
    known: Arc<Mutex<Known>>,
    /// [`Known::ready`] when the request came.
    ready: usize,
    /// The answer may begin before the segment is ready.
    early: bool,
    sent: std::cell::Cell<usize>,
}

impl<'a> Filler<'a> {
    pub(super) fn new(fillers: &Fillers, request: &'a Request, route: super::Kind) -> Self {
        let (kind, content_type) = match route {
            super::Kind::HlsTs => (Kind::Ts, "video/mp2t"),
            super::Kind::HlsInit => (Kind::Init, "video/mp4"),
            _ => (Kind::Fmp4, "video/mp4"),
        };
        let range = request.header_str("range").unwrap_or_default();
        let known = fillers.known(request, !range.is_empty());
        let (ready, pieces) = {
            let known = known.lock().unwrap();
            (known.ready, known.pieces)
        };
        // A player that has nothing but filler gets the whole answer again, and
        // skips what it has: it would drop a silent request, and the length that
        // a range needs is not known yet.
        let has = range
            .strip_prefix("bytes=")
            .and_then(|range| range.strip_suffix('-'));
        let early = range.is_empty()
            || has
                .and_then(|has| has.parse::<usize>().ok())
                .is_some_and(|has| has <= kind.pieces(0, pieces).len());
        Filler {
            request,
            content_type,
            kind,
            known,
            ready,
            early: early && request.method == "GET",
            sent: 0.into(),
        }
    }

    /// The conversion goes on, and the player hears of it.
    pub(super) fn send(&self) {
        let (Some(on_wait), true) = (&self.request.on_wait, self.early) else {
            return;
        };
        let pieces = {
            let mut known = self.known.lock().unwrap();
            if let Some(segment) = known.segment {
                if known.ready != self.ready {
                    // Another answer has the segment, so this one is about to.
                    return;
                }
                known.before = Some((known.pieces, segment));
                known.segment = None;
                known.pieces = 0;
            }
            if known.pieces == self.sent.get() {
                known.pieces += 1;
            }
            known.pieces
        };
        for index in self.sent.get()..pieces {
            let piece = self.kind.piece(index);
            on_wait(super::waiting_response(self.content_type, piece));
            self.sent.set(index + 1);
        }
    }

    /// The answer, or what is left of it after the pieces that were sent.
    pub(super) fn answer(self, segment: Vec<u8>) -> Response {
        if self.request.method != "GET" {
            return generated_response(self.request, segment, self.content_type);
        }
        let mut hasher = DefaultHasher::new();
        segment.hash(&mut hasher);
        let hash = hasher.finish();
        let sent = self.sent.get();
        let mut known = self.known.lock().unwrap();
        let pieces = known.pieces.max(sent);
        let body = |from| {
            if pieces == 0 {
                return segment;
            }
            let mut body = self.kind.pieces(from, pieces);
            body.extend_from_slice(self.kind.after(pieces, &segment));
            body
        };
        if sent == 0 {
            let whole = body(0);
            let filler = self.kind.pieces(0, pieces).len();
            let range = self.request.header_str("range");
            let from = range.and_then(|range| single_range(range, whole.len()));
            let nothing_sent = known.pieces == 0 && known.segment.is_none();
            if matches!(from, Some(Ok((from, _))) if from > filler)
                && (known.mixed || (known.segment != Some(hash) && !nothing_sent))
            {
                return range_refused(whole.len());
            }
            known.settle(pieces, hash);
            return generated_response(self.request, whole, self.content_type);
        }
        known.settle(pieces, hash);
        super::waiting_response(self.content_type, body(sent))
    }
}

impl Known {
    /// An answer has the segment.
    fn settle(&mut self, pieces: usize, segment: u64) {
        let before = self.segment.map(|segment| (self.pieces, segment));
        let before = before.or(self.before.take());
        self.mixed |= before.is_some_and(|before| before != (pieces, segment));
        self.pieces = pieces;
        self.segment = Some(segment);
        self.ready += 1;
    }
}

#[cfg(test)]
#[path = "filler_tests.rs"]
mod tests;
