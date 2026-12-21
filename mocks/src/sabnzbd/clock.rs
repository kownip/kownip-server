//! The mock's clock. Nothing in the mock sleeps or sets a timer: a job's
//! state is worked out from the clock whenever it is read, so a test moves
//! a download on by moving the clock.
//!
//! Tests use [`Clock::manual`]. Paused tokio time is not exact for a test
//! that talks HTTP: tokio moves paused time on by itself to the next timer
//! whenever the runtime waits on a socket or another thread, and hyper,
//! reqwest and a database pool keep such timers (keep-alive, header read,
//! idle connections), so a download would jump ahead between two calls.

use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Where the mock's time comes from.
#[derive(Debug, Clone)]
pub struct Clock(Source);

#[derive(Debug, Clone)]
enum Source {
    /// tokio's clock, from when the clock was made, times `speed` (the
    /// binary).
    Tokio {
        start: tokio::time::Instant,
        speed: f64,
    },
    /// A clock only [`Clock::advance`] moves.
    Manual(Arc<Mutex<Duration>>),
}

impl Clock {
    /// tokio's clock, at real speed.
    pub fn tokio() -> Clock {
        Clock::tokio_with_speed(1.0)
    }

    /// tokio's clock, `speed` times as fast (the binary's `--speed`: 60
    /// makes a one-hour download take a minute). A speed that is not a
    /// positive number counts as 1.
    pub fn tokio_with_speed(speed: f64) -> Clock {
        let speed = if speed.is_finite() && speed > 0.0 {
            speed
        } else {
            1.0
        };
        Clock(Source::Tokio {
            start: tokio::time::Instant::now(),
            speed,
        })
    }

    /// A clock that stands still until [`Clock::advance`] moves it: the
    /// clock for tests.
    pub fn manual() -> Clock {
        Clock(Source::Manual(Arc::default()))
    }

    /// Moves a manual clock on by `by`.
    ///
    /// # Panics
    ///
    /// On a tokio clock: move tokio's time instead.
    pub fn advance(&self, by: Duration) {
        match &self.0 {
            Source::Manual(now) => *now.lock().expect("clock lock") += by,
            Source::Tokio { .. } => panic!("a tokio clock moves with tokio::time::advance"),
        }
    }

    /// The time since the clock was made, in seconds.
    pub(crate) fn now(&self) -> f64 {
        match &self.0 {
            Source::Tokio { start, speed } => start.elapsed().as_secs_f64() * speed,
            Source::Manual(now) => now.lock().expect("clock lock").as_secs_f64(),
        }
    }
}

impl Default for Clock {
    fn default() -> Clock {
        Clock::tokio()
    }
}
