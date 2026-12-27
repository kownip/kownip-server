//! Go-derived tests for the session manager. The fakes mirror
//! internal/transcode/session/fake_test.go: a virtual clock, an in-memory
//! loopback, a starter whose processes the test drives, and an init store.
use super::session::*;
use crate::context::Context;
use crate::error::{Error, Result as VodResult};
use crate::gotime::Time;
use crate::source;
use crate::transcode::loopback::UploadFunc;
use crate::transcode::spec::Spec;
use crate::transcode::{ffargs, initcache, loopback, pace, policy, proc, store};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

struct FakeClock {
    now: Mutex<SystemTime>,
}
impl FakeClock {
    fn new() -> Arc<FakeClock> {
        Arc::new(FakeClock {
            now: Mutex::new(SystemTime::UNIX_EPOCH + Duration::from_secs(1_793_006_400)),
        })
    }
    fn now(&self) -> SystemTime {
        *self.now.lock().unwrap()
    }
    fn add(&self, d: Duration) {
        *self.now.lock().unwrap() += d;
    }
}

struct MemFile(Vec<u8>);
impl source::File for MemFile {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        if off < 0 || off as usize >= self.0.len() {
            return (0, Some(crate::error::EOF.clone()));
        }
        let n = buf.len().min(self.0.len() - off as usize);
        buf[..n].copy_from_slice(&self.0[off as usize..off as usize + n]);
        (
            n,
            if n < buf.len() {
                Some(crate::error::EOF.clone())
            } else {
                None
            },
        )
    }
    fn close(&self) -> VodResult<()> {
        Ok(())
    }
    fn size(&self) -> i64 {
        self.0.len() as i64
    }
    fn mod_time(&self) -> Time {
        Time::zero()
    }
    fn version(&self) -> String {
        "1".into()
    }
}

/// A file whose bytes are downloaded as they are read.
struct OnDemandFile(MemFile);
impl source::File for OnDemandFile {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        self.0.read_at(buf, off)
    }
    fn close(&self) -> VodResult<()> {
        self.0.close()
    }
    fn size(&self) -> i64 {
        self.0.size()
    }
    fn mod_time(&self) -> Time {
        self.0.mod_time()
    }
    fn version(&self) -> String {
        self.0.version()
    }
    fn on_demand(&self) -> bool {
        true
    }
}

struct FakeProc {
    done: Mutex<bool>,
    cv: Condvar,
    err: Mutex<Option<Error>>,
    stderr: Mutex<String>,
    paused: Mutex<bool>,
    pauses: AtomicI64,
    resumes: AtomicI64,
    stops: AtomicI64,
    pause_unsupported: bool,
    /// A wedged encoder: SIGTERM is accepted but the process does not exit, so
    /// only a context can release `Manager::close` from its supervisor wait.
    stop_ignores: AtomicBool,
}
impl FakeProc {
    fn new() -> Arc<FakeProc> {
        Self::with_pause_support(false)
    }
    fn with_pause_support(pause_unsupported: bool) -> Arc<FakeProc> {
        Arc::new(FakeProc {
            done: Mutex::new(false),
            cv: Condvar::new(),
            err: Mutex::new(None),
            stderr: Mutex::new(String::new()),
            paused: Mutex::new(false),
            pauses: AtomicI64::new(0),
            resumes: AtomicI64::new(0),
            stops: AtomicI64::new(0),
            pause_unsupported,
            stop_ignores: AtomicBool::new(false),
        })
    }
    fn is_paused(&self) -> bool {
        *self.paused.lock().unwrap()
    }
    fn pause_count(&self) -> i64 {
        self.pauses.load(Ordering::SeqCst)
    }
    fn resume_count(&self) -> i64 {
        self.resumes.load(Ordering::SeqCst)
    }
    fn set_stop_ignores(&self, v: bool) {
        self.stop_ignores.store(v, Ordering::SeqCst);
    }
    fn finish(&self, err: Option<Error>, stderr: &str) {
        let mut done = self.done.lock().unwrap();
        if *done {
            return;
        }
        *self.err.lock().unwrap() = err;
        *self.stderr.lock().unwrap() = stderr.into();
        *done = true;
        self.cv.notify_all();
    }
    fn exited(&self) -> bool {
        *self.done.lock().unwrap()
    }
}
impl proc::Process for FakeProc {
    fn wait(&self) -> Option<Error> {
        let mut done = self.done.lock().unwrap();
        while !*done {
            done = self.cv.wait(done).unwrap();
        }
        self.err.lock().unwrap().clone()
    }
    fn stop(&self, _grace: Duration) -> VodResult<()> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        *self.paused.lock().unwrap() = false;
        if !self.stop_ignores.load(Ordering::SeqCst) {
            self.finish(Some(Error::new("signal: terminated")), "");
        }
        Ok(())
    }
    fn pause(&self) -> VodResult<()> {
        if self.pause_unsupported {
            return Err(proc::ERR_PAUSE_UNSUPPORTED.clone());
        }
        let mut p = self.paused.lock().unwrap();
        if *p || self.exited() {
            return Ok(());
        }
        *p = true;
        self.pauses.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn resume(&self) -> VodResult<()> {
        let mut p = self.paused.lock().unwrap();
        if *p {
            *p = false;
            self.resumes.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
    fn stderr_tail(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }
    fn pid(&self) -> i32 {
        1
    }
}

struct FakeRun {
    id: i64,
    /// The source the manager handed to the loopback.
    file: Arc<dyn source::File>,
    on_upload: Option<UploadFunc>,
    run: loopback::Run,
    gone: Mutex<bool>,
    unregisters: AtomicI64,
    proc: Mutex<Option<Arc<FakeProc>>>,
}
impl FakeRun {
    fn upload(&self, name: &str, body: &mut dyn Read) -> i32 {
        if *self.gone.lock().unwrap() {
            return 404;
        }
        match &self.on_upload {
            Some(f) => f(name, body),
            None => 404,
        }
    }
    fn emit(&self, k: i64) -> i32 {
        let mut body = std::io::Cursor::new(format!("run{}:{}", self.id, k).into_bytes());
        self.upload(&format!("seg-{}.ts", k), &mut body)
    }
    fn emit_m4s(&self, k: i64) -> i32 {
        let mut body = std::io::Cursor::new(format!("run{}:{}", self.id, k).into_bytes());
        self.upload(&format!("seg-{}.m4s", k), &mut body)
    }
    fn upload_init(&self, init: &str) -> i32 {
        let mut body = std::io::Cursor::new(init.as_bytes().to_vec());
        self.upload("init.mp4", &mut body)
    }
    /// token is the last path element of the run's input URL; the Manager
    /// records the same string on the run.
    fn token(&self) -> String {
        format!("tok{}", self.id)
    }
    fn unregister_count(&self) -> i64 {
        self.unregisters.load(Ordering::SeqCst)
    }
}

struct FakeRegistrar {
    runs: Mutex<Vec<Arc<FakeRun>>>,
}
impl FakeRegistrar {
    fn count(&self) -> usize {
        self.runs.lock().unwrap().len()
    }
    fn get(&self, i: usize) -> Arc<FakeRun> {
        self.runs.lock().unwrap()[i].clone()
    }
    fn by_argv(&self, argv: &[String]) -> Option<Arc<FakeRun>> {
        let last = argv.last()?;
        self.runs
            .lock()
            .unwrap()
            .iter()
            .find(|r| last.starts_with(&format!("{}/ffmpeg.m3u8", r.run.output_base)))
            .cloned()
    }
}
impl Registrar for FakeRegistrar {
    fn register(
        &self,
        file: Arc<dyn source::File>,
        _mod_time: Time,
        on_upload: Option<UploadFunc>,
    ) -> (loopback::Run, Box<dyn Fn() + Send + Sync>) {
        let mut runs = self.runs.lock().unwrap();
        let id = runs.len() as i64 + 1;
        let run = loopback::Run {
            input_url: format!("http://127.0.0.1:9/in/tok{}", id),
            output_base: format!("http://127.0.0.1:9/out/tok{}", id),
        };
        let fr = Arc::new(FakeRun {
            id,
            file,
            on_upload,
            run: run.clone(),
            gone: Mutex::new(false),
            unregisters: AtomicI64::new(0),
            proc: Mutex::new(None),
        });
        runs.push(fr.clone());
        let unregister = move || {
            *fr.gone.lock().unwrap() = true;
            fr.unregisters.fetch_add(1, Ordering::SeqCst);
        };
        (run, Box::new(unregister))
    }
}

struct FakeStarter {
    reg: Arc<FakeRegistrar>,
    starts: AtomicUsize,
    err: Mutex<Option<Error>>,
    pause_unsupported: AtomicI64,
    auto_segs: AtomicI64,
    pace: Mutex<Duration>,
}
impl FakeStarter {
    fn start_count(&self) -> usize {
        self.starts.load(Ordering::SeqCst)
    }
    fn set_pause_unsupported(&self, v: bool) {
        self.pause_unsupported.store(v as i64, Ordering::SeqCst);
    }
    fn set_auto_segs(&self, n: i64, pace: Duration) {
        self.auto_segs.store(n, Ordering::SeqCst);
        *self.pace.lock().unwrap() = pace;
    }
    /// encode plays ffmpeg: it uploads segments from its start to the end of
    /// the stream, skipping its turn while paused, then exits 0.
    fn encode(fr: Arc<FakeRun>, p: Arc<FakeProc>, argv: &[String], auto_segs: i64, pace: Duration) {
        let mut start = 0i64;
        for i in 0..argv.len() {
            if argv[i] == "-start_number" && i + 1 < argv.len() {
                start = argv[i + 1].parse().unwrap_or(0);
            }
        }
        for n in start..auto_segs {
            while p.is_paused() && !p.exited() {
                std::thread::sleep(Duration::from_millis(1));
            }
            if p.exited() {
                return;
            }
            std::thread::sleep(pace);
            fr.emit(n);
        }
        p.finish(None, "");
    }
}
impl proc::Starter for FakeStarter {
    fn start(
        &self,
        _ctx: &Context,
        argv: &[String],
        _dir: &str,
    ) -> VodResult<Arc<dyn proc::Process>> {
        if let Some(err) = self.err.lock().unwrap().clone() {
            return Err(err);
        }
        let fr = self
            .reg
            .by_argv(argv)
            .ok_or_else(|| Error::new("fake: argv names no registration"))?;
        let p = FakeProc::with_pause_support(self.pause_unsupported.load(Ordering::SeqCst) != 0);
        *fr.proc.lock().unwrap() = Some(p.clone());
        self.starts.fetch_add(1, Ordering::SeqCst);
        let auto_segs = self.auto_segs.load(Ordering::SeqCst);
        if auto_segs > 0 {
            let fr2 = fr.clone();
            let p2 = p.clone();
            let argv = argv.to_vec();
            let pace = *self.pace.lock().unwrap();
            std::thread::spawn(move || FakeStarter::encode(fr2, p2, &argv, auto_segs, pace));
        }
        Ok(p)
    }
}

struct FakeInits {
    rows: Mutex<HashMap<String, Vec<u8>>>,
    order: Mutex<Vec<String>>,
    pin_err: Mutex<Option<Error>>,
}
impl FakeInits {
    fn new() -> Arc<FakeInits> {
        Arc::new(FakeInits {
            rows: Mutex::new(HashMap::new()),
            order: Mutex::new(Vec::new()),
            pin_err: Mutex::new(None),
        })
    }
}
impl initcache::Store for FakeInits {
    fn get(&self, k: &initcache::Key) -> VodResult<Option<Vec<u8>>> {
        Ok(self.rows.lock().unwrap().get(&k.hash()).cloned())
    }
    fn pin(&self, k: &initcache::Key, init: &[u8]) -> VodResult<(Vec<u8>, bool)> {
        if let Some(err) = self.pin_err.lock().unwrap().clone() {
            return Err(err);
        }
        let mut rows = self.rows.lock().unwrap();
        if let Some(b) = rows.get(&k.hash()) {
            return Ok((b.clone(), false));
        }
        rows.insert(k.hash(), init.to_vec());
        self.order.lock().unwrap().push(k.hash());
        Ok((init.to_vec(), true))
    }
}

struct Harness {
    m: Arc<Manager>,
    reg: Arc<FakeRegistrar>,
    starter: Arc<FakeStarter>,
    clock: Arc<FakeClock>,
    cache: Arc<store::Cache>,
    key: StreamKey,
    opens: Arc<Mutex<i64>>,
    releases: Arc<Mutex<i64>>,
    open_err: Arc<Mutex<Option<Error>>>,
    /// The source the runs open is an on-demand file.
    on_demand: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<Event>>>,
}
impl Harness {
    fn new(storage: &str, seed: Option<Arc<FakeInits>>) -> Harness {
        Self::with(storage, seed, |_, _| {})
    }
    fn with(
        storage: &str,
        seed: Option<Arc<FakeInits>>,
        configure: impl FnOnce(&mut Config, &FakeStarter),
    ) -> Harness {
        Self::with_full(storage, 0, seed, "", test_key("item-1"), configure)
    }
    fn with_cap(
        storage: &str,
        cap_bytes: i64,
        seed: Option<Arc<FakeInits>>,
        configure: impl FnOnce(&mut Config, &FakeStarter),
    ) -> Harness {
        Self::with_full(storage, cap_bytes, seed, "", test_key("item-1"), configure)
    }
    fn with_full(
        storage: &str,
        cap_bytes: i64,
        seed: Option<Arc<FakeInits>>,
        version: &str,
        key: StreamKey,
        configure: impl FnOnce(&mut Config, &FakeStarter),
    ) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let cfg = store::Config {
            storage: storage.into(),
            work_dir: dir.path().join("work"),
            cache_bytes: cap_bytes,
            ..Default::default()
        };
        let cache = Arc::new(store::Cache::new(cfg).unwrap());
        let reg = Arc::new(FakeRegistrar {
            runs: Mutex::new(Vec::new()),
        });
        let starter = Arc::new(FakeStarter {
            reg: reg.clone(),
            starts: AtomicUsize::new(0),
            err: Mutex::new(None),
            pause_unsupported: AtomicI64::new(0),
            auto_segs: AtomicI64::new(0),
            pace: Mutex::new(Duration::ZERO),
        });
        let clock = FakeClock::new();
        let events: Arc<Mutex<Vec<Event>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let mut config = Config {
            ffmpeg: "/fake/ffmpeg".into(),
            cache: Some(cache.clone()),
            inits: seed.clone().map(|s| s as Arc<dyn initcache::Store>),
            ffmpeg_version: version.into(),
            starter: Some(starter.clone()),
            loopback: Some(reg.clone()),
            logger: Some(Logger::new(Arc::new(|_, _| {}))),
            now: Some({
                let c = clock.clone();
                Arc::new(move || c.now())
            }),
            on_event: Some(Arc::new(move |event: &Event| {
                sink.lock().unwrap().push(event.clone());
            })),
            reap_interval: Duration::from_secs(3600),
            exit_grace: Duration::from_millis(50),
            preset: "veryfast".into(),
            ..Default::default()
        };
        configure(&mut config, &starter);
        let h = Harness {
            m: Manager::new(config).unwrap(),
            reg,
            starter,
            clock,
            cache,
            key,
            opens: Arc::new(Mutex::new(0)),
            releases: Arc::new(Mutex::new(0)),
            open_err: Arc::new(Mutex::new(None)),
            on_demand: Arc::new(AtomicBool::new(false)),
            events,
        };
        std::mem::forget(dir);
        h
    }
    fn wait_runs(&self, n: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while self.reg.count() < n {
            assert!(
                std::time::Instant::now() < deadline,
                "run {n} never started"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn run(&self, i: usize) -> Arc<FakeRun> {
        self.wait_runs(i + 1);
        self.reg.get(i)
    }
    fn request_ctx(
        &self,
        ctx: Context,
        key: StreamKey,
        k: i64,
    ) -> std::sync::mpsc::Receiver<VodResult<store::Segment>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let m = self.m.clone();
        let opener = self.simple_opener();
        std::thread::spawn(move || {
            let _ = tx.send(m.segment(&ctx, "", key, opener, k, &|| {}));
        });
        rx
    }
    /// A request of the named viewer.
    fn request_by(
        &self,
        viewer: &str,
        ctx: Context,
        key: StreamKey,
        k: i64,
    ) -> std::sync::mpsc::Receiver<VodResult<store::Segment>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let m = self.m.clone();
        let opener = self.simple_opener();
        let viewer = viewer.to_string();
        std::thread::spawn(move || {
            let _ = tx.send(m.segment(&ctx, &viewer, key, opener, k, &|| {}));
        });
        rx
    }
    /// `viewer` watches `key` from segment `k` on, on a run of its own.
    fn watch(&self, viewer: &str, key: StreamKey, k: i64) -> Arc<FakeRun> {
        let before = self.reg.count();
        let rx = self.request_by(viewer, Context::background(), key, k);
        let run = self.run(before);
        run.emit(k);
        self.body(rx);
        run
    }
    fn want_err(&self, rx: std::sync::mpsc::Receiver<VodResult<store::Segment>>, err: &Error) {
        let got = rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .err()
            .unwrap();
        assert!(got.is(err), "got {got}, want {err}");
    }
    fn count_events(&self, kind: &str) -> usize {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.kind == kind)
            .count()
    }
    fn start_events(&self) -> Vec<Event> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.kind == "start")
            .cloned()
            .collect()
    }
    fn start_of(&self, id: u64) -> Option<Event> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.kind == "start" && e.run_id == id)
            .cloned()
    }
    fn end_of(&self, id: u64) -> Option<Event> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.kind == "end" && e.run_id == id)
            .cloned()
    }
    fn wait_end(&self, item: &str) -> Event {
        let deadline = std::time::Instant::now() + Duration::from_secs(25);
        loop {
            if let Some(e) = self
                .events
                .lock()
                .unwrap()
                .iter()
                .find(|e| e.kind == "end" && e.id == item)
                .cloned()
            {
                return e;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no end event for {item}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn wait_end_id(&self, id: u64) -> Event {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(e) = self.end_of(id) {
                return e;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no end event for run {id}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn stop_count(&self, i: usize) -> i64 {
        self.reg
            .get(i)
            .proc
            .lock()
            .unwrap()
            .as_ref()
            .map_or(0, |p| p.stops.load(Ordering::SeqCst))
    }
    /// Whether the manager ended registration `i`'s run or told it to stop.
    fn stopping(&self, i: usize) -> bool {
        let token = self.reg.get(i).token();
        let states = self.m.test_run_states();
        states
            .iter()
            .find(|r| r.token == token)
            .is_none_or(|r| r.stopping)
    }
    fn waiters_of(&self, fr: &FakeRun) -> i64 {
        let token = fr.token();
        self.m
            .test_run_states()
            .iter()
            .find(|r| r.token == token)
            .map_or(0, |r| r.waiters)
    }
    fn init_waiters_of(&self, fr: &FakeRun) -> i64 {
        let token = fr.token();
        self.m
            .test_run_states()
            .iter()
            .find(|r| r.token == token)
            .map_or(0, |r| r.init_waiters)
    }
    fn proc_of(&self, fr: &FakeRun) -> Arc<FakeProc> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(p) = fr.proc.lock().unwrap().clone() {
                return p;
            }
            assert!(std::time::Instant::now() < deadline, "run has no process");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn wait_for(&self, what: &str, cond: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !cond() {
            assert!(
                std::time::Instant::now() < deadline,
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    fn serve(&self, fr: &FakeRun, from: i64, to: i64) {
        let mut k = from;
        while k < to {
            self.wait_for(
                &format!("a request on run {} for segment {}", fr.id, k),
                || self.waiters_of(fr) >= 1,
            );
            fr.emit(k);
            k += 1;
        }
    }
    fn request(&self, k: i64) -> std::sync::mpsc::Receiver<VodResult<store::Segment>> {
        self.request_key(self.key.clone(), k)
    }
    fn request_key(
        &self,
        key: StreamKey,
        k: i64,
    ) -> std::sync::mpsc::Receiver<VodResult<store::Segment>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let m = self.m.clone();
        let opener = self.simple_opener();
        std::thread::spawn(move || {
            let _ = tx.send(m.segment(&Context::background(), "", key, opener, k, &|| {}));
        });
        rx
    }
    fn simple_opener(&self) -> Opener {
        let opens = self.opens.clone();
        let releases = self.releases.clone();
        let open_err = self.open_err.clone();
        let on_demand = self.on_demand.clone();
        Arc::new(move |_ctx| {
            if let Some(err) = open_err.lock().unwrap().clone() {
                return Err(err);
            }
            *opens.lock().unwrap() += 1;
            let releases = releases.clone();
            let file = MemFile(b"source".to_vec());
            let file: Arc<dyn source::File> = if on_demand.load(Ordering::SeqCst) {
                Arc::new(OnDemandFile(file))
            } else {
                Arc::new(file)
            };
            Ok((
                file,
                Time::zero(),
                Box::new(move || *releases.lock().unwrap() += 1) as Box<dyn FnOnce() + Send>,
            ))
        })
    }
    fn seg(&self, rx: &std::sync::mpsc::Receiver<VodResult<store::Segment>>) -> store::Segment {
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap()
    }
    fn body(&self, rx: std::sync::mpsc::Receiver<VodResult<store::Segment>>) -> String {
        let mut seg = self.seg(&rx);
        let mut body = String::new();
        seg.read_to_string(&mut body).unwrap();
        seg.close();
        body
    }
    fn start_run(&self) -> Arc<FakeRun> {
        let rx = self.request(0);
        let fr = loop {
            if self.reg.count() > 0 {
                break self.reg.get(0);
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        fr.emit(0);
        let _ = self.body(rx);
        fr
    }
    /// finish closes the Manager and checks the invariants every Go test ends
    /// with: each start has exactly one end, every registration was
    /// unregistered, and every opened source was released.
    fn finish(&self) {
        let (ctx, _cancel) = Context::background().with_timeout(Duration::from_secs(10));
        self.m.close(&ctx).unwrap();
        let events = self.events.lock().unwrap().clone();
        let mut starts: HashMap<u64, i64> = HashMap::new();
        let mut ends: HashMap<u64, i64> = HashMap::new();
        for e in &events {
            match e.kind.as_str() {
                "start" => *starts.entry(e.run_id).or_default() += 1,
                "end" => *ends.entry(e.run_id).or_default() += 1,
                _ => {}
            }
        }
        for (id, n) in &starts {
            assert_eq!(
                (*n, ends.get(id).copied().unwrap_or(0)),
                (1, 1),
                "run {id}: starts/ends"
            );
        }
        for id in ends.keys() {
            assert!(starts.contains_key(id), "run {id}: end without start");
        }
        assert_eq!(self.m.running(), 0, "runs alive after Close");
        for i in 0..self.reg.count() {
            assert_eq!(
                self.reg.get(i).unregister_count(),
                1,
                "registration {} unregistered {} times",
                i + 1,
                self.reg.get(i).unregister_count()
            );
        }
        assert_eq!(
            *self.opens.lock().unwrap(),
            *self.releases.lock().unwrap(),
            "opened/released mismatch"
        );
        let _ = self.cache.close();
    }
}

fn test_key(id: &str) -> StreamKey {
    StreamKey {
        id: id.into(),
        version: "v1".into(),
        spec: Spec {
            video_codec: "h264".into(),
            max_height: 720,
            max_bitrate_bps: 3_000_000,
            ..Default::default()
        },
        video_pos: 0,
        audio_pos: 1,
        burn_pos: -1,
        src_width: 1280,
        src_height: 720,
        segment_ms: 4000,
        duration_ms: 400_000,
        ..Default::default()
    }
}

fn body_of(seg: &mut store::Segment) -> String {
    let mut s = String::new();
    seg.read_to_string(&mut s).unwrap();
    s
}

fn for_each_storage(f: impl Fn(&str)) {
    for storage in ["memory", "disk"] {
        f(storage);
    }
}

fn fmp4_key(id: &str) -> StreamKey {
    let mut k = test_key(id);
    k.fmp4 = true;
    k
}

struct FailingBody(bool);
impl Read for FailingBody {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "unexpected EOF",
            ));
        }
        self.0 = true;
        let b = b"partial";
        let n = buf.len().min(b.len());
        buf[..n].copy_from_slice(&b[..n]);
        Ok(n)
    }
}

/// BlockingReader is the read side of an io.Pipe: reads block until the test
/// writes bytes, and return EOF once the write side is closed.
struct BlockingReader {
    data: Arc<(Mutex<Vec<u8>>, Condvar)>,
    closed: Arc<Mutex<bool>>,
}
impl Read for BlockingReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let (m, cv) = &*self.data;
        let mut d = m.lock().unwrap();
        while d.is_empty() && !*self.closed.lock().unwrap() {
            d = cv.wait(d).unwrap();
        }
        if d.is_empty() {
            return Ok(0);
        }
        let n = buf.len().min(d.len());
        buf[..n].copy_from_slice(&d[..n]);
        d.drain(..n);
        Ok(n)
    }
}

impl FakeRun {
    fn direct_upload(&self, name: &str, body: &mut dyn Read) -> i32 {
        match &self.on_upload {
            Some(f) => f(name, body),
            None => 404,
        }
    }
}

impl FakeInits {
    fn all(&self) -> Vec<Vec<u8>> {
        let order = self.order.lock().unwrap().clone();
        let rows = self.rows.lock().unwrap();
        order.iter().map(|id| rows[id].clone()).collect()
    }
    fn fail_pins(&self, err: Error) {
        *self.pin_err.lock().unwrap() = Some(err);
    }
}

impl Harness {
    fn init_request(&self) -> std::sync::mpsc::Receiver<VodResult<Vec<u8>>> {
        self.init_request_by("", Context::background(), 0)
    }
    /// A request of `viewer`, who will begin to play at `start_ms`.
    fn init_request_by(
        &self,
        viewer: &str,
        ctx: Context,
        start_ms: u64,
    ) -> std::sync::mpsc::Receiver<VodResult<Vec<u8>>> {
        let (tx, rx) = std::sync::mpsc::channel();
        let m = self.m.clone();
        let key = self.key.clone();
        let opener = self.simple_opener();
        let viewer = viewer.to_string();
        std::thread::spawn(move || {
            let _ = tx.send(m.init(&ctx, &viewer, start_ms, key, opener, &|| {}));
        });
        rx
    }
    fn want_init(&self, rx: std::sync::mpsc::Receiver<VodResult<Vec<u8>>>, want: &str) {
        let got = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(String::from_utf8_lossy(&got), want);
    }
    fn want_init_err(&self, rx: std::sync::mpsc::Receiver<VodResult<Vec<u8>>>, target: &Error) {
        let got = rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .err()
            .unwrap();
        assert!(got.is(target), "got {got}, want {target}");
    }
    fn seg_waiter(&self, fr: &FakeRun) {
        self.wait_for("a segment request to wait on the run", || {
            self.waiters_of(fr) == 1
        });
    }
}

fn new_init_harness(
    storage: &str,
    cap_bytes: i64,
    inits: Option<Arc<FakeInits>>,
    version: &str,
    configure: impl FnOnce(&mut Config, &FakeStarter),
) -> Harness {
    Harness::with_full(
        storage,
        cap_bytes,
        inits,
        version,
        fmp4_key("item-1"),
        configure,
    )
}

#[test]
fn test_touch_refreshes_idle_clock() {
    for_each_storage(|storage| {
        let h = Harness::with(storage, None, |cfg, _| {
            cfg.idle_timeout = Duration::from_secs(60)
        });
        let first = h.request(0);
        h.run(0).emit(0);
        h.body(first);
        h.clock.add(Duration::from_secs(59));
        h.m.touch(h.key.clone());
        h.clock.add(Duration::from_secs(2));
        h.m.reap();
        assert_eq!(h.proc_of(&h.run(0)).stops.load(Ordering::SeqCst), 0);
        h.clock.add(Duration::from_secs(60));
        h.m.reap();
        assert_eq!(h.wait_end_id(1).reason, "idle");
        h.finish();
    });
}

#[test]
fn test_capacity() {
    for_each_storage(|storage| {
        // Live runs are never stopped to make room.
        {
            let h = Harness::with(storage, None, |cfg, _| cfg.max_concurrent = 2);
            let a = h.request_key(test_key("A"), 0);
            h.wait_runs(1);
            let b = h.request_key(test_key("B"), 0);
            h.wait_runs(2);
            h.want_err(h.request_key(test_key("C"), 0), &ERR_BUSY);
            assert_eq!(h.count_events("reject"), 1);
            for i in 0..2 {
                assert_eq!(h.stop_count(i), 0, "run {} stopped for a rejection", i + 1);
            }
            h.reg.get(0).emit(0);
            assert_eq!(h.body(a), "run1:0");
            h.reg.get(1).emit(0);
            assert_eq!(h.body(b), "run2:0");
            h.finish();
        }
        // An abandoned run is reclaimed before rejecting.
        {
            let h = Harness::with(storage, None, |cfg, _| cfg.max_concurrent = 2);
            let a = h.request_key(test_key("A"), 0);
            h.wait_runs(1);
            let (ctx, cancel) = Context::background().with_cancel();
            let b = h.request_ctx(ctx, test_key("B"), 0);
            h.wait_runs(2);
            cancel.cancel();
            h.want_err(b, &crate::error::CONTEXT_CANCELED);
            let d = h.request_key(test_key("C"), 0);
            h.wait_runs(3);
            h.reg.get(2).emit(0);
            assert_eq!(h.body(d), "run3:0");
            assert_eq!(h.wait_end_id(2).reason, "seek");
            h.reg.get(0).emit(0);
            h.body(a);
            h.finish();
        }
        // An idle run is reclaimed before rejecting.
        {
            let h = Harness::with(storage, None, |cfg, _| {
                cfg.max_concurrent = 1;
                cfg.idle_timeout = Duration::from_secs(60);
            });
            let a = h.request_key(test_key("A"), 0);
            h.wait_runs(1);
            h.reg.get(0).emit(0);
            h.body(a);
            h.clock.add(Duration::from_secs(31));
            let d = h.request_key(test_key("B"), 0);
            h.wait_runs(2);
            h.reg.get(1).emit(0);
            assert_eq!(h.body(d), "run2:0");
            assert_eq!(h.wait_end_id(1).reason, "evicted");
            h.finish();
        }
    });
}

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

fn vt_profile() -> ffargs::Profile {
    ffargs::Profile {
        backend: ffargs::BACKEND_VIDEOTOOLBOX.into(),
        ..Default::default()
    }
}

#[test]
fn test_init_pinned_outlives_segment_cache() {
    for_each_storage(|storage| {
        let inits = FakeInits::new();
        let h = new_init_harness(storage, 8, Some(inits.clone()), "v1", |_, _| {});
        let ch = h.init_request();
        let fr = h.run(0);
        let seg = h.request(0);
        h.seg_waiter(&fr);
        fr.upload_init("init-E-is-far-longer-than-the-segment-cache");
        h.want_init(ch, "init-E-is-far-longer-than-the-segment-cache");
        fr.emit_m4s(0);
        h.body(seg);
        let next = h.request(1);
        fr.emit_m4s(1);
        h.body(next);
        assert!(!h.cache.has(&h.key.hash(), 0), "segment 0 is still cached");
        assert!(h.cache.bytes() <= 8, "segment cache exceeds its cap");
        h.want_init(
            h.init_request(),
            "init-E-is-far-longer-than-the-segment-cache",
        );
        assert_eq!(h.starter.start_count(), 1);
        h.finish();
    });
}

#[test]
fn test_repeated_hardware_failures_degrade_backend() {
    let h = Harness::with("memory", None, |cfg, _| {
        cfg.policy_base = Some(Arc::new(|| policy::Input {
            mode: "videotoolbox".into(),
            ..Default::default()
        }));
        cfg.policy = Some(Arc::new(|input: &policy::Input| {
            if input.degraded.contains("videotoolbox") {
                return policy::Decision {
                    reason: policy::REASON_DEGRADED.into(),
                    ..Default::default()
                };
            }
            policy::Decision {
                profile: vt_profile(),
                reason: policy::REASON_HARDWARE.into(),
                tone_map: String::new(),
            }
        }));
    });
    for (i, id) in ["A", "B", "C"].iter().enumerate() {
        let ch = h.request_key(test_key(id), 0);
        h.proc_of(&h.run(2 * i))
            .finish(Some(Error::new("exit status 187")), "boom");
        h.run(2 * i + 1).emit(0);
        h.body(ch);
    }
    h.request_key(test_key("D"), 0);
    h.wait_runs(7);
    let starts = h.start_events();
    let last = starts.last().unwrap();
    assert_eq!(last.encoder, "");
    assert_eq!(last.encoder_why, policy::REASON_DEGRADED);
    h.finish();
}

fn real_ffmpeg() -> Option<(String, String)> {
    let ffmpeg = which("ffmpeg")?;
    let ffprobe = which("ffprobe").expect("ffmpeg is installed but ffprobe is not");
    Some((ffmpeg, ffprobe))
}

fn which(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

fn make_source(ffmpeg: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("src.mp4");
    let out = std::process::Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=25",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-t",
            "12",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "25",
            "-keyint_min",
            "25",
            "-sc_threshold",
            "0",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
        ])
        .arg(&path)
        .output()
        .expect("run ffmpeg");
    assert!(
        out.status.success(),
        "make source: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read(path).unwrap()
}

fn first_video_packet(ffprobe: &str, seg: &[u8]) -> (f64, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seg.ts");
    std::fs::write(&path, seg).unwrap();
    let out = std::process::Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time,flags",
            "-of",
            "csv=p=0",
        ])
        .arg(&path)
        .output()
        .expect("run ffprobe");
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.trim().lines().next().unwrap_or("");
    let (pts, flags) = line.split_once(',').unwrap_or_else(|| {
        panic!("ffprobe line {:?}", line);
    });
    (
        pts.parse().unwrap_or_else(|_| panic!("pts {:?}", pts)),
        flags.into(),
    )
}

// ---- A signal that lands between the state check and the wait registration ----
//
// Go snapshots `r.s.changed` under the manager mutex that the state change also
// holds, so a change and its wakeup cannot be split. This port reads a
// generation instead, and the snapshot has to come *before* the state check: a
// signal in the gap is otherwise already included in the snapshot, nothing
// signals again, and the waiter sleeps out its deadline with the answer
// published.
//
// These tests fire the signal in exactly that window through the test-only hook
// (`WaitPoint`), so the verdict is the return value — the old ordering returns
// the deadline's timeout/`false`, the fixed one returns the published answer —
// and no assertion depends on how the scheduler times the threads.

fn end_every_run(m: &Arc<Manager>, reason: &str, next: i64) {
    for state in m.test_run_states() {
        m.test_end_run(&state.token, reason, next);
    }
}

#[test]
fn await_final_upload_keeps_a_signal_that_lands_before_its_registration() {
    let h = Harness::new("memory", None);
    let parked = h.request(0);
    let token = h.run(0).token();
    let segs = h.key.segments();
    // The harness's exit grace is 50 ms, so a lost wakeup reports `false` rather
    // than blocking the test.
    wait_hooks::arm(WaitPoint::FinalUpload, {
        let m = h.m.clone();
        let token = token.clone();
        move || m.test_end_run(&token, REASON_FINISHED, segs)
    });
    let settled = h.m.test_await_final_upload(&token);
    assert!(
        settled,
        "the final-upload wait ran out exit_grace after the last segment was published"
    );
    drop(parked);
    h.finish();
}

#[test]
fn on_event_may_call_running() {
    // Go's Config.OnEvent contract: "It runs with the Manager's lock released,
    // so it may call Running, but it must not call Segment or Close." A handler
    // that reads `running()` from inside the callback must therefore not block.
    //
    // The read happens on a helper thread with a timeout, so a regression (the
    // callback under the state lock) reports a failure after a second instead of
    // hanging the test binary on the thread that holds the lock.
    let slot: Arc<std::sync::OnceLock<std::sync::Weak<Manager>>> =
        Arc::new(std::sync::OnceLock::new());
    let results: Arc<Mutex<Vec<(String, Option<i64>)>>> = Arc::new(Mutex::new(Vec::new()));
    let h = Harness::with("memory", None, |cfg, _| {
        let slot = slot.clone();
        let results = results.clone();
        cfg.on_event = Some(Arc::new(move |event: &Event| {
            let manager = slot.get().and_then(|weak| weak.upgrade());
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(manager.map(|manager| manager.running()));
            });
            let running = rx.recv_timeout(Duration::from_secs(1)).ok().flatten();
            results.lock().unwrap().push((event.kind.clone(), running));
        }));
    });
    slot.set(Arc::downgrade(&h.m)).ok();

    let first = h.request(0);
    h.run(0).emit(0);
    assert_eq!(h.body(first), "run1:0");
    h.finish();

    let results = results.lock().unwrap().clone();
    let start = results
        .iter()
        .find(|(kind, _)| kind == "start")
        .cloned()
        .expect("no start event was delivered");
    assert_eq!(
        start.1,
        Some(1),
        "the callback could not read `running` while delivering: {results:?}"
    );
    assert!(
        results.iter().all(|(_, running)| running.is_some()),
        "a delivery held the state lock: {results:?}"
    );
}

/// V-R2: a launch (source open, ffmpeg start) that panics undoes its
/// reservation. A request that joined it returns at once with an encoder
/// error, the same file can be started again, and another file transcodes.
#[test]
fn a_panic_in_one_launch_leaves_the_manager_working() {
    let h = Harness::new("memory", None);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let go_rx = Mutex::new(go_rx);
    launch_hooks::arm("vr2-panic", move || {
        entered_tx.lock().unwrap().send(()).unwrap();
        go_rx.lock().unwrap().recv().unwrap();
        panic!("injected launch panic");
    });
    let m = h.m.clone();
    let opener = h.simple_opener();
    let launcher = std::thread::spawn(move || {
        m.segment(
            &Context::background(),
            "",
            test_key("vr2-panic"),
            opener,
            0,
            &|| {},
        )
    });
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    // Joins the reserved run (single flight) instead of launching its own.
    let joined = h.request_key(test_key("vr2-panic"), 0);
    h.wait_for("the second request to join the launching run", || {
        h.m.test_run_states()
            .first()
            .is_some_and(|r| r.waiters == 2)
    });
    go_tx.send(()).unwrap();
    assert!(launcher.join().is_err(), "the launch did not panic");
    launch_hooks::disarm("vr2-panic");
    h.want_err(joined, &ERR_ENCODER);
    assert_eq!(h.m.running(), 0, "the panicked reservation stayed");
    assert_eq!(h.reg.count(), 0, "a panicked launch registered");

    let other = h.request_key(test_key("vr2-other"), 0);
    h.run(0).emit(0);
    assert_eq!(h.body(other), "run1:0");
    let again = h.request_key(test_key("vr2-panic"), 0);
    h.run(1).emit(0);
    assert_eq!(h.body(again), "run2:0");
    h.finish();
}

/// V-R2: while one file's launch is slow (a source on a slow mount), another
/// file starts and serves; a second request for the slow file joins its run
/// instead of starting a second ffmpeg.
#[test]
fn a_slow_launch_does_not_block_another_file() {
    let h = Harness::new("memory", None);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let go_rx = Mutex::new(go_rx);
    launch_hooks::arm("vr2-slow", move || {
        entered_tx.lock().unwrap().send(()).unwrap();
        go_rx.lock().unwrap().recv().unwrap();
    });
    let slow = h.request_key(test_key("vr2-slow"), 0);
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let slow_joined = h.request_key(test_key("vr2-slow"), 0);

    let fast = h.request_key(test_key("vr2-fast"), 0);
    let fr = h.run(0);
    fr.emit(0);
    assert_eq!(h.body(fast), "run1:0");
    assert_eq!(h.starter.start_count(), 1, "the slow launch started early");

    go_tx.send(()).unwrap();
    launch_hooks::disarm("vr2-slow");
    let fr = h.run(1);
    h.wait_for("both slow requests to wait on one run", || {
        h.m.test_run_states()
            .iter()
            .any(|r| r.token == fr.token() && r.waiters == 2)
    });
    fr.emit(0);
    assert_eq!(h.body(slow), "run2:0");
    assert_eq!(h.body(slow_joined), "run2:0");
    assert_eq!(
        h.starter.start_count(),
        2,
        "the joined request started its own run"
    );
    h.finish();
}

// ---- Several viewers of one file ----

/// A source whose reads inside `bad` fail while `down` is set, as an
/// on-demand Usenet file does when its providers stop answering.
struct FlakyFile {
    data: Arc<Vec<u8>>,
    bad: std::ops::Range<i64>,
    down: Arc<AtomicBool>,
}
impl source::File for FlakyFile {
    fn read_at(&self, buf: &mut [u8], off: i64) -> (usize, Option<Error>) {
        if self.down.load(Ordering::SeqCst)
            && off < self.bad.end
            && off + buf.len() as i64 > self.bad.start
        {
            return (0, Some(Error::new("usenet: no provider answered")));
        }
        MemFile(self.data[..].to_vec()).read_at(buf, off)
    }
    fn close(&self) -> VodResult<()> {
        Ok(())
    }
    fn size(&self) -> i64 {
        self.data.len() as i64
    }
    fn mod_time(&self) -> Time {
        Time::zero()
    }
    fn version(&self) -> String {
        "1".into()
    }
}

impl Harness {
    /// Like `request_key`, with the source `file` opens.
    fn request_source(
        &self,
        k: i64,
        data: &Arc<Vec<u8>>,
        bad: std::ops::Range<i64>,
        down: &Arc<AtomicBool>,
    ) -> std::sync::mpsc::Receiver<VodResult<store::Segment>> {
        let (data, down) = (data.clone(), down.clone());
        let opener: Opener = Arc::new(move |_ctx| {
            let file = FlakyFile {
                data: data.clone(),
                bad: bad.clone(),
                down: down.clone(),
            };
            Ok((
                Arc::new(file) as Arc<dyn source::File>,
                Time::zero(),
                Box::new(|| {}) as Box<dyn FnOnce() + Send>,
            ))
        });
        let (tx, rx) = std::sync::mpsc::channel();
        let (m, key) = (self.m.clone(), self.key.clone());
        std::thread::spawn(move || {
            let _ = tx.send(m.segment(&Context::background(), "", key, opener, k, &|| {}));
        });
        rx
    }
}

/// ffmpeg ends its output early and exits 0 when its input breaks off. The
/// short segment it then uploads must not enter the cache that every viewer
/// reads, and no viewer may be told that the file ends there.
#[test]
fn a_failed_source_read_is_not_the_end_of_the_file() {
    for_each_storage(|storage| {
        let h = Harness::new(storage, None);
        let data = Arc::new(vec![7u8; 64]);
        let down = Arc::new(AtomicBool::new(false));
        let first = h.request_source(0, &data, 32..64, &down);
        let fr = h.run(0);
        let mut buf = [0u8; 32];
        assert_eq!(fr.file.read_at(&mut buf, 0).0, 32);
        fr.emit(0);
        assert_eq!(h.body(first), "run1:0");

        let whole = h.request_source(1, &data, 32..64, &down);
        let next = h.request_source(2, &data, 32..64, &down);
        let later = h.request_source(3, &data, 32..64, &down);
        h.wait_for("the viewers to wait on the run", || h.waiters_of(&fr) == 3);
        down.store(true, Ordering::SeqCst);
        assert!(fr.file.read_at(&mut buf, 32).1.is_some());
        // ffmpeg still had the input of segment 1, as its next upload shows.
        fr.emit(1);
        assert!(!h.cache.has(&h.key.hash(), 1));
        fr.emit(2);
        assert_eq!(h.body(whole), "run1:1");
        assert!(!h.cache.has(&h.key.hash(), 2), "a cut segment was cached");
        h.proc_of(&fr).finish(None, "");
        down.store(false, Ordering::SeqCst);

        let again = h.run(1);
        again.emit(2);
        again.emit(3);
        assert_eq!(h.body(next), "run2:2");
        assert_eq!(h.body(later), "run2:3");
        assert_eq!(h.wait_end_id(1).reason, "source");
        h.finish();
    });
}

/// A source that comes back while ffmpeg retries costs the viewers nothing.
#[test]
fn a_source_that_recovers_keeps_the_run() {
    let h = Harness::new("memory", None);
    let data = Arc::new(vec![7u8; 64]);
    let down = Arc::new(AtomicBool::new(true));
    let first = h.request_source(0, &data, 32..64, &down);
    let fr = h.run(0);
    let mut buf = [0u8; 32];
    assert!(fr.file.read_at(&mut buf, 32).1.is_some());
    fr.emit(0);
    down.store(false, Ordering::SeqCst);
    assert_eq!(fr.file.read_at(&mut buf, 32).0, 32);
    h.proc_of(&fr).finish(None, "");
    assert_eq!(h.body(first), "run1:0");
    assert_eq!(h.wait_end_id(1).reason, "finished");
    h.finish();
}

/// A failed hardware stream must not take the software pin of the viewers that
/// moved to software with it when the reaper drops it.
#[test]
fn reaping_a_failed_hardware_stream_keeps_the_software_pin() {
    let h = Harness::with("memory", None, |cfg, _| {
        cfg.policy = Some(Arc::new(|_: &policy::Input| policy::Decision {
            profile: vt_profile(),
            reason: policy::REASON_HARDWARE.into(),
            tone_map: String::new(),
        }));
    });
    let first = h.request(0);
    h.proc_of(&h.run(0))
        .finish(Some(Error::new("exit status 187")), "boom");
    h.run(1).emit(0);
    assert_eq!(h.body(first), "run2:0");

    h.clock.add(FAILURE_MEMO + Duration::from_secs(1));
    h.m.touch(h.key.clone());
    h.m.reap();
    let second = h.request(1);
    h.wait_for("the next segment to be waited for", || {
        h.m.test_run_states().iter().any(|r| r.waiters == 1)
    });
    assert_eq!(h.starter.start_count(), 2, "a third run was started");
    h.run(1).emit(1);
    assert_eq!(h.body(second), "run2:1");
    h.finish();
}

/// A codec with only a hardware encoder is offered while a session is free.
/// The host then asks for H.264, which software encodes too.
#[test]
fn a_hardware_codec_is_offered_while_a_session_is_free() {
    let h = Harness::with("memory", None, |cfg, _| {
        cfg.policy = Some(Arc::new(policy::choose));
        cfg.policy_base = Some(Arc::new(|| policy::Input {
            goos: "darwin".into(),
            mode: "smart".into(),
            max_sessions: 1,
            report: vec![super::hw::Status {
                name: "videotoolbox".into(),
                usable: true,
                speed: 8.0,
                profile: vt_profile(),
                codecs: vec!["h264".into(), "hevc10".into()],
                ..Default::default()
            }],
            ..Default::default()
        }));
    });
    assert!(h.m.encodes("hevc10", 3840, 2160));
    assert!(!h.m.encodes("av1", 3840, 2160));
    assert!(!h.m.encodes("hevc10", 7680, 4320), "too large to encode");
    let first = h.request(0);
    h.run(0).emit(0);
    h.body(first);
    assert!(!h.m.encodes("hevc10", 3840, 2160), "the session is in use");
    assert!(h.m.encodes("h264", 3840, 2160));
    h.finish();
}

/// An idle HDR stream gives its hardware session back (`max_sessions`).
#[test]
fn reaping_an_hdr_stream_drops_its_pin() {
    let in_use = Arc::new(AtomicI64::new(-1));
    let seen = in_use.clone();
    let h = Harness::with("memory", None, move |cfg, _| {
        cfg.policy = Some(Arc::new(move |input: &policy::Input| {
            seen.store(input.hw_in_use, Ordering::SeqCst);
            policy::Decision {
                profile: vt_profile(),
                reason: policy::REASON_HARDWARE.into(),
                tone_map: "zscale".into(),
            }
        }));
    });
    let hdr = |id| StreamKey {
        hdr: true,
        ..test_key(id)
    };
    let first = h.request_key(hdr("A"), 0);
    h.run(0).emit(0);
    h.body(first);
    h.clock.add(Duration::from_secs(61));
    h.m.reap();
    h.wait_for("the idle run to end", || h.m.running() == 0);
    h.m.reap();
    let second = h.request_key(hdr("B"), 0);
    h.run(1).emit(0);
    h.body(second);
    assert_eq!(in_use.load(Ordering::SeqCst), 0);
    h.finish();
}

/// The same source failure as above with the real ffmpeg and loopback. Slow
/// (ffmpeg retries the input for about 7 s), so `verify-shared-playback` runs
/// it and the normal test run does not.
#[test]
#[ignore]
fn real_ffmpeg_never_caches_a_segment_cut_by_a_failed_read() {
    let Some((ffmpeg, ffprobe)) = real_ffmpeg() else {
        panic!("this test needs ffmpeg and ffprobe");
    };
    let data = Arc::new(make_source(&ffmpeg));
    let mut key = test_key("real-cut");
    key.spec.max_height = 180;
    (key.src_width, key.src_height) = (320, 180);
    key.duration_ms = 12_000;
    let program = ffmpeg.clone();
    let h = Harness::with_full("memory", 0, None, "", key, move |cfg, _| {
        cfg.ffmpeg = program;
        cfg.starter = None;
        cfg.loopback = Some(Arc::new(loopback::Server::new().unwrap()));
    });
    let bad = data.len() as i64 / 2..data.len() as i64 / 2 + 1;
    let down = Arc::new(AtomicBool::new(true));
    let ask = |k| (k, h.request_source(k, &data, bad.clone(), &down));
    let mut viewers = vec![ask(0), ask(0), ask(0)];
    // Held until ffmpeg stops retrying its input, longer than `wait_for` waits.
    let deadline = std::time::Instant::now() + Duration::from_secs(25);
    while !h.cache.has(&h.key.hash(), 0) {
        assert!(std::time::Instant::now() < deadline, "no segment 0");
        std::thread::sleep(Duration::from_millis(5));
    }
    viewers.extend([1, 1, 1, 2, 2, 2].map(ask));
    h.wait_end("real-cut");
    down.store(false, Ordering::SeqCst);
    for (k, rx) in viewers {
        let mut seg = rx
            .recv_timeout(Duration::from_secs(40))
            .unwrap()
            .unwrap_or_else(|err| panic!("segment {k}: {err}"));
        let mut bytes = Vec::new();
        seg.read_to_end(&mut bytes).unwrap();
        seg.close();
        assert_eq!(video_packets(&ffprobe, &bytes), 100, "segment {k}");
    }
    h.finish();
}

fn video_packets(ffprobe: &str, seg: &[u8]) -> usize {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("seg.ts");
    std::fs::write(&path, seg).unwrap();
    let out = std::process::Command::new(ffprobe)
        .args(["-v", "error", "-select_streams", "v:0", "-count_packets"])
        .args(["-show_entries", "stream=nb_read_packets", "-of", "csv=p=0"])
        .arg(&path)
        .output()
        .expect("run ffprobe");
    let text = String::from_utf8_lossy(&out.stdout);
    let count = text.lines().next().unwrap_or("").trim_end_matches(',');
    count
        .parse()
        .unwrap_or_else(|_| panic!("ffprobe packets {text:?}"))
}

/// A stop ends the runs that only this viewer used, whatever other viewers
/// of the same file do: one watches another variant, one another position.
#[test]
fn release_stops_only_the_viewers_own_runs() {
    for_each_storage(|storage| {
        let h = Harness::new(storage, None);
        let mut other_variant = h.key.clone();
        other_variant.spec.max_height = 480;
        h.watch("leaver", h.key.clone(), 0);
        h.watch("variant", other_variant, 0);
        h.watch("ahead", h.key.clone(), 60);
        h.watch("other file", test_key("B"), 0);

        assert_eq!(h.m.release("nobody"), 0, "an unknown viewer");
        assert_eq!(h.m.release("leaver"), 1);
        assert_eq!(h.wait_end_id(1).reason, REASON_RELEASED);
        for run in 1..4 {
            assert!(!h.stopping(run), "run {} keeps going", run + 1);
        }
        assert_eq!(h.m.release("leaver"), 0, "nothing left to release");
        h.finish();
    });
}

/// Two viewers share one run: it outlives the first who stops and ends with
/// the second.
#[test]
fn release_keeps_a_run_another_viewer_uses() {
    for_each_storage(|storage| {
        let h = Harness::new(storage, None);
        let run = h.watch("first", h.key.clone(), 0);
        run.emit(1);
        // From the cache, and still a use of the run that writes on ahead.
        let second = h.request_by("second", Context::background(), h.key.clone(), 1);
        assert_eq!(h.body(second), "run1:1");
        assert_eq!(h.m.release("first"), 0);
        assert!(!h.stopping(0));
        assert_eq!(h.m.release("second"), 1);
        assert_eq!(h.wait_end_id(1).reason, REASON_RELEASED);
        h.finish();
    });
}

/// A viewer whose tab closed without a stop asks for nothing more. After the
/// idle timeout it does not keep the run for the viewer who stops.
#[test]
fn release_does_not_count_a_viewer_who_went_silent() {
    for_each_storage(|storage| {
        let h = Harness::with(storage, None, |cfg, _| {
            cfg.idle_timeout = Duration::from_secs(60)
        });
        let run = h.watch("gone", h.key.clone(), 0);
        run.emit(1);
        h.clock.add(Duration::from_secs(61));
        let there = h.request_by("there", Context::background(), h.key.clone(), 1);
        h.body(there);
        assert_eq!(h.m.release("there"), 1);
        assert_eq!(h.wait_end_id(1).reason, REASON_RELEASED);
        h.finish();
    });
}

/// A run that a request waits on is not cut off: the request gets its segment.
/// The run ends with that wait when its viewer stopped meanwhile, and goes on
/// when another viewer waits on it.
#[test]
fn release_ends_a_waited_run_with_its_last_wait() {
    for_each_storage(|storage| {
        for shared in [false, true] {
            let h = Harness::new(storage, None);
            let waiting = h.request_by("leaver", Context::background(), h.key.clone(), 0);
            h.wait_runs(1);
            let other = shared.then(|| {
                let rx = h.request_by("other", Context::background(), h.key.clone(), 0);
                h.wait_for("the second waiter", || {
                    h.m.test_run_states()[0].waiters == 2
                });
                rx
            });
            assert_eq!(h.m.release("leaver"), 0);
            assert!(!h.stopping(0));
            h.reg.get(0).emit(0);
            assert_eq!(h.body(waiting), "run1:0");
            if let Some(other) = other {
                assert_eq!(h.body(other), "run1:0");
                assert!(!h.stopping(0), "the other viewer keeps it");
            } else {
                assert_eq!(h.wait_end_id(1).reason, REASON_RELEASED);
            }
            h.finish();
        }
    });
}

/// The stop of a closed tab can come before the server sees that its request
/// ended: the run ends when the request does.
#[test]
fn release_ends_the_run_of_a_cancelled_request() {
    for_each_storage(|storage| {
        let h = Harness::new(storage, None);
        let (ctx, cancel) = Context::background().with_cancel();
        let waiting = h.request_by("leaver", ctx, h.key.clone(), 0);
        h.run(0);
        h.wait_for("the start", || h.starter.starts.load(Ordering::SeqCst) == 1);
        assert_eq!(h.m.release("leaver"), 0);
        cancel.cancel();
        h.want_err(waiting, &crate::error::CONTEXT_CANCELED);
        assert_eq!(h.wait_end_id(1).reason, REASON_RELEASED);
        h.finish();
    });
}

/// The manager forgets a viewer that no run and no request holds.
#[test]
fn the_reaper_forgets_viewers() {
    let h = Harness::new("memory", None);
    let run = h.watch("viewer", h.key.clone(), 0);
    h.m.reap();
    assert_eq!(h.m.test_viewers(), 1, "its run is alive");
    h.proc_of(&run).finish(None, "");
    h.wait_end_id(1);
    h.m.reap();
    assert_eq!(h.m.test_viewers(), 0);
    h.finish();
}

/// A run over a file on disk pauses `max_ahead` segments past the last request;
/// one over an on-demand file [`ON_DEMAND_MAX_AHEAD`] past it, since every
/// segment of lead is downloaded before anyone asked for it. A request for the
/// last segment it made resumes it.
#[test]
fn a_run_over_an_on_demand_file_pauses_close_to_the_player() {
    const MAX_AHEAD: i64 = 6;
    for (on_demand, lead) in [(false, MAX_AHEAD), (true, ON_DEMAND_MAX_AHEAD)] {
        let h = Harness::with("memory", None, |cfg, _| cfg.max_ahead = MAX_AHEAD);
        h.on_demand.store(on_demand, Ordering::SeqCst);
        let first = h.request(0);
        let run = h.run(0);
        let p = h.proc_of(&run);
        // ffmpeg uploads as fast as it encodes: it is paused once it made
        // segment `lead`, `lead` past the request for 0.
        for k in 0..lead {
            run.emit(k);
            assert!(!p.is_paused(), "on demand {on_demand}: paused after {k}");
        }
        run.emit(lead);
        assert!(
            p.is_paused(),
            "on demand {on_demand}: not paused after {lead}"
        );
        h.body(first);
        let last = h.request(lead);
        h.wait_for("the resume", || !p.is_paused());
        h.body(last);
        h.finish();
    }
}

/// A seek starts a run at the new place. The run at the old place then pauses
/// before its lead when the source is on demand: the player left, and the rest of
/// the lead would be downloaded for nobody. Another viewer's next request there
/// resumes it. A run over a local file makes its lead.
#[test]
fn a_seek_pauses_the_on_demand_run_it_leaves() {
    for on_demand in [false, true] {
        let h = Harness::with("memory", None, |_, _| {});
        h.on_demand.store(on_demand, Ordering::SeqCst);
        let first = h.request(0);
        let run = h.run(0);
        let left = h.proc_of(&run);
        run.emit(0);
        h.body(first);
        assert!(!left.is_paused());

        let seek = h.request(50);
        let there = h.run(1);
        assert_eq!(left.is_paused(), on_demand, "on demand {on_demand}");
        there.emit(50);
        h.body(seek);

        let next = h.request(1);
        h.wait_for("the old run going on", || !left.is_paused());
        run.emit(1);
        h.body(next);
        h.finish();
    }
}

/// A paused run reads nothing of an on-demand source, so nothing is downloaded
/// for it: the read waits for the resume, and ends when the run stops instead.
/// A local file is read on.
#[test]
fn a_paused_run_reads_nothing_of_an_on_demand_file() {
    let read = |run: &Arc<FakeRun>| {
        let (tx, rx) = std::sync::mpsc::channel();
        let file = run.file.clone();
        std::thread::spawn(move || tx.send(file.read_at(&mut [0u8; 1], 0).0));
        rx
    };
    let soon = Duration::from_millis(100);
    let long = Duration::from_secs(10);
    for on_demand in [false, true] {
        let h = Harness::with("memory", None, |_, _| {});
        h.on_demand.store(on_demand, Ordering::SeqCst);
        let first = h.request(0);
        let run = h.run(0);
        run.emit(0);
        h.body(first);
        assert_eq!(read(&run).recv_timeout(long), Ok(1), "it runs");

        let seek = h.request(50);
        h.run(1).emit(50);
        h.body(seek);
        let held = read(&run);
        if !on_demand {
            assert_eq!(held.recv_timeout(long), Ok(1), "a local file");
            h.finish();
            continue;
        }
        assert!(held.recv_timeout(soon).is_err(), "a paused run read");

        let next = h.request(1);
        assert_eq!(held.recv_timeout(long), Ok(1), "the resumed run");
        run.emit(1);
        h.body(next);

        let seek = h.request(90);
        h.run(2).emit(90);
        h.body(seek);
        let held = read(&run);
        assert!(held.recv_timeout(soon).is_err(), "paused again");
        h.finish();
        assert_eq!(held.recv_timeout(long), Ok(0), "the stopped run");
    }
}

/// A viewer's seek ends the run it leaves, so a viewer who seeks through a film
/// never holds more than one ffmpeg. What the run wrote stays in the cache.
#[test]
fn a_seek_ends_the_run_only_its_viewer_used() {
    for on_demand in [false, true] {
        let h = Harness::new("memory", None);
        h.on_demand.store(on_demand, Ordering::SeqCst);
        for (i, k) in [0, 20, 40, 60].into_iter().enumerate() {
            h.watch("viewer", h.key.clone(), k);
            if i > 0 {
                let ended = h.wait_end_id(i as u64);
                assert_eq!(ended.reason, REASON_SEEK, "on demand {on_demand}: run {i}");
            }
            assert_eq!(h.m.running(), 1, "on demand {on_demand}: at {k}");
        }
        let back = h.request_by("viewer", Context::background(), h.key.clone(), 20);
        assert_eq!(h.body(back), "run2:20", "from the cache");
        h.finish();
    }
}

/// A run that another viewer uses goes on when one of them seeks away. It ends
/// when the last of them has left it too.
#[test]
fn a_seek_keeps_a_run_another_viewer_uses() {
    let h = Harness::new("memory", None);
    let shared = h.watch("stays", h.key.clone(), 0);
    let also = h.request_by("seeks", Context::background(), h.key.clone(), 0);
    assert_eq!(h.body(also), "run1:0");
    h.watch("seeks", h.key.clone(), 40);
    assert!(!h.stopping(0), "the other viewer plays on");
    let next = h.request_by("stays", Context::background(), h.key.clone(), 1);
    shared.emit(1);
    assert_eq!(h.body(next), "run1:1");
    h.watch("stays", h.key.clone(), 60);
    assert_eq!(h.wait_end_id(1).reason, REASON_SEEK);
    h.finish();
}

/// A player that drags the seek bar cancels its request and asks for another
/// place. The run of the cancelled request ends when the server sees the cancel,
/// also when that is after the new run started.
#[test]
fn a_seek_ends_the_run_of_a_cancelled_request() {
    let h = Harness::new("memory", None);
    let (ctx, cancel) = Context::background().with_cancel();
    let first = h.request_by("viewer", ctx, h.key.clone(), 0);
    h.run(0);
    h.wait_for("the start", || h.starter.starts.load(Ordering::SeqCst) == 1);
    let second = h.request_by("viewer", Context::background(), h.key.clone(), 40);
    let there = h.run(1);
    assert!(!h.stopping(0), "a request waits on it");
    cancel.cancel();
    h.want_err(first, &crate::error::CONTEXT_CANCELED);
    h.wait_end_id(1);
    there.emit(40);
    assert_eq!(h.body(second), "run2:40");
    h.finish();
}

/// The time without progress after which the requests of these tests give up.
const PATIENCE: Duration = Duration::from_millis(400);

fn impatient(key: StreamKey) -> Harness {
    Harness::with_full("memory", 0, None, "", key, |cfg, _| {
        cfg.segment_timeout = PATIENCE;
    })
}

impl FakeRun {
    /// ffmpeg reports one more frame every tenth of [`PATIENCE`], for three
    /// times as long as a request waits without progress.
    fn work_slowly(&self) {
        for frame in 1..30 {
            let mut report = std::io::Cursor::new(format!("frame={frame}\n"));
            self.upload(loopback::PROGRESS, &mut report);
            std::thread::sleep(PATIENCE / 10);
        }
    }
}

/// The time a request waits is time that the run was used, also when it is
/// longer than a run may be idle.
#[test]
fn a_run_goes_on_after_a_long_wait() {
    let h = impatient(test_key("item-1"));
    let request = h.request_by("viewer", Context::background(), h.key.clone(), 0);
    let run = h.run(0);
    run.work_slowly();
    h.clock.add(Duration::from_secs(600));
    run.emit(0);
    assert_eq!(h.body(request), "run1:0");
    h.m.reap();
    assert!(!h.stopping(0), "the player asks for the next segment soon");
    h.finish();
}

/// ffmpeg writes the init segment together with the first segment, so a player
/// waits for it as long.
#[test]
fn the_init_segment_of_a_slow_conversion_is_waited_for() {
    let h = impatient(fmp4_key("item-1"));
    let request = h.init_request();
    let run = h.run(0);
    run.work_slowly();
    run.upload_init("INIT");
    h.want_init(request, "INIT");
    h.finish();
}

/// ffmpeg uploads the init segment just before the first segment, and the player
/// asks for that segment when it has the init. A slow server must not make the
/// segment twice.
#[test]
fn the_run_that_made_the_init_makes_the_first_segment() {
    let h = new_init_harness("memory", 0, None, "", |_, _| {});
    let init = h.init_request();
    let run = h.run(0);
    run.upload_init("INIT");
    h.want_init(init, "INIT");
    let segment = h.request(0);
    run.emit_m4s(0);
    assert_eq!(h.body(segment), "run1:0");
    assert_eq!(h.starter.start_count(), 1);
    h.finish();
}

/// A film that goes on in the middle: the player asks for the init segment, and
/// then for the segment at its place.
#[test]
fn an_init_run_starts_where_the_viewer_begins() {
    let h = new_init_harness("memory", 0, None, "", |_, _| {});
    let init = h.init_request_by("viewer", Context::background(), 163_000);
    let run = h.run(0);
    run.upload_init("INIT");
    h.want_init(init, "INIT");
    let segment = h.request_by("viewer", Context::background(), h.key.clone(), 40);
    run.emit_m4s(40);
    assert_eq!(h.body(segment), "run1:40");
    assert_eq!(h.starter.start_count(), 1);
    h.finish();
}

#[test]
fn a_start_past_the_end_makes_the_last_segment() {
    let h = new_init_harness("memory", 0, None, "", |_, _| {});
    let init = h.init_request_by("viewer", Context::background(), u64::MAX);
    let run = h.run(0);
    assert_eq!(h.m.test_run_states()[0].start, 99);
    run.upload_init("INIT");
    h.want_init(init, "INIT");
    h.finish();
}

#[test]
fn an_init_run_ends_soon_when_nobody_asks_for_a_segment() {
    let h = new_init_harness("memory", 0, None, "", |_, _| {});
    let init = h.init_request_by("viewer", Context::background(), 0);
    let run = h.run(0);
    run.upload_init("INIT");
    h.want_init(init, "INIT");
    run.emit_m4s(0);
    h.clock.add(INIT_GRACE);
    h.m.reap();
    assert!(!h.stopping(0), "the player may still ask");
    h.clock.add(Duration::from_secs(1));
    h.m.reap();
    assert_eq!(h.wait_end_id(1).reason, REASON_INIT);
    assert_eq!(h.body(h.request(0)), "run1:0", "what it made stays");
    h.finish();
}

/// The short grace is only for a run that made nothing but the init.
#[test]
fn a_run_with_a_viewer_keeps_the_idle_timeout() {
    for key in [test_key("item-1"), fmp4_key("item-1")] {
        let h = Harness::with_full("memory", 0, None, "", key.clone(), |_, _| {});
        let init = key.fmp4.then(|| h.init_request());
        if init.is_some() {
            h.wait_runs(1);
        }
        let segment = h.request(0);
        let run = h.run(0);
        h.seg_waiter(&run);
        if let Some(init) = init {
            run.upload_init("INIT");
            h.want_init(init, "INIT");
            run.emit_m4s(0);
        } else {
            run.emit(0);
        }
        h.body(segment);
        h.clock.add(Duration::from_secs(59));
        h.m.reap();
        assert!(!h.stopping(0));
        assert_eq!(h.reg.count(), 1);
        h.finish();
    }
}

#[test]
fn a_seek_right_after_the_init_ends_the_init_run() {
    let h = new_init_harness("memory", 0, None, "", |_, _| {});
    let init = h.init_request_by("viewer", Context::background(), 0);
    let run = h.run(0);
    run.upload_init("INIT");
    h.want_init(init, "INIT");
    let segment = h.request_by("viewer", Context::background(), h.key.clone(), 40);
    let there = h.run(1);
    assert_eq!(h.wait_end_id(1).reason, REASON_SEEK);
    there.upload_init("INIT");
    there.emit_m4s(40);
    assert_eq!(h.body(segment), "run2:40");
    h.finish();
}

/// AVPlayer asks for the init and its first segment at once. When the init run
/// started at another place, it would take half of a slow server's time.
#[test]
fn a_waiting_init_moves_to_the_run_of_its_viewers_segment() {
    for cap in [0, 1] {
        let h = new_init_harness("memory", 0, None, "", |cfg, _| cfg.max_concurrent = cap);
        let init = h.init_request_by("viewer", Context::background(), 0);
        let run = h.run(0);
        h.wait_for("the init to wait", || h.init_waiters_of(&run) == 1);
        let segment = h.request_by("viewer", Context::background(), h.key.clone(), 40);
        let there = h.run(1);
        assert_eq!(h.wait_end_id(1).reason, REASON_SEEK);
        h.wait_for("the init to wait there", || {
            h.init_waiters_of(&there) == 1 && h.waiters_of(&there) == 1
        });
        there.upload_init("INIT");
        h.want_init(init, "INIT");
        there.emit_m4s(40);
        assert_eq!(h.body(segment), "run2:40");
        assert_eq!(h.starter.start_count(), 2, "cap {cap}");
        h.finish();
    }
}

#[test]
fn a_seek_keeps_the_run_that_another_viewers_init_waits_on() {
    let h = new_init_harness("memory", 0, None, "", |_, _| {});
    let first = h.init_request_by("seeks", Context::background(), 0);
    let run = h.run(0);
    let second = h.init_request_by("stays", Context::background(), 0);
    h.wait_for("both to wait", || h.init_waiters_of(&run) == 2);
    // Longer than a viewer may be silent.
    h.clock.add(Duration::from_secs(90));
    let segment = h.request_by("seeks", Context::background(), h.key.clone(), 40);
    let there = h.run(1);
    assert!(!h.stopping(0));
    run.upload_init("INIT");
    h.want_init(first, "INIT");
    h.want_init(second, "INIT");
    there.upload_init("INIT");
    there.emit_m4s(40);
    h.body(segment);
    h.finish();
}

/// The viewer closes the player before the init is there.
#[test]
fn release_ends_an_init_run_with_its_last_wait() {
    let h = new_init_harness("memory", 0, None, "", |_, _| {});
    let (ctx, cancel) = Context::background().with_cancel();
    let init = h.init_request_by("viewer", ctx, 0);
    let run = h.run(0);
    h.wait_for("the init to wait", || h.init_waiters_of(&run) == 1);
    assert_eq!(h.m.release("viewer"), 0);
    cancel.cancel();
    h.want_init_err(init, &crate::error::CONTEXT_CANCELED);
    assert_eq!(h.wait_end_id(1).reason, REASON_RELEASED);
    h.finish();
}

/// At the cap, a run that nobody asked for a segment gives its place to another
/// film. One whose init a viewer waits for does not.
#[test]
fn an_init_run_at_the_process_cap() {
    let h = new_init_harness("memory", 0, None, "", |cfg, _| cfg.max_concurrent = 1);
    let init = h.init_request_by("one", Context::background(), 0);
    let run = h.run(0);
    h.wait_for("the init to wait", || h.init_waiters_of(&run) == 1);
    let other = || h.request_by("two", Context::background(), test_key("other"), 0);
    h.want_err(other(), &ERR_BUSY);
    run.upload_init("INIT");
    h.want_init(init, "INIT");
    let segment = other();
    h.run(1).emit(0);
    assert_eq!(h.body(segment), "run2:0");
    assert_eq!(h.wait_end_id(1).reason, REASON_SEEK);
    h.finish();
}

/// ffmpeg asks a source that answers nothing again and again.
#[test]
fn a_conversion_that_waits_for_its_source_ends_the_wait() {
    let h = impatient(test_key("item-1"));
    let data = Arc::new(vec![7u8; 64]);
    let down = Arc::new(AtomicBool::new(true));
    let request = h.request_source(0, &data, 32..64, &down);
    let run = h.run(0);
    let started = std::time::Instant::now();
    while started.elapsed() < PATIENCE * 2 {
        run.file.read_at(&mut [0u8; 32], 32);
        std::thread::sleep(PATIENCE / 10);
    }
    h.want_err(request, &ERR_TIMEOUT);
    h.finish();
}

/// Requests without a viewer name can be several people, so none of their seeks
/// ends a run.
#[test]
fn a_seek_without_a_viewer_name_ends_no_run() {
    let h = Harness::new("memory", None);
    h.watch("", h.key.clone(), 0);
    h.watch("", h.key.clone(), 40);
    assert!(!h.stopping(0));
    h.finish();
}

/// With a cap on processes, a seek takes the place of the viewer's own run.
#[test]
fn a_seek_at_the_process_cap_replaces_the_viewers_run() {
    let h = Harness::with("memory", None, |cfg, _| cfg.max_concurrent = 1);
    h.watch("viewer", h.key.clone(), 0);
    h.watch("viewer", h.key.clone(), 40);
    assert_eq!(h.wait_end_id(1).reason, REASON_SEEK);
    h.finish();
}

/// A manager with a probed software cost: 4K HDR takes 1.2 s of work for a
/// second of film at its own height and 0.6 s at 1080p.
fn paced() -> Harness {
    Harness::with("memory", None, |cfg, _| {
        let mp = 24.0 * pace::megapixels(3840, 2160);
        let rates = pace::Rates::fit(mp, (mp, 1.2), (mp / 4.0, 0.6));
        cfg.policy_base = Some(Arc::new(move || policy::Input {
            software_costs: pace::Costs::from([("zscale".to_string(), rates)]),
            ..Default::default()
        }));
        cfg.policy = Some(Arc::new(|input: &policy::Input| policy::Decision {
            tone_map: if input.source.hdr { "zscale" } else { "" }.into(),
            ..Default::default()
        }));
    })
}

fn film(id: &str, height: i64) -> StreamKey {
    let mut key = test_key(id);
    key.spec.max_height = height;
    key.hdr = true;
    key.src_width = 3840;
    key.src_height = 2160;
    key.fps = 24.0;
    key
}

fn assert_speed(h: &Harness, key: &StreamKey, want: f64) {
    let crate::api::Speed::Times(got) = h.m.expected_speed(key) else {
        panic!("no speed");
    };
    assert!((got - want).abs() < 1e-3, "got {got}, want {want}");
}

#[test]
fn the_expected_speed_follows_the_conversions_that_run() {
    let h = paced();
    assert_speed(&h, &film("A", 0), 1.0 / 1.2);
    assert_speed(&h, &film("A", 1080), 1.0 / 0.6);
    // A source the probe did not measure has no answer.
    assert_eq!(
        h.m.expected_speed(&test_key("sdr")),
        crate::api::Speed::NotMeasured
    );

    let run = h.watch("one", film("A", 1080), 0);
    // Another film gets what the first conversion leaves; the same film is a
    // viewer who changes the quality, and its old conversion ends.
    assert_speed(&h, &film("B", 1080), 0.4 / 0.6);
    assert_speed(&h, &film("A", 1080), 1.0 / 0.6);

    // This film takes 3 s for a segment of 4 s, not the 2.4 s of the sample.
    h.clock.add(Duration::from_secs(3));
    run.emit(1);
    assert_speed(&h, &film("A", 1080), 4.0 / 3.0);
    assert_speed(&h, &film("A", 0), 1.0 / 1.5);
    h.finish();
}

/// Two conversions at once slow each other, and an on-demand source waits for
/// its download: neither shows what a conversion costs.
#[test]
fn only_a_conversion_alone_on_a_local_file_is_measured() {
    let h = paced();
    let one = h.watch("one", film("A", 1080), 0);
    h.watch("two", film("B", 1080), 0);
    h.clock.add(Duration::from_secs(8));
    one.emit(1);
    assert_speed(&h, &film("A", 1080), 0.4 / 0.6);
    h.finish();

    let h = paced();
    h.on_demand.store(true, Ordering::SeqCst);
    let run = h.watch("one", film("A", 1080), 0);
    h.clock.add(Duration::from_secs(8));
    run.emit(1);
    assert_speed(&h, &film("A", 1080), 1.0 / 0.6);
    h.finish();
}

/// An encoder is pinned for the life of a stream, so none is chosen before the
/// policy knows what the host can do: a player that outlived a restart asks for
/// segments before that.
#[test]
fn no_encoder_is_pinned_before_the_host_is_tested() {
    let tested = Arc::new(AtomicBool::new(false));
    let answer = tested.clone();
    let h = Harness::with("memory", None, move |cfg, _| {
        cfg.wait_tested = Some(Arc::new(move |_, _| {
            (!answer.load(Ordering::SeqCst)).then_some(crate::api::FfmpegTest::Encoders)
        }));
        cfg.policy_base = Some(Arc::new(policy::Input::default));
        cfg.policy = Some(Arc::new(|_: &policy::Input| policy::Decision::default()));
    });
    let key = test_key("A");
    let err = h.m.test_pin(key.clone()).expect_err("not known yet");
    assert_eq!(untested_part(&err), Some(crate::api::FfmpegTest::Encoders));
    tested.store(true, Ordering::SeqCst);
    h.m.test_pin(key).expect("a pin");
    h.finish();
}

/// A lower limit of the cost is an upper limit of the speed, also when it is
/// the cost of the conversion beside this one.
#[test]
fn a_host_too_slow_to_measure_has_a_top_speed() {
    let h = Harness::with("memory", None, |cfg, _| {
        let mp = 24.0 * pace::megapixels(3840, 2160);
        let rates = pace::Rates {
            at_least: true,
            ..pace::Rates::fit(mp, (mp, 5.0), (mp / 4.0, 2.0))
        };
        cfg.policy_base = Some(Arc::new(move || policy::Input {
            software_costs: pace::Costs::from([(String::new(), rates)]),
            ..Default::default()
        }));
        cfg.policy = Some(Arc::new(|_: &policy::Input| policy::Decision::default()));
    });
    let crate::api::Speed::AtMost(speed) = h.m.expected_speed(&film("A", 0)) else {
        panic!("no limit");
    };
    assert!((speed - 0.2).abs() < 1e-3, "{speed}");
    h.finish();
}

/// `viewer` asks for the segments `ks` one after the other, and the run takes
/// `each` for one.
fn play(h: &Harness, run: &FakeRun, key: &StreamKey, ks: std::ops::Range<i64>, each: Duration) {
    for k in ks {
        let rx = h.request_by("one", Context::background(), key.clone(), k);
        h.wait_for("the request", || h.waiters_of(run) == 1);
        h.clock.add(each);
        run.emit(k);
        h.body(rx);
    }
}

/// The time of an on-demand conversion holds its download, so the conversion
/// alone takes this or less. A minute of film that is quicker than the figure
/// raises the quality, also at another height.
#[test]
fn an_on_demand_film_that_is_quick_raises_the_expected_speed() {
    let h = paced();
    h.on_demand.store(true, Ordering::SeqCst);
    let low = film("A", 480);
    let run = h.watch("one", low.clone(), 0);
    let crate::api::Speed::Times(before) = h.m.expected_speed(&low) else {
        panic!("no speed");
    };
    // Four times as fast as the figure. The first segment is not measured.
    let each = Duration::from_secs_f64(4.0 / (4.0 * before));
    play(&h, &run, &low, 1..15, each);
    assert_speed(&h, &film("A", 1080), 1.0 / 0.6);
    play(&h, &run, &low, 15..16, each);
    assert_speed(&h, &low, 4.0 * before);
    assert_speed(&h, &film("A", 1080), 4.0 / 0.6);
    h.finish();
}

/// One cheap scene (black frames, a logo) says nothing about the film.
#[test]
fn one_cheap_on_demand_segment_changes_nothing() {
    let h = paced();
    h.on_demand.store(true, Ordering::SeqCst);
    let key = film("A", 1080);
    let run = h.watch("one", key.clone(), 0);
    play(&h, &run, &key, 1..2, Duration::from_millis(100));
    assert_speed(&h, &key, 1.0 / 0.6);
    // In a minute of film it counts for its share.
    play(&h, &run, &key, 2..31, Duration::from_millis(2400));
    let crate::api::Speed::Times(speed) = h.m.expected_speed(&key) else {
        panic!("no speed");
    };
    assert!(speed < 1.05 / 0.6, "{speed}");
    h.finish();
}

#[test]
fn a_slow_download_lowers_nothing() {
    let h = paced();
    h.on_demand.store(true, Ordering::SeqCst);
    let key = film("A", 1080);
    let run = h.watch("one", key.clone(), 0);
    play(&h, &run, &key, 1..31, Duration::from_secs(20));
    assert_speed(&h, &key, 1.0 / 0.6);
    assert_speed(&h, &film("A", 0), 1.0 / 1.2);
    h.finish();
}

/// A run that worked beside this one for a part of the segment, and is gone or
/// paused when the segment ends, took its time all the same.
#[test]
fn a_run_that_left_before_the_segment_ended_was_beside_it() {
    let h = paced();
    let key = film("A", 1080);
    let one = h.watch("one", key.clone(), 0);
    h.watch("two", film("B", 1080), 0);
    h.clock.add(Duration::from_secs(7));
    assert_eq!(h.m.release("two"), 1);
    h.wait_end("B");
    h.clock.add(Duration::from_secs(1));
    one.emit(1);
    assert_speed(&h, &key, 1.0 / 0.6);
    // The next one is alone from its start to its end.
    h.clock.add(Duration::from_secs(3));
    one.emit(2);
    assert_speed(&h, &key, 4.0 / 3.0);
    h.finish();
}

/// A segment that waited for the next one, because the source failed a read, is
/// stored together with it. Neither time is the time of one segment.
#[test]
fn a_segment_that_was_held_back_is_not_measured() {
    let mut h = paced();
    h.key = film("A", 1080);
    let data = Arc::new(vec![7u8; 64]);
    let down = Arc::new(AtomicBool::new(false));
    let request = h.request_source(0, &data, 32..64, &down);
    let run = h.run(0);
    run.emit(0);
    h.body(request);
    down.store(true, Ordering::SeqCst);
    run.file.read_at(&mut [0u8; 32], 32);
    h.clock.add(Duration::from_millis(2400));
    run.emit(1);
    down.store(false, Ordering::SeqCst);
    run.file.read_at(&mut [0u8; 32], 32);
    h.clock.add(Duration::from_millis(2400));
    run.emit(2);
    assert_speed(&h, &h.key, 1.0 / 0.6);
    h.finish();
}

/// How ffmpeg ends by itself: with an exit status and its reason.
fn gives_up(h: &Harness, run: usize, stderr: &str) {
    let end = Error::value("exit status 234", proc::ExitError::exited());
    h.proc_of(&h.run(run)).finish(Some(end), stderr);
}

const REFUSES: &str = "[libx264 @ 0x1] height not divisible by 2 (720x405)";

/// Asks for segment 4 as "anna", whose first two runs end as `ends` does.
/// Returns whether she is refused.
fn refused_after(ends: impl Fn(&Harness, usize)) -> bool {
    let h = Harness::new("memory", None);
    let asked = h.request_by("anna", Context::background(), test_key("A"), 4);
    ends(&h, 0);
    let mut answer = None;
    while answer.is_none() && h.reg.count() < 2 {
        answer = asked.recv_timeout(Duration::from_millis(5)).ok();
    }
    if h.reg.count() > 1 {
        ends(&h, 1);
    }
    let answer = answer.unwrap_or_else(|| asked.recv().unwrap());
    let err = answer.err().unwrap();
    assert!(err.is(&ERR_ENCODER), "{}", err.message());
    let refused = err.is(&ERR_REFUSED);
    assert_eq!(h.m.refusal("anna").is_some(), refused);
    assert!(h.m.refusal("ben").is_none());
    h.finish();
    refused
}

#[test]
fn only_ffmpegs_own_word_on_the_film_refuses_it() {
    assert!(refused_after(|h, run| gives_up(h, run, REFUSES)));
    // The machine had no memory left.
    assert!(!refused_after(|h, run| gives_up(
        h,
        run,
        "[libx264 @ 0x1] x264_malloc failed\nCannot allocate memory"
    )));
    // Something killed it.
    assert!(!refused_after(|h, run| {
        let end = Error::value("signal: killed", proc::ExitError::killed_by(9));
        h.proc_of(&h.run(run)).finish(Some(end), REFUSES);
    }));
    // The second run fails for another reason.
    assert!(!refused_after(|h, run| gives_up(
        h,
        run,
        [REFUSES, "No space left on device"][run]
    )));
}

#[test]
fn a_bad_place_does_not_refuse_the_film() {
    let h = Harness::new("memory", None);
    let asked = h.request_by("anna", Context::background(), test_key("A"), 4);
    gives_up(&h, 0, REFUSES);
    // The run that checks begins at the start of the film.
    let check = h.run(1);
    assert_eq!(h.start_events()[1].start_segment, 1);
    check.emit(0);
    let err = asked.recv().unwrap().err().unwrap();
    assert!(err.is(&ERR_ENCODER) && !err.is(&ERR_REFUSED));
    // Now that a part of it was made, no failure refuses it.
    h.clock.add(FAILURE_MEMO);
    let asked = h.request_by("anna", Context::background(), test_key("A"), 60);
    gives_up(&h, 2, REFUSES);
    assert!(!asked.recv().unwrap().err().unwrap().is(&ERR_REFUSED));
    h.finish();
}

#[test]
fn a_film_that_was_converted_before_is_not_tested_again() {
    let h = Harness::new("memory", None);
    let asked = h.request_by("anna", Context::background(), test_key("A"), 4);
    h.run(0).emit(4);
    asked.recv().unwrap().unwrap();
    let asked = h.request_by("anna", Context::background(), test_key("A"), 60);
    gives_up(&h, 1, REFUSES);
    // No second run: its failure would refuse a film that plays.
    let answer = asked.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!answer.err().unwrap().is(&ERR_REFUSED));
    h.finish();
}

#[test]
fn a_refusal_outlives_the_reaper_and_ends_with_the_viewer() {
    let h = Harness::new("memory", None);
    let asked = h.request_by("anna", Context::background(), test_key("A"), 0);
    gives_up(&h, 0, REFUSES);
    gives_up(&h, 1, REFUSES);
    assert!(asked.recv().unwrap().err().unwrap().is(&ERR_REFUSED));
    h.clock.add(REFUSAL_KEPT - Duration::from_secs(1));
    h.m.reap();
    assert!(h.m.refusal("anna").is_some());
    h.clock.add(REFUSAL_KEPT - Duration::from_secs(1));
    h.m.reap();
    assert!(h.m.refusal("anna").is_some(), "each request keeps it");
    h.m.release("anna");
    assert!(h.m.refusal("anna").is_none());
    h.finish();
}
