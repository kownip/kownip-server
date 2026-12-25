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
