//! The pace probe against an ffmpeg that takes a known time for each frame.
use super::*;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

/// An ffmpeg (a shell script) that converts ten frames in `ten` seconds.
struct Host {
    ten: &'static str,
    /// The frames of the clip it writes.
    clip: i64,
    /// A conversion ends after this many frames, without an error.
    ends_after: i64,
    limit: Duration,
    /// Every second conversion starts half a second late, as on a host that is
    /// busy for a moment.
    late: bool,
}

impl Default for Host {
    fn default() -> Host {
        Host {
            ten: "0.1",
            clip: 48,
            ends_after: 480,
            limit: Duration::from_secs(20),
            late: false,
        }
    }
}

impl Host {
    /// What the probe finds out about conversions without a tone map.
    fn measure(&self) -> Option<pace::Rates> {
        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = dir.path().join("ffmpeg");
        // A conversion reads `-t` seconds at 24 frames.
        let script = format!(
            r#"#!/bin/sh
case " $* " in
*libx265*) echo frame={clip}; exit;;
*sample.mkv*) ;;
*) exit;;
esac
echo run >> {calls:?}
[ $(( $(wc -l < {calls:?}) % 2 )) = 0 ] && sleep {late}
while [ "$1" != -t ]; do shift; done
frames=$(echo "$2" | awk '{{ print int($1 * 24 + 0.5) }}')
[ "$frames" -gt {ends_after} ] && frames={ends_after}
done=0
while [ $done -lt $frames ]; do
  sleep {ten}
  done=$((done + 10))
  [ $done -gt $frames ] && done=$frames
  echo frame=$done
done
"#,
            clip = self.clip,
            calls = dir.path().join("calls"),
            ends_after = self.ends_after,
            ten = self.ten,
            late = if self.late { "0.5" } else { "0" },
        );
        std::fs::write(&ffmpeg, script).unwrap();
        std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state = HWState::test_state(
            HW_ACCEL_NONE,
            "linux",
            ffargs::Info::default(),
            hw::Config {
                ffmpeg: ffmpeg.to_string_lossy().into_owned(),
                timeout: self.limit,
                ..Default::default()
            },
        );
        state.run_once(&Context::background());
        let costs = state.policy_base().software_costs;
        state.close();
        costs.get("").copied()
    }
}

/// How many times faster than real time a 4K film is converted at its height.
fn speed(rates: pace::Rates) -> f64 {
    let pixels = pace::megapixels(3840, 2160);
    1.0 / (24.0 * pixels * (rates.source + rates.picture))
}

/// 100 frames a second is 4.2 times real time, whatever happens before the
/// first frame.
#[test]
fn a_late_start_does_not_change_the_pace() {
    let host = Host {
        late: true,
        ..Default::default()
    };
    let rates = host.measure().expect("a pace");
    let speed = speed(rates);
    // The script can only be slower than its sleeps.
    assert!((1.5..4.4).contains(&speed), "{speed} times real time");
    assert!(!rates.at_least);
}

#[test]
fn a_clip_that_was_cut_short_is_not_used() {
    let host = Host {
        clip: 20,
        ..Default::default()
    };
    assert_eq!(host.measure(), None);
}

/// Without an error, but with too few frames to say anything.
#[test]
fn a_conversion_that_ends_early_is_not_a_pace() {
    let host = Host {
        ends_after: 20,
        ..Default::default()
    };
    assert_eq!(host.measure(), None);
}

/// A host that finishes no conversion in the time it has is slow, not unknown.
#[test]
fn a_host_too_slow_to_measure_has_a_lower_limit() {
    let host = Host {
        ten: "1",
        limit: Duration::from_millis(1800),
        ..Default::default()
    };
    let rates = host.measure().expect("a limit");
    assert!(rates.at_least, "{rates:?}");
    assert!(speed(rates) < 1.2, "{} times real time", speed(rates));
    // Not one frame.
    let host = Host {
        ten: "60",
        limit: Duration::from_millis(1800),
        ..Default::default()
    };
    assert!(host.measure().expect("a limit").at_least);
}

/// A host whose ffmpeg takes half the time for a frame when the file `busy` is
/// gone, and says in a pipe when it begins a conversion.
struct SharedHost {
    dir: tempfile::TempDir,
    hw: Arc<HWState>,
    begun: std::io::BufReader<std::fs::File>,
    log: std::sync::mpsc::Receiver<String>,
}

const SOON: Duration = Duration::from_secs(60);
const AGAIN: &str = "is measured again";

impl SharedHost {
    fn new() -> SharedHost {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        let made = std::process::Command::new("mkfifo")
            .arg(path("begun"))
            .status();
        assert!(made.unwrap().success());
        let script = format!(
            r#"#!/bin/sh
case " $* " in
*libx265*) echo frame=48; exit;;
*sample.mkv*) ;;
*) exit;;
esac
echo run > {begun:?}
done=0
while [ $done -lt 480 ]; do
  sleep 0.1
  [ -e {busy:?} ] && sleep 0.1
  done=$((done + 10))
  echo frame=$done
done
"#,
            begun = path("begun"),
            busy = path("busy"),
        );
        let ffmpeg = path("ffmpeg");
        std::fs::write(&ffmpeg, script).unwrap();
        std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Open for both, so that neither end waits for the other to open it.
        let begun = std::fs::File::options()
            .read(true)
            .write(true)
            .open(path("begun"));
        let mut hw = HWState::test_state(
            HW_ACCEL_NONE,
            "linux",
            ffargs::Info::default(),
            hw::Config {
                ffmpeg: ffmpeg.to_string_lossy().into_owned(),
                ..Default::default()
            },
        );
        let (tx, log) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        Arc::get_mut(&mut hw).unwrap().logger =
            Some(Logger::new(Arc::new(move |_, line: &str| {
                let _ = tx.lock().unwrap().send(line.to_string());
            })));
        SharedHost {
            dir,
            hw,
            begun: std::io::BufReader::new(begun.unwrap()),
            log,
        }
    }
    /// A conversion runs, and slows every other one.
    fn convert(&self) -> crate::transcode::machine::Turn {
        std::fs::write(self.dir.path().join("busy"), "").unwrap();
        self.hw.machine().run()
    }
    fn end(&self, run: crate::transcode::machine::Turn) {
        std::fs::remove_file(self.dir.path().join("busy")).unwrap();
        drop(run);
    }
    /// Waits for a line of the log with `text`.
    fn logged(&self, text: &str) -> String {
        loop {
            let line = self.log.recv_timeout(SOON).expect(text);
            if line.contains(text) {
                return line;
            }
        }
    }
    /// Waits for the start of a conversion of the test.
    fn began(&mut self) {
        use std::io::BufRead;
        self.begun.read_line(&mut String::new()).unwrap();
    }
    /// Waits for the answer that playback waits for.
    fn tested(&self) -> pace::Rates {
        assert!(self.hw.wait_tested(FfmpegTest::Pace, Instant::now() + SOON));
        self.rates().expect("a figure")
    }
    fn rates(&self) -> Option<pace::Rates> {
        self.hw.policy_base().software_costs.get("").copied()
    }
}

/// The first test ends beside a conversion, so nobody waits longer for it, and
/// its figure counts until there is a better one.
#[test]
fn a_figure_from_a_busy_machine_is_measured_again_when_it_is_quiet() {
    let host = SharedHost::new();
    let run = host.convert();
    host.hw.probe_once();
    let busy = host.tested();
    assert!(busy.shared);
    assert!(!host.hw.policy_base().measuring_costs);
    host.logged("shared=true");
    host.logged(AGAIN);
    // Playback uses it as any other figure.
    let work = pace::Work {
        codec: ffargs::CODEC_H264.into(),
        src_width: 3840,
        src_height: 2160,
        height: 1080,
        ..Default::default()
    };
    let cost = |shared| {
        let rates = pace::Rates { shared, ..busy };
        let costs = pace::Costs::from([(String::new(), rates)]);
        pace::Ledger::default().cost(&work, &costs, std::time::SystemTime::now())
    };
    assert_eq!(cost(true), cost(false));

    host.end(run);
    host.logged("shared=false");
    host.hw.join();
    let quiet = host.rates().unwrap();
    assert!(!quiet.shared);
    assert!(
        speed(quiet) > 1.3 * speed(busy),
        "{} after {}",
        speed(quiet),
        speed(busy)
    );
    host.hw.close();
}

/// A conversion that starts during the first test does not end it, and one that
/// starts during the second test does.
#[test]
fn a_conversion_ends_only_the_test_that_wants_a_quiet_machine() {
    let mut host = SharedHost::new();
    host.hw.probe_once();
    host.began();
    let run = host.convert();
    assert!(host.tested().shared);
    host.began();
    host.logged(AGAIN);
    host.end(run);
    host.began();
    let run = host.convert();
    // It is given up at once, and nothing of it counts.
    host.logged(AGAIN);
    assert!(host.rates().unwrap().shared);
    host.end(run);
    host.logged("shared=false");
    host.hw.join();
    assert!(!host.rates().unwrap().shared);
    host.hw.close();
}

#[test]
fn a_quiet_first_test_is_the_only_one() {
    let host = SharedHost::new();
    host.hw.probe_once();
    host.hw.join();
    assert!(!host.rates().unwrap().shared);
    assert!(!host.log.try_iter().any(|line| line.contains(AGAIN)));

    // New settings test the host again. What the quiet machine said stays.
    let quiet = host.rates();
    let run = host.convert();
    host.hw.probe_once();
    host.logged("shared=true");
    host.hw.join();
    assert_eq!(host.rates(), quiet);
    host.end(run);
    host.hw.close();
}

/// A test that waits for a quiet machine ends with the server, and with the
/// settings it belongs to.
#[test]
fn nothing_waits_for_a_quiet_machine_for_good() {
    let host = SharedHost::new();
    let run = host.convert();
    host.hw.probe_once();
    host.logged(AGAIN);
    let old = host.hw.threads.lock().unwrap().remove(0);
    host.hw.probe_once();
    old.join().unwrap();
    host.logged(AGAIN);
    // The conversion still runs.
    host.hw.close();
    assert!(host.rates().unwrap().shared);
    host.end(run);
}
