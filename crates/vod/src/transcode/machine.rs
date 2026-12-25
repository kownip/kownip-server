//! Who converts video on this machine: the runs of the session manager and the
//! test of the host. They slow each other, so a time says what one of them
//! costs only if it had the machine to itself.
use crate::context::{CancelFunc, Context};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// Its lock is the innermost one: nothing else is taken or called under it.
#[derive(Default)]
pub struct Machine {
    users: Mutex<Users>,
    /// Signals the end of the last run, and the end of a wait for it.
    changed: Condvar,
}

#[derive(Default)]
struct Users {
    /// The runs that exist, paused ones included.
    runs: usize,
    /// The turns that work now: runs that are not paused, and the test.
    working: usize,
    /// How often a turn began to work.
    started: u64,
    /// Ends the test that wants the machine to itself.
    alone: Option<CancelFunc>,
}

/// The use of the machine by one run or by the test, until it is dropped.
pub struct Turn {
    machine: Arc<Machine>,
    run: bool,
    working: bool,
    /// Nobody else worked since the last [`Turn::lap`], as of `seen`.
    alone: bool,
    /// [`Users::started`] when `alone` was last known.
    seen: u64,
}

impl Machine {
    fn users(&self) -> MutexGuard<'_, Users> {
        self.users.lock().unwrap()
    }

    /// A run begins. It ends a test that wants the machine to itself.
    pub fn run(self: &Arc<Self>) -> Turn {
        self.turn(true)
    }

    /// A test begins that works beside runs.
    pub fn test(self: &Arc<Self>) -> Turn {
        self.turn(false)
    }

    fn turn(self: &Arc<Self>, run: bool) -> Turn {
        let mut users = self.users();
        users.started += 1;
        users.working += 1;
        users.runs += usize::from(run);
        let turn = Turn {
            machine: self.clone(),
            run,
            working: true,
            alone: users.working == 1,
            seen: users.started,
        };
        let test = if run { users.alone.take() } else { None };
        drop(users);
        if let Some(test) = test {
            test.cancel();
        }
        turn
    }

    /// Waits until there is no run, not even a paused one: that one goes on
    /// within seconds when its player reads on. The test then has the machine
    /// until a run begins, which ends the returned context. `None` when `ctx`
    /// ended first.
    pub fn when_quiet(self: &Arc<Self>, ctx: &Context) -> Option<(Context, Turn)> {
        let me = self.clone();
        // Registered before the lock is taken: see the invariants in `context`.
        let _watch = ctx.on_done(move || {
            let _users = me.users();
            me.changed.notify_all();
        });
        let mut users = self.users();
        while users.runs > 0 && ctx.err().is_none() {
            users = self.changed.wait(users).unwrap();
        }
        if ctx.err().is_some() {
            return None;
        }
        let (ctx, cancel) = ctx.with_cancel();
        users.alone = Some(cancel);
        // A run that begins before the turn does ends `ctx` all the same.
        drop(users);
        Some((ctx, self.test()))
    }
}

impl Turn {
    /// Whether nobody else worked since the last lap, not even for a part of
    /// it. Begins the next one.
    pub fn lap(&mut self) -> bool {
        let users = self.machine.users();
        let alone = self.alone && !self.joined(&users);
        self.alone = users.working == usize::from(self.working);
        self.seen = users.started;
        alone
    }

    /// Whether somebody began to work while this turn did.
    fn joined(&self, users: &Users) -> bool {
        self.working && users.started != self.seen
    }

    pub fn pause(&mut self) {
        let mut users = self.machine.users();
        self.alone = self.alone && !self.joined(&users);
        users.working -= usize::from(self.working);
        self.working = false;
    }

    pub fn resume(&mut self) {
        let mut users = self.machine.users();
        if self.working {
            return;
        }
        users.started += 1;
        users.working += 1;
        self.working = true;
        self.alone = self.alone && users.working == 1;
        self.seen = users.started;
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut users = self.machine.users();
        users.working -= usize::from(self.working);
        users.runs -= usize::from(self.run);
        if users.runs == 0 {
            self.machine.changed.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_lap_is_alone_only_from_its_start_to_its_end() {
        let machine = Arc::new(Machine::default());
        let mut one = machine.run();
        assert!(one.lap());
        let mut two = machine.run();
        assert!(!two.lap(), "one worked");
        two.pause();
        assert!(!one.lap(), "two worked for a part of it");
        assert!(one.lap(), "two is paused");
        two.resume();
        drop(two);
        assert!(!one.lap(), "two came and went");
        let test = machine.test();
        assert!(!one.lap(), "the test works");
        drop(test);
        assert!(!one.lap());
        assert!(one.lap());
        // A pause forgets nothing.
        drop(machine.run());
        one.pause();
        one.resume();
        assert!(!one.lap());
        one.pause();
        drop(machine.run());
        one.resume();
        assert!(one.lap(), "the other one came and went in the pause");
    }

    /// Waits on another thread; what it got comes through the channel.
    fn waiting(machine: &Arc<Machine>, ctx: &Context) -> mpsc::Receiver<Option<(Context, Turn)>> {
        let (tx, rx) = mpsc::channel();
        let (machine, ctx) = (machine.clone(), ctx.clone());
        std::thread::spawn(move || tx.send(machine.when_quiet(&ctx)));
        rx
    }

    const SOON: Duration = Duration::from_secs(5);

    #[test]
    fn the_quiet_test_waits_for_paused_runs_and_ends_when_a_run_begins() {
        let machine = Arc::new(Machine::default());
        let ctx = Context::background();
        let mut run = machine.run();
        run.pause();
        let got = waiting(&machine, &ctx);
        assert!(got.recv_timeout(Duration::from_millis(50)).is_err());
        drop(run);
        let (test, mut turn) = got.recv_timeout(SOON).unwrap().expect("a quiet machine");
        assert!(turn.lap() && test.err().is_none());
        drop(machine.run());
        assert!(test.err().is_some() && ctx.err().is_none());
        assert!(!turn.lap());
    }

    #[test]
    fn the_wait_for_a_quiet_machine_ends_with_its_context() {
        let machine = Arc::new(Machine::default());
        let _run = machine.run();
        let (ctx, cancel) = Context::background().with_cancel();
        let got = waiting(&machine, &ctx);
        assert!(got.recv_timeout(Duration::from_millis(50)).is_err());
        cancel.cancel();
        assert!(got.recv_timeout(SOON).unwrap().is_none());
    }
}
