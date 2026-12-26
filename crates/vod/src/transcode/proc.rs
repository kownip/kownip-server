//! Starts one ffmpeg process and controls it: stop with a grace
//! period, pause and resume, and the tail of its stderr. The session manager
//! sees only the Starter and Process interfaces, so its tests can substitute a
//! fake process.
//!
//! Why a process group: ffmpeg can run helpers of its own, and a signal sent to
//! the leader alone would leave them running after vod has stopped the job. On
//! Unix every signal goes to the group. Windows has no equivalent here, so Stop
//! there kills the leader only.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use rustix::io::ioctl_fionbio;
use rustix::process::{kill_process_group, Pid, Signal};

use crate::context::{Context, DoneWatch};
use crate::error::{Error, Result};

/// `ErrPauseUnsupported` is returned by Pause and Resume where SIGSTOP and
/// SIGCONT do not exist. The session manager reads it as "stop the run instead".
pub static ERR_PAUSE_UNSUPPORTED: std::sync::LazyLock<Error> =
    std::sync::LazyLock::new(|| Error::new("proc: pause not supported on this platform"));

/// `os.ErrProcessDone`.
pub static ERR_PROCESS_DONE: std::sync::LazyLock<Error> =
    std::sync::LazyLock::new(|| Error::new("os: process already finished"));

/// Starter launches a process. The interface exists so that the session manager
/// can be tested without ffmpeg.
pub trait Starter: Send + Sync {
    /// Cancelling `ctx` kills the process group. A deadline on `ctx` does not:
    /// see `Context::on_done`.
    fn start(&self, ctx: &Context, argv: &[String], dir: &str) -> Result<Arc<dyn Process>>;
}

/// Process is one running child. Wait may be called from several threads.
pub trait Process: Send + Sync {
    /// Wait returns once the process has exited. Later calls return the same error.
    fn wait(&self) -> Option<Error>;
    /// Stop sends SIGTERM to the process group and SIGKILL after grace if the
    /// process is still running. It returns once the process has been reaped.
    fn stop(&self, grace: Duration) -> Result<()>;
    fn pause(&self) -> Result<()>;
    fn resume(&self) -> Result<()>;
    /// StderrTail returns the last 8 KiB of stderr.
    fn stderr_tail(&self) -> String;
    fn pid(&self) -> i32;
}

pub const TAIL_SIZE: usize = 8 << 10;

/// waitDelay bounds how long Wait keeps copying stderr after the leader exits.
/// A grandchild that outlives the leader and still holds the pipe would
/// otherwise keep Wait, and therefore Stop, blocked.
pub const WAIT_DELAY: Duration = Duration::from_secs(2);

/// ExecStarter returns the Starter that runs real processes.
pub fn exec_starter() -> Arc<dyn Starter> {
    Arc::new(ExecStarter)
}

pub struct ExecStarter;

/// How the process ended.
#[derive(Clone, Debug)]
pub struct ExitError {
    signal: Option<i32>,
}

impl ExitError {
    #[cfg(test)]
    pub(crate) fn exited() -> ExitError {
        ExitError { signal: None }
    }
    #[cfg(test)]
    pub(crate) fn killed_by(signal: i32) -> ExitError {
        ExitError {
            signal: Some(signal),
        }
    }

    pub fn signaled(&self) -> Option<i32> {
        self.signal
    }

    fn signal_name(sig: i32) -> String {
        match sig {
            1 => "hangup".to_string(),
            2 => "interrupt".to_string(),
            3 => "quit".to_string(),
            6 => "aborted".to_string(),
            9 => "killed".to_string(),
            13 => "broken pipe".to_string(),
            14 => "alarm clock".to_string(),
            15 => "terminated".to_string(),
            17 => "child exited".to_string(),
            18 => "continued".to_string(),
            19 => "stopped".to_string(),
            20 => "stopped (tty input)".to_string(),
            21 => "stopped (tty output)".to_string(),
            _ => format!("signal {}", sig),
        }
    }
}

fn status_error(status: ExitStatus) -> Option<Error> {
    use std::os::unix::process::ExitStatusExt;
    if let Some(code) = status.code() {
        if code == 0 {
            return None;
        }
        return Some(Error::value(
            format!("exit status {}", code),
            ExitError { signal: None },
        ));
    }
    let sig = status.signal().unwrap_or(0);
    Some(Error::value(
        format!("signal: {}", ExitError::signal_name(sig)),
        ExitError { signal: Some(sig) },
    ))
}

impl Starter for ExecStarter {
    fn start(&self, ctx: &Context, argv: &[String], dir: &str) -> Result<Arc<dyn Process>> {
        start_inner(ctx, argv, dir).map(|inner| Arc::new(RealProcess { inner }) as Arc<dyn Process>)
    }
}

fn start_inner(ctx: &Context, argv: &[String], dir: &str) -> Result<Arc<Inner>> {
    if argv.is_empty() {
        return Err(Error::new("proc: empty argv"));
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if !dir.is_empty() {
        cmd.current_dir(dir);
    }
    // ffmpeg also gets -nostdin, so it never waits on a read that cannot be
    // answered.
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::piped());
    // configure(cmd): every signal goes to the process group.
    cmd.process_group(0);
    #[cfg(target_os = "linux")]
    process_guard::CommandExt::parent_death_signal(&mut cmd, process_guard::Signal::SIGKILL);

    let (started_tx, started_rx) = mpsc::sync_channel(1);
    let program = argv[0].clone();
    std::thread::Builder::new()
        .name("vod-transcode-supervisor".into())
        .spawn(move || supervise_child(cmd, program, started_tx))
        .map_err(|e| Error::new(format!("proc: start {} supervisor: {}", argv[0], e)))?;
    // PDEATHSIG is tied to this supervisor thread on Linux, so it must
    // remain alive until the child has been waited on.
    let inner = started_rx
        .recv()
        .map_err(|_| Error::new("proc: supervisor exited before child startup"))??;

    // exec.CommandContext's watcher: cancellation kills the group at once;
    // there is no grace on this path.
    watch_cancel(ctx, &inner);

    Ok(inner)
}

fn supervise_child(
    mut cmd: Command,
    program: String,
    started: mpsc::SyncSender<Result<Arc<Inner>>>,
) {
    let start_error = |e: std::io::Error| Error::new(format!("proc: start {}: {}", program, e));
    // The pipe that tells the stderr reader that the leader has exited.
    let (wake_r, mut wake_w) = match std::io::pipe() {
        Ok(pipe) => pipe,
        Err(err) => {
            let _ = started.send(Err(start_error(err)));
            return;
        }
    };
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            let _ = started.send(Err(start_error(err)));
            return;
        }
    };
    let pid = child.id() as i32;
    let stderr = child.stderr.take();
    let inner = Arc::new(Inner {
        pid,
        tail: Mutex::new(Vec::new()),
        done: Mutex::new(false),
        err: Mutex::new(None),
        cv: Condvar::new(),
        paused: Mutex::new(false),
        exited: AtomicBool::new(false),
        cancel_watch: Mutex::new(None),
        #[cfg(test)]
        reader_turns: std::sync::atomic::AtomicUsize::new(0),
    });

    let reader_done = Arc::new((Mutex::new(stderr.is_none()), Condvar::new()));
    if let Some(stderr) = stderr {
        let inner_reader = inner.clone();
        let reader_done_thread = reader_done.clone();
        std::thread::spawn(move || {
            read_stderr(stderr, wake_r, &inner_reader);
            let (done, cv) = &*reader_done_thread;
            *done.lock().unwrap() = true;
            cv.notify_all();
        });
    }

    if started.send(Ok(inner.clone())).is_err() {
        let _ = force_kill(pid);
        let _ = child.wait();
        return;
    }

    let err = match child.wait() {
        Ok(status) => status_error(status),
        Err(err) => Some(Error::new(format!("proc: wait {}: {}", pid, err))),
    };
    *inner.err.lock().unwrap() = err;
    inner.exited.store(true, Ordering::SeqCst);
    drop(inner.cancel_watch.lock().unwrap().take());
    // cmd.WaitDelay: the reader keeps copying stderr for at most waitDelay
    // after the leader exits. It owns that deadline; the longer timeout here is
    // only a backstop. The write fails when the reader has already seen the end
    // of stderr and is gone, and then there is nobody to wake.
    let _ = wake_w.write_all(&[0]);
    {
        let (reader_done, cv) = &*reader_done;
        let _ = cv
            .wait_timeout_while(
                reader_done.lock().unwrap(),
                WAIT_DELAY + Duration::from_millis(100),
                |done| !*done,
            )
            .unwrap();
    }
    let mut done = inner.done.lock().unwrap();
    *done = true;
    inner.cv.notify_all();
}

fn watch_cancel(ctx: &Context, inner: &Arc<Inner>) {
    let weak = Arc::downgrade(inner);
    let watch = ctx.on_done(move || {
        if let Some(inner) = weak.upgrade() {
            cancel_kill(&inner);
        }
    });
    // The supervisor sets `exited` and then empties this slot, so a process
    // that is already gone must not get a registration that nobody removes.
    let mut slot = inner.cancel_watch.lock().unwrap();
    if !inner.exited.load(Ordering::SeqCst) {
        *slot = Some(watch);
    }
}

fn cancel_kill(inner: &Arc<Inner>) {
    if inner.exited.load(Ordering::SeqCst) {
        return;
    }
    let _ = force_kill(inner.pid);
}

struct Inner {
    pid: i32,
    tail: Mutex<Vec<u8>>,
    done: Mutex<bool>,
    err: Mutex<Option<Error>>,
    cv: Condvar,
    paused: Mutex<bool>,
    exited: AtomicBool,
    /// The registration on the caller's context, while the process runs.
    cancel_watch: Mutex<Option<DoneWatch>>,
    /// How often the stderr reader woke up.
    #[cfg(test)]
    reader_turns: std::sync::atomic::AtomicUsize,
}

struct RealProcess {
    inner: Arc<Inner>,
}

impl Process for RealProcess {
    fn wait(&self) -> Option<Error> {
        let mut done = self.inner.done.lock().unwrap();
        while !*done {
            done = self.inner.cv.wait(done).unwrap();
        }
        self.inner.err.lock().unwrap().clone()
    }

    fn stop(&self, grace: Duration) -> Result<()> {
        if self.inner.exited.load(Ordering::SeqCst) {
            // Nothing to stop. Once the leader is reaped its pid, and so its
            // group id, may be reused, so no signal is sent.
            return Ok(());
        }
        {
            let mut paused = self.inner.paused.lock().unwrap();
            if *paused {
                // A stopped process cannot run its SIGTERM handler, so wake it
                // first.
                if let Err(err) = resume_group(self.inner.pid) {
                    if !err.is(&ERR_PROCESS_DONE) {
                        drop(paused);
                        return Err(Error::wrap(
                            format!("proc: resume pid {} before stop: {}", self.inner.pid, err),
                            &err,
                        ));
                    }
                }
                *paused = false;
            }
        }
        if let Err(err) = terminate(self.inner.pid) {
            if !err.is(&ERR_PROCESS_DONE) {
                return Err(Error::wrap(
                    format!("proc: terminate pid {}: {}", self.inner.pid, err),
                    &err,
                ));
            }
        }

        if self.wait_timeout(grace) {
            return Ok(());
        }
        // SIGKILL works on a stopped process too, so no SIGCONT is needed here.
        if let Err(err) = force_kill(self.inner.pid) {
            if !err.is(&ERR_PROCESS_DONE) {
                return Err(Error::wrap(
                    format!("proc: kill pid {}: {}", self.inner.pid, err),
                    &err,
                ));
            }
        }
        self.wait_done();
        Ok(())
    }

    fn pause(&self) -> Result<()> {
        let mut paused = self.inner.paused.lock().unwrap();
        if *paused || self.inner.exited.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Err(err) = pause_group(self.inner.pid) {
            if err.is(&ERR_PROCESS_DONE) {
                return Ok(());
            }
            return Err(Error::wrap(
                format!("proc: pause pid {}: {}", self.inner.pid, err),
                &err,
            ));
        }
        *paused = true;
        Ok(())
    }

    fn resume(&self) -> Result<()> {
        let mut paused = self.inner.paused.lock().unwrap();
        if !*paused {
            return Ok(());
        }
        if let Err(err) = resume_group(self.inner.pid) {
            if err.is(&ERR_PROCESS_DONE) {
                *paused = false;
                return Ok(());
            }
            return Err(Error::wrap(
                format!("proc: resume pid {}: {}", self.inner.pid, err),
                &err,
            ));
        }
        *paused = false;
        Ok(())
    }

    fn stderr_tail(&self) -> String {
        let buf = self.inner.tail.lock().unwrap();
        let start = buf.len().saturating_sub(TAIL_SIZE);
        String::from_utf8_lossy(&buf[start..]).into_owned()
    }

    fn pid(&self) -> i32 {
        self.inner.pid
    }
}

impl RealProcess {
    /// Wait up to `d` for the process to be reaped; reports whether it was.
    fn wait_timeout(&self, d: Duration) -> bool {
        let done = self.inner.done.lock().unwrap();
        let (done, _) = self
            .inner
            .cv
            .wait_timeout_while(done, d, |done| !*done)
            .unwrap();
        *done
    }

    fn wait_done(&self) {
        let mut done = self.inner.done.lock().unwrap();
        while !*done {
            done = self.inner.cv.wait(done).unwrap();
        }
    }
}

/// Reads the child's stderr into the bounded tail until the end of the pipe. A
/// grandchild can hold the write end after the leader has exited, so the reader
/// gives up waitDelay after `wake` reports the exit, which mirrors cmd.WaitDelay
/// closing the parent's pipe. Both pipes are closed when this returns.
fn read_stderr(
    mut stderr: std::process::ChildStderr,
    wake: std::io::PipeReader,
    inner: &Arc<Inner>,
) {
    let _ = ioctl_fionbio(&stderr, true);
    let mut buf = [0u8; 8192];
    let mut give_up: Option<Instant> = None;
    loop {
        #[cfg(test)]
        inner.reader_turns.fetch_add(1, Ordering::SeqCst);
        let ready = match give_up {
            None => {
                let mut fds = [
                    PollFd::new(&stderr, PollFlags::IN),
                    PollFd::new(&wake, PollFlags::IN),
                ];
                let polled = poll(&mut fds, None);
                let woken = !fds[1].revents().is_empty();
                let readable = !fds[0].revents().is_empty();
                if polled.is_ok() && woken {
                    give_up = Some(Instant::now() + WAIT_DELAY);
                }
                polled.map(|_| readable)
            }
            Some(at) => {
                let left = at.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                let timeout = Timespec {
                    tv_sec: left.as_secs() as _,
                    tv_nsec: left.subsec_nanos() as _,
                };
                let mut fds = [PollFd::new(&stderr, PollFlags::IN)];
                poll(&mut fds, Some(&timeout)).map(|n| n > 0)
            }
        };
        match ready {
            Ok(true) => {}
            Ok(false) | Err(rustix::io::Errno::INTR) => continue,
            Err(_) => break,
        }
        // One read per turn: a grandchild that never stops writing must not
        // keep the loop away from the exit notice and the deadline.
        match stderr.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut tail = inner.tail.lock().unwrap();
                tail.extend_from_slice(&buf[..n]);
                // tailWriter trims only once the buffer is twice its size, so
                // a chatty encoder does not copy on every write.
                if tail.len() > 2 * TAIL_SIZE {
                    let start = tail.len() - TAIL_SIZE;
                    let keep = tail[start..].to_vec();
                    *tail = keep;
                }
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) => {}
            Err(_) => break,
        }
    }
}

// ---------------------------------------------------------------------------
// Unix signal helpers.

fn signal_error(pid: i32, sig: Signal, err: rustix::io::Errno) -> Error {
    if err == rustix::io::Errno::SRCH {
        return ERR_PROCESS_DONE.clone();
    }
    Error::new(format!(
        "signal group {} with {}: {}",
        pid,
        signal_label(sig),
        err
    ))
}

fn signal_label(sig: Signal) -> &'static str {
    match sig {
        Signal::TERM => "terminated",
        Signal::KILL => "killed",
        Signal::STOP => "stopped",
        Signal::CONT => "continued",
        _ => "unknown signal",
    }
}

fn signal_group(pid: i32, sig: Signal) -> Result<()> {
    match Pid::from_raw(pid) {
        Some(pid) => match kill_process_group(pid, sig) {
            Ok(()) => Ok(()),
            Err(err) => Err(signal_error(pid.as_raw_nonzero().get(), sig, err)),
        },
        None => Err(ERR_PROCESS_DONE.clone()),
    }
}

fn terminate(pid: i32) -> Result<()> {
    signal_group(pid, Signal::TERM)
}
pub(super) fn force_kill(pid: i32) -> Result<()> {
    signal_group(pid, Signal::KILL)
}
fn pause_group(pid: i32) -> Result<()> {
    signal_group(pid, Signal::STOP)
}
fn resume_group(pid: i32) -> Result<()> {
    signal_group(pid, Signal::CONT)
}

#[cfg(test)]
mod tests {
    /// Whether Pause and Resume work on this platform.
    const CAN_PAUSE: bool = cfg!(unix);
    use super::*;

    /// Only ends a test that hangs. No result may depend on its value.
    const SAFETY_NET: Duration = Duration::from_secs(120);

    fn helper_argv(mode: &str, args: &[&str]) -> Vec<String> {
        // A shell script plays ffmpeg: exit code, flood, ignore or handle
        // SIGTERM, spawn a grandchild.
        let script = match mode {
            "exit" => format!("echo 'fake ffmpeg: exiting' >&2; exit {}", args[0]),
            "flood" => "head -c 20000 /dev/zero | tr '\\0' x >&2; printf 'END\\n' >&2".to_string(),
            "ignore-term" => "trap '' TERM; echo ready >&2; while :; do sleep 1; done".to_string(),
            "handle-term" => "trap 'echo handled SIGTERM >&2; exit 0' TERM; echo ready >&2; \
                 while :; do sleep 1; done"
                .to_string(),
            "grandchild" => "sleep 1000 & echo $! > \"$1\"; while :; do sleep 1; done".to_string(),
            "sleep" => "while :; do sleep 1; done".to_string(),
            "silent" => "sleep 1".to_string(),
            // The leader exits at once. The grandchild keeps writing to stderr
            // and reports when that fails, which is when the reader closed it.
            "orphan-writer" => "(trap '' PIPE; i=0; while [ $i -lt 400 ]; do \
                 echo orphan >&2 || { echo closed > \"$1\"; exit; }; i=$((i+1)); sleep 0.05; \
                 done) & echo leader >&2; exit 0"
                .to_string(),
            // The leader exits when the test creates the file "$2".
            "orphan-silent" => "sleep 1000 & echo $! > \"$1\"; echo leader >&2; \
                 until [ -e \"$2\" ]; do sleep 0.05; done; exit 0"
                .to_string(),
            _ => panic!("unknown helper mode {}", mode),
        };
        let mut argv = vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            script,
            "sh".to_string(),
        ];
        for a in args {
            argv.push((*a).to_string());
        }
        argv
    }

    fn start_helper(mode: &str, args: &[&str]) -> Arc<dyn Process> {
        start_argv(&helper_argv(mode, args))
    }

    fn start_argv(argv: &[String]) -> Arc<dyn Process> {
        let tmp = tempfile::tempdir().unwrap();
        let p = exec_starter()
            .start(&Context::background(), argv, tmp.path().to_str().unwrap())
            .unwrap();
        // The shell has already started with this cwd; the directory can go.
        drop(tmp);
        p
    }

    fn start_inner_argv(argv: &[String]) -> Arc<Inner> {
        let tmp = tempfile::tempdir().unwrap();
        let inner =
            start_inner(&Context::background(), argv, tmp.path().to_str().unwrap()).unwrap();
        drop(tmp);
        inner
    }

    fn wait_within(p: &Arc<dyn Process>) -> Option<Error> {
        let (tx, rx) = std::sync::mpsc::channel();
        let p2 = p.clone();
        std::thread::spawn(move || {
            let _ = tx.send(p2.wait());
        });
        match rx.recv_timeout(SAFETY_NET) {
            Ok(e) => e,
            Err(_) => panic!("process {} still running after {:?}", p.pid(), SAFETY_NET),
        }
    }

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let deadline = Instant::now() + SAFETY_NET;
        while !ok() {
            if Instant::now() > deadline {
                panic!("timed out after {:?} waiting for {}", SAFETY_NET, what);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The signal that ended the process.
    fn end_signal(p: &Arc<dyn Process>) -> Option<i32> {
        wait_within(p)?.downcast_ref::<ExitError>()?.signaled()
    }

    fn read_pid(file: &std::path::Path) -> i32 {
        let mut pid = None;
        wait_for("the pid file", || {
            pid = std::fs::read_to_string(file)
                .ok()
                .filter(|s| s.ends_with('\n'))
                .and_then(|s| s.trim().parse().ok());
            pid.is_some()
        });
        pid.unwrap()
    }

    struct KillOnDrop(i32);

    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = rustix::process::kill_process(Pid::from_raw(self.0).unwrap(), Signal::KILL);
        }
    }

    /// alive reports whether this individual pid still exists. A zombie counts
    /// as alive, so the caller must allow for reaping.
    fn alive(pid: i32) -> bool {
        Pid::from_raw(pid)
            .map(|p| rustix::process::test_kill_process(p).is_ok())
            .unwrap_or(false)
    }

    #[test]
    fn test_pause_resume() {
        // One slot from the shared child pool for the test's whole body.
        let _slot = crate::test_support::child_slot();
        let p = start_helper("sleep", &[]);
        let err = p.pause();
        if CAN_PAUSE {
            err.unwrap();
            p.resume().unwrap();
        } else {
            assert!(err.unwrap_err().is(&ERR_PAUSE_UNSUPPORTED));
        }
        p.stop(Duration::from_secs(1)).unwrap();
    }

    #[test]
    fn test_sync_cancel_watcher_releases_inner_after_exit() {
        let _slot = crate::test_support::child_slot();
        let inner = start_inner_argv(&helper_argv("exit", &["0"]));
        let weak = Arc::downgrade(&inner);
        let process = RealProcess {
            inner: inner.clone(),
        };
        drop(inner);
        assert!(process.wait().is_none());
        drop(process);
        wait_for("sync watcher to release inner", || weak.upgrade().is_none());
    }

    #[tokio::test]
    async fn test_async_cancel_watcher_releases_inner_after_exit() {
        let _slot = crate::test_support::child_slot();
        let inner = start_inner_argv(&helper_argv("exit", &["0"]));
        let weak = Arc::downgrade(&inner);
        let process = RealProcess {
            inner: inner.clone(),
        };
        drop(inner);
        assert!(process.wait().is_none());
        drop(process);
        tokio::time::timeout(SAFETY_NET, async {
            loop {
                if weak.upgrade().is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("async watcher to release inner");
    }

    struct ProcessCleanup(Option<Arc<dyn Process>>);

    impl Drop for ProcessCleanup {
        fn drop(&mut self) {
            if let Some(process) = self.0.take() {
                let _ = process.stop(Duration::ZERO);
                let _ = process.wait();
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_parent_death_kills_child() {
        const HELPER_ENV: &str = "VOD_TEST_PROC_PARENT_DEATH_HELPER";
        if let Some(pid_file) = std::env::var_os(HELPER_ENV) {
            let process = start_argv(&["/bin/sh".into(), "-c".into(), "exec sleep 1000".into()]);
            std::fs::write(pid_file, process.pid().to_string()).expect("write child pid");
            std::thread::sleep(SAFETY_NET);
            let _ = process.stop(Duration::ZERO);
            let _ = process.wait();
            return;
        }

        let _slot = crate::test_support::child_slot();
        let temp = tempfile::tempdir().unwrap();
        let pid_file = temp.path().join("child.pid");
        let parent = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("transcode::proc::tests::test_parent_death_kills_child")
            .arg("--nocapture")
            .env(HELPER_ENV, &pid_file)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn helper test process");
        let mut cleanup = ParentDeathCleanup {
            parent: Some(parent),
            child_pid: None,
        };
        let deadline = Instant::now() + SAFETY_NET;
        let child_pid = loop {
            if let Ok(value) = std::fs::read_to_string(&pid_file) {
                if let Ok(pid) = value.trim().parse::<i32>() {
                    break pid;
                }
            }
            assert!(Instant::now() < deadline, "helper did not write child pid");
            std::thread::sleep(Duration::from_millis(10));
        };
        cleanup.child_pid = Some(child_pid);
        assert!(linux_pid_alive(child_pid), "child did not start");

        cleanup
            .parent
            .as_mut()
            .unwrap()
            .kill()
            .expect("kill helper parent");
        cleanup
            .parent
            .take()
            .unwrap()
            .wait()
            .expect("wait helper parent");
        wait_for("parent-death child exit", || !linux_pid_alive(child_pid));
        cleanup.child_pid = None;
    }

    #[cfg(target_os = "linux")]
    struct ParentDeathCleanup {
        parent: Option<std::process::Child>,
        child_pid: Option<i32>,
    }

    #[cfg(target_os = "linux")]
    impl Drop for ParentDeathCleanup {
        fn drop(&mut self) {
            if let Some(mut parent) = self.parent.take() {
                let _ = parent.kill();
                let _ = parent.wait();
            }
            if let Some(pid) = self.child_pid.take() {
                let _ = force_kill(pid);
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn linux_pid_alive(pid: i32) -> bool {
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{}/stat", pid)) else {
            return false;
        };
        let Some((_, fields)) = stat.rsplit_once(')') else {
            return false;
        };
        fields.split_whitespace().next() != Some("Z")
    }
}
