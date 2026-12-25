use super::*;
use crate::httpx::Kind as Route;

const SEGMENT: &[u8] = b"\0\0\0\x18stypmsdh the segment";
const OTHER: &[u8] = b"\0\0\0\x18stypmsdh made again";

/// One session at one address.
struct Player<'a> {
    fillers: &'a Fillers,
    viewer: &'a str,
    route: Route,
    path: String,
}

impl<'a> Player<'a> {
    fn new(fillers: &'a Fillers, viewer: &'a str) -> Self {
        Player {
            fillers,
            viewer,
            route: Route::HlsFmp4,
            path: "seg-1.m4s".into(),
        }
    }

    /// The status and all bytes of an answer. `wait` gets what says that the
    /// conversion goes on; after it `segment` is ready.
    fn ask(&self, range: &str, segment: &[u8], wait: impl FnOnce(&dyn Fn())) -> (u16, Vec<u8>) {
        let early = Arc::new(Mutex::new(Vec::new()));
        let pieces = early.clone();
        let mut request = Request {
            method: "GET".into(),
            path: self.path.clone(),
            viewer: self.viewer.into(),
            on_wait: Some(Arc::new(move |piece| {
                pieces.lock().unwrap().extend(piece.body);
            })),
            ..Default::default()
        };
        if !range.is_empty() {
            request.headers.insert("range", range);
        }
        let filler = Filler::new(self.fillers, &request, self.route);
        wait(&|| filler.send());
        let response = filler.answer(segment.to_vec());
        let mut got = std::mem::take(&mut *early.lock().unwrap());
        got.extend(response.body);
        (response.status, got)
    }

    fn whole(&self, segment: &[u8], waits: usize) -> Vec<u8> {
        let (status, got) = self.ask("", segment, |send| (0..waits).for_each(|_| send()));
        assert_eq!(status, 200);
        got
    }

    fn rest(&self, from: usize, segment: &[u8]) -> (u16, Vec<u8>) {
        self.ask(&format!("bytes={from}-"), segment, |_| {})
    }

    /// Every range behind the first `from` bytes is over `got`.
    fn continues(&self, got: &[u8], segment: &[u8]) {
        for from in 0..got.len() {
            assert_eq!(self.rest(from, segment), (206, got[from..].to_vec()));
        }
    }

    fn refuses(&self, from: usize, segment: &[u8]) {
        assert_eq!(self.rest(from, segment).0, 416, "from {from}");
    }
}

#[test]
fn a_range_counts_the_filler() {
    let fillers = Fillers::default();
    for (route, piece) in [(Route::HlsFmp4, 16), (Route::HlsTs, 188)] {
        let mut player = Player::new(&fillers, "anna");
        player.route = route;
        player.path = format!("{piece}");
        let got = player.whole(SEGMENT, 3);
        assert_eq!(got.len(), piece * 3 + SEGMENT.len());
        assert!(got.ends_with(SEGMENT));
        player.continues(&got, SEGMENT);
    }
}

/// AVPlayer refuses an init segment without `ftyp` at its start, or with two.
#[test]
fn the_filler_of_an_init_segment_begins_with_its_ftyp() {
    let fillers = Fillers::default();
    let mut player = Player::new(&fillers, "anna");
    player.route = Route::HlsInit;
    let init = [Kind::FTYP, b"\0\0\0\x08moov"].concat();
    assert_eq!(player.whole(&init, 0), init);
    player.path = "slow".into();
    let got = player.whole(&init, 2);
    assert_eq!(got, [Kind::FTYP, Kind::FREE, b"\0\0\0\x08moov"].concat());
    player.continues(&got, &init);
}

/// AVPlayer can have two requests for one segment under way.
#[test]
fn answers_at_once_have_the_same_bytes() {
    let fillers = Fillers::default();
    let player = Player::new(&fillers, "anna");
    let mut others = Vec::new();
    let (_, got) = player.ask("", SEGMENT, |send| {
        send();
        send();
        // It waits as long as the first, one that comes when the segment is
        // there does not wait, and the first is told once more after both.
        others.push(player.whole(SEGMENT, 2));
        others.push(player.whole(SEGMENT, 0));
        send();
    });
    assert!(got.len() > SEGMENT.len() + 32);
    assert_eq!(others, [got.clone(), got.clone()]);
    player.continues(&got, SEGMENT);
}

/// Nothing but filler came, and the segment is still being converted.
#[test]
fn a_cut_in_the_filler_begins_the_answer_again() {
    for has in [0, 5, 16, 32] {
        let fillers = Fillers::default();
        let player = Player::new(&fillers, "anna");
        player.ask("", SEGMENT, |send| {
            send();
            send();
            let range = format!("bytes={has}-");
            let (status, got) = player.ask(&range, SEGMENT, |send| send());
            assert_eq!((status, got.len()), (200, 32 + SEGMENT.len()));
            player.continues(&got, SEGMENT);
        });
    }
}

#[test]
fn a_range_does_not_continue_other_bytes() {
    let fillers = Fillers::default();
    let player = Player::new(&fillers, "anna");
    let got = player.whole(SEGMENT, 2);
    // Converted again, with the same result.
    player.continues(&got, SEGMENT);
    player.refuses(33, OTHER);
    // Whoever has only filler may go on with any segment.
    let (status, rest) = player.rest(32, OTHER);
    assert_eq!((status, rest.as_slice()), (206, OTHER));
    // Now one player can have the first bytes and one the others.
    player.refuses(33, SEGMENT);
    player.refuses(33, OTHER);
    assert!(player.whole(OTHER, 0).ends_with(OTHER));
}

#[test]
fn a_range_does_not_continue_an_answer_with_other_filler() {
    let fillers = Fillers::default();
    let player = Player::new(&fillers, "anna");
    player.whole(SEGMENT, 2);
    // It was evicted, and takes longer now. The bytes are the same.
    let again = player.whole(SEGMENT, 5);
    assert_eq!(again.len(), 5 * 16 + SEGMENT.len());
    player.refuses(5 * 16 + 1, SEGMENT);
    assert_eq!(player.whole(SEGMENT, 0), again);
}

/// Some players and proxies ask for `bytes=0-`, or load a file in parts.
#[test]
fn without_filler_a_range_is_over_the_segment() {
    let fillers = Fillers::default();
    for viewer in ["", "anna"] {
        let player = Player::new(&fillers, viewer);
        player.continues(SEGMENT, SEGMENT);
        assert_eq!(player.whole(SEGMENT, 0), SEGMENT);
        player.continues(SEGMENT, SEGMENT);
        let part = |range| player.ask(range, SEGMENT, |_| {});
        assert_eq!(part("bytes=0-3"), (206, SEGMENT[..4].to_vec()));
        assert_eq!(part("bytes=4-7"), (206, SEGMENT[4..8].to_vec()));
        assert_eq!(part("bytes=-4"), (206, b"ment".to_vec()));
        assert_eq!(part("bytes=99-").0, 416);
    }
}

/// A part has a length, so its answer cannot begin before that is known.
#[test]
fn only_an_open_range_begins_early() {
    let fillers = Fillers::default();
    let player = Player::new(&fillers, "anna");
    let part = player.ask("bytes=0-3", SEGMENT, |send| send());
    assert_eq!(part, (206, SEGMENT[..4].to_vec()));
    let (status, got) = player.ask("bytes=0-", SEGMENT, |send| send());
    assert_eq!((status, got.len()), (200, 16 + SEGMENT.len()));
}

#[test]
fn the_filler_is_forgotten_with_the_session() {
    let fillers = Fillers::default();
    let (anna, ben) = (Player::new(&fillers, "anna"), Player::new(&fillers, "ben"));
    let got = anna.whole(SEGMENT, 2);
    ben.continues(SEGMENT, SEGMENT);
    anna.continues(&got, SEGMENT);
    fillers.release("anna");
    assert_eq!(fillers.0.lock().unwrap().len(), 1);
    anna.continues(SEGMENT, SEGMENT);
}

#[test]
fn the_memory_stays_small() {
    let fillers = Fillers::default();
    let mut player = Player::new(&fillers, "anna");
    let got = player.whole(SEGMENT, 1);
    for index in 0..SEGMENTS {
        player.path = format!("later-{index}");
        player.whole(SEGMENT, 0);
    }
    let segments = |viewer: &str| {
        let mut sessions = fillers.0.lock().unwrap();
        sessions.touch(&viewer.to_string()).unwrap().segments.len()
    };
    assert_eq!(segments("anna"), SEGMENTS);
    // Forgotten: nobody can tell any more what the player has.
    player.path = "seg-1.m4s".into();
    player.refuses(got.len() - 1, SEGMENT);
    for index in 0..SESSIONS {
        Player::new(&fillers, &format!("viewer {index}")).whole(SEGMENT, 0);
    }
    assert_eq!(fillers.0.lock().unwrap().len(), SESSIONS);
}
