//! Whose turn it is to read for a save. Phones ask for many parts at once and
//! give up on a part that is refused, so a request waits here until it may
//! read. Playback never waits, and while it reads, saves read one at a time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

/// How many reads of all saves run at once.
pub const READS: usize = 4;

/// How many of them run while a player's request is being served. One and not
/// none: somebody nearly always watches on a busy server.
pub const READS_BESIDE_PLAYBACK: usize = 1;

/// A read that waited this long goes before the older saves, because phones
/// drop a connection that stays silent.
pub const LONG_WAIT: Duration = Duration::from_secs(30);

/// How long after its last request a save that streams from a download source
/// still counts as under way.
pub const STILL_OPEN: Duration = Duration::from_secs(30);

/// Hands out the turns.
pub struct Turns {
    reads: usize,
    beside_playback: usize,
    state: Mutex<State>,
}

impl Default for Turns {
    fn default() -> Turns {
        Turns::new(READS, READS_BESIDE_PLAYBACK)
    }
}

#[derive(Default)]
struct State {
    reading: usize,
    playing: usize,
    asked: u64,
    waiting: Vec<Waiting>,
}

struct Waiting {
    /// When the save was made (Unix ms): the oldest save goes first.
    save_made: i64,
    asked: u64,
    since: Instant,
    turn: oneshot::Sender<Turn>,
}

impl State {
    /// The next one to read, when there is room.
    fn next(&mut self, room: usize) -> Option<Waiting> {
        if self.reading >= room {
            return None;
        }
        let now = Instant::now();
        let first = self.waiting.iter().enumerate().min_by_key(|(_, w)| {
            let long = now.duration_since(w.since) >= LONG_WAIT;
            (!long, if long { 0 } else { w.save_made }, w.asked)
        });
        let at = first.map(|(at, _)| at)?;
        self.reading += 1;
        Some(self.waiting.swap_remove(at))
    }
}

/// The right to read for a save, until it is dropped.
pub struct Turn(Arc<Turns>);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.state().reading -= 1;
        self.0.hand_out();
    }
}

/// A player's read under way, until it is dropped.
pub struct Playing(Arc<Turns>);

impl Drop for Playing {
    fn drop(&mut self) {
        self.0.state().playing -= 1;
        self.0.hand_out();
    }
}

impl Turns {
    /// Turns for `reads` reads at once, and `beside_playback` while a player
    /// reads.
    pub fn new(reads: usize, beside_playback: usize) -> Turns {
        Turns {
            reads,
            beside_playback,
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for a turn to read for the save made at `save_made`.
    pub async fn wait(self: &Arc<Self>, save_made: i64) -> Turn {
        let (turn, mine) = oneshot::channel();
        {
            let mut state = self.state();
            state.asked += 1;
            let asked = state.asked;
            state.waiting.push(Waiting {
                save_made,
                asked,
                since: Instant::now(),
                turn,
            });
        }
        self.hand_out();
        match mine.await {
            Ok(turn) => turn,
            // Cannot happen: a sender leaves the list only with a turn.
            Err(_) => std::future::pending().await,
        }
    }

    /// Notes that a player reads now.
    pub fn playing(self: &Arc<Self>) -> Playing {
        self.state().playing += 1;
        Playing(Arc::clone(self))
    }

    fn hand_out(self: &Arc<Self>) {
        loop {
            // The lock is released before a turn is sent: a turn that nobody
            // waits for any more comes back here through its drop.
            let next = {
                let mut state = self.state();
                let room = match state.playing {
                    0 => self.reads,
                    _ => self.beside_playback,
                };
                state.next(room)
            };
            let Some(next) = next else { return };
            drop(next.turn.send(Turn(Arc::clone(self))));
        }
    }
}

/// The saves that stream from a download source and are under way. One of them
/// starts at a time: a second would read as much again from the same account.
#[derive(Default)]
pub struct Starts(Mutex<HashMap<String, Open>>);

struct Open {
    requests: usize,
    last: Instant,
}

/// A request of a save under way, until it is dropped.
pub struct Underway {
    starts: Arc<Starts>,
    id: String,
}

impl Drop for Underway {
    fn drop(&mut self) {
        if let Some(open) = self.starts.open().get_mut(&self.id) {
            open.requests -= 1;
            open.last = Instant::now();
        }
    }
}

impl Starts {
    fn open(&self) -> MutexGuard<'_, HashMap<String, Open>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a request of the save `id`. `None`: it would start (`starts`)
    /// beside another save. A request in the middle of a copy always goes on,
    /// because a phone ends a download when one part is refused.
    pub fn enter(self: &Arc<Self>, id: &str, starts: bool) -> Option<Underway> {
        let now = Instant::now();
        let mut open = self.open();
        open.retain(|_, open| open.requests > 0 || now.duration_since(open.last) < STILL_OPEN);
        if starts && !open.is_empty() && !open.contains_key(id) {
            return None;
        }
        let entry = open.entry(id.to_string()).or_insert(Open {
            requests: 0,
            last: now,
        });
        entry.requests += 1;
        Some(Underway {
            starts: Arc::clone(self),
            id: id.to_string(),
        })
    }

    /// Forgets the save `id`, which was removed: another one may start.
    pub fn forget(&self, id: &str) {
        self.open().remove(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll, Waker};

    type Waits = Pin<Box<dyn Future<Output = Turn>>>;

    /// Asks for a turn and joins the queue.
    fn ask(turns: &Arc<Turns>, save_made: i64) -> Waits {
        let turns = Arc::clone(turns);
        let mut waits: Waits = Box::pin(async move { turns.wait(save_made).await });
        if let Some(turn) = poll(&mut waits) {
            // It is free: put it back as a future that is ready.
            return Box::pin(std::future::ready(turn));
        }
        waits
    }

    fn poll(waits: &mut Waits) -> Option<Turn> {
        match waits.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(turn) => Some(turn),
            Poll::Pending => None,
        }
    }

    #[test]
    fn four_read_at_once_and_the_oldest_save_goes_next() {
        let turns = Arc::new(Turns::default());
        let mut held: Vec<Turn> = (0..READS)
            .map(|_| poll(&mut ask(&turns, 5)).expect("a free turn"))
            .collect();
        let mut newer = ask(&turns, 9);
        let mut older = ask(&turns, 1);
        assert!(poll(&mut newer).is_none() && poll(&mut older).is_none());

        held.pop();
        let turn = poll(&mut older).expect("the oldest save is next");
        assert!(poll(&mut newer).is_none());
        drop(turn);
        assert!(poll(&mut newer).is_some());
    }

    #[test]
    fn a_request_that_went_away_leaves_its_turn_to_the_next() {
        let turns = Arc::new(Turns::default());
        let held: Vec<Turn> = (0..READS)
            .map(|_| poll(&mut ask(&turns, 5)).expect("a free turn"))
            .collect();
        let gone = ask(&turns, 1);
        let mut next = ask(&turns, 2);
        drop(gone);
        drop(held);
        assert!(poll(&mut next).is_some());
        assert_eq!(turns.state().reading, 0);
    }

    #[test]
    fn beside_playback_one_save_reads_at_a_time() {
        let turns = Arc::new(Turns::default());
        let playing = turns.playing();
        let first = poll(&mut ask(&turns, 1)).expect("saves go on beside playback");
        let mut second = ask(&turns, 1);
        assert!(poll(&mut second).is_none());
        drop(playing);
        let second = poll(&mut second).expect("playback is over");
        drop((first, second));
        assert_eq!(turns.state().playing, 0);
    }

    #[test]
    fn a_long_wait_goes_before_an_older_save() {
        let mut state = State::default();
        let waiting = |save_made, asked, since| Waiting {
            save_made,
            asked,
            since,
            turn: oneshot::channel().0,
        };
        let now = Instant::now();
        let Some(long_ago) = now.checked_sub(LONG_WAIT) else {
            return; // The computer just started.
        };
        state.waiting = vec![waiting(1, 2, now), waiting(9, 1, long_ago)];
        assert_eq!(state.next(READS).expect("next").save_made, 9);
    }

    #[test]
    fn one_save_from_a_download_source_starts_at_a_time() {
        let starts = Arc::new(Starts::default());
        let first = starts.enter("a", true).expect("nothing is under way");
        assert!(starts.enter("b", true).is_none(), "a second one started");
        assert!(starts.enter("a", true).is_some(), "the same one again");
        assert!(starts.enter("b", false).is_some(), "a part was refused");
        drop(first);
        assert!(starts.enter("c", true).is_none(), "between two parts");

        let long_ago = Instant::now().checked_sub(STILL_OPEN);
        let Some(long_ago) = long_ago else { return };
        for open in starts.open().values_mut() {
            open.last = long_ago;
        }
        assert!(starts.enter("c", true).is_some(), "the others are over");
    }

    #[test]
    fn turns_for_one_read_hand_out_one() {
        let turns = Arc::new(Turns::new(1, 1));
        let first = poll(&mut ask(&turns, 1)).expect("a free turn");
        let mut second = ask(&turns, 1);
        assert!(poll(&mut second).is_none());
        drop(first);
        assert!(poll(&mut second).is_some());
    }
}
