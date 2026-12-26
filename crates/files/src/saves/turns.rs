//! Whose turn it is to read for a save. Phones ask for many parts at once and
//! give up on a part that is refused, so a request waits here until it may
//! read. Playback never waits, and while it reads, saves read one at a time.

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

/// Hands out the turns.
#[derive(Default)]
pub struct Turns(Mutex<State>);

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
    fn next(&mut self) -> Option<Waiting> {
        let room = match self.playing {
            0 => READS,
            _ => READS_BESIDE_PLAYBACK,
        };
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
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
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
            let next = self.state().next();
            let Some(next) = next else { return };
            drop(next.turn.send(Turn(Arc::clone(self))));
        }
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
        assert_eq!(state.next().expect("next").save_made, 9);
    }
}
