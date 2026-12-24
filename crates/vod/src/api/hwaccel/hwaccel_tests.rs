//! Ports of hwaccel_test.go: the probe report, the policy inputs and the live
//! settings, with the Go fake runner and grid.
use super::*;
use crate::context::Context;
use crate::transcode::ffargs;
use crate::transcode::hw;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

fn vt_info() -> ffargs::Info {
    ffargs::Info {
        encoders: HashSet::from(["h264_videotoolbox".into()]),
        ..Default::default()
    }
}

fn hevc_info() -> ffargs::Info {
    ffargs::Info {
        encoders: HashSet::from(["h264_videotoolbox".into(), "hevc_videotoolbox".into()]),
        ..Default::default()
    }
}

fn ok_run(_: &Context, _: &[String]) -> (String, Option<crate::error::Error>) {
    (String::new(), None)
}

fn ok_grid(_: &Context, _: &str, _: u64, _: i64) -> crate::error::Result<()> {
    Ok(())
}

fn config() -> hw::Config {
    hw::Config {
        ffmpeg: "ffmpeg".into(),
        run: Some(Arc::new(ok_run)),
        grid: Some(Arc::new(ok_grid)),
        ..Default::default()
    }
}

fn run_state(mode: &str, goos: &str, info: ffargs::Info, run: hw::Runner) -> Arc<HWState> {
    let state = HWState::test_state(
        mode,
        goos,
        info,
        hw::Config {
            ffmpeg: "ffmpeg".into(),
            run: Some(run),
            grid: Some(Arc::new(ok_grid)),
            ..Default::default()
        },
    );
    state.run_once(&Context::background());
    state
}

#[test]
fn validate_hw_accel_and_options() {
    for accel in ["", HW_ACCEL_NONE, HW_ACCEL_SMART, "videotoolbox"] {
        crate::api::engine::validate_transcode(&crate::api::engine::TranscodeOptions {
            hw_accel: accel.into(),
            ..Default::default()
        })
        .unwrap_or_else(|error| panic!("{accel}: {error}"));
    }
    for bad in [
        crate::api::engine::TranscodeOptions {
            hw_accel: "cuda9000".into(),
            ..Default::default()
        },
        crate::api::engine::TranscodeOptions {
            hw_decode: "maybe".into(),
            ..Default::default()
        },
        crate::api::engine::TranscodeOptions {
            hw_prefer: "turbo".into(),
            ..Default::default()
        },
        crate::api::engine::TranscodeOptions {
            hw_max_sessions: -1,
            ..Default::default()
        },
    ] {
        assert!(
            crate::api::engine::validate_transcode(&bad).is_err(),
            "{bad:?} accepted"
        );
    }
    crate::api::engine::validate_transcode(&crate::api::engine::TranscodeOptions {
        hw_prefer: "speed".into(),
        hw_max_sessions: 3,
        ..Default::default()
    })
    .unwrap();
}

/// HDR to SDR needs no hardware: with hardware encoding off, a passing software
/// tone-map chain (zscale) still lets HDR sources be transcoded, and a chain that
/// only a hardware backend passed does not, because that backend is never used.
#[test]
fn hw_state_off_still_tone_maps_in_software() {
    for mode in ["", HW_ACCEL_NONE] {
        let state = HWState::test_state(mode, "darwin", vt_info(), config());
        state.set_tone_maps(HashMap::new());
        assert!(!state.tone_map_any(), "mode {mode}: no chain passed");

        state.set_tone_maps(HashMap::from([(
            "videotoolbox".to_string(),
            ffargs::TONE_MAP_VT.to_string(),
        )]));
        assert!(
            !state.tone_map_any(),
            "mode {mode}: a hardware-only chain counted while hardware is off"
        );

        state.set_tone_maps(HashMap::from([(
            "software".to_string(),
            ffargs::TONE_MAP_ZSCALE.to_string(),
        )]));
        assert!(
            state.tone_map_any(),
            "mode {mode}: the software chain passed but HDR is refused"
        );
    }
}

/// Settings change while the engine runs: with the probe already done,
/// switching the backend, the preference or the session cap needs no new probe.
#[test]
fn hw_state_configure_live() {
    let state = HWState::test_state(
        HW_ACCEL_NONE,
        "darwin",
        hevc_info(),
        hw::Config {
            ffmpeg: "ffmpeg".into(),
            run: Some(Arc::new(ok_run)),
            grid: Some(Arc::new(ok_grid)),
            ..Default::default()
        },
    );
    state.run_once(&Context::background());
    assert_eq!(state.active(), ffargs::BACKEND_SOFTWARE);
    state.configure(&HWSettings {
        accel: ffargs::BACKEND_VIDEOTOOLBOX.into(),
        prefer: "efficiency".into(),
        max_sessions: 3,
        decode: "on".into(),
        device: String::new(),
    });
    assert_eq!(state.active(), ffargs::BACKEND_VIDEOTOOLBOX);
    assert!(!state.codecs().is_empty());
    state.configure(&HWSettings {
        accel: ffargs::BACKEND_VIDEOTOOLBOX.into(),
        prefer: "speed".into(),
        max_sessions: 3,
        decode: "on".into(),
        device: String::new(),
    });
    let input = state.policy_base();
    assert_eq!(input.prefer, "speed");
    assert_eq!(input.max_sessions, 3);
    assert!(input.decode);
    state.configure(&HWSettings {
        accel: HW_ACCEL_NONE.into(),
        ..Default::default()
    });
    assert_eq!(state.active(), ffargs::BACKEND_SOFTWARE);
    assert!(state.codecs().is_empty());
    state.close();
}

/// What the admin sees when a GPU cannot be used: a row for each backend that
/// was tried, with its device and why it failed, and a row for a GPU that no
/// backend is for.
#[test]
fn every_gpu_is_in_the_report() {
    let dir = tempfile::tempdir().unwrap();
    for (node, vendor) in [
        ("renderD128", "0x8086"),
        ("renderD129", "0x1002"),
        ("renderD130", "0x1af4"),
    ] {
        let sys = dir.path().join(format!("sys/class/drm/{node}/device"));
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("vendor"), vendor).unwrap();
        std::fs::create_dir_all(dir.path().join("dev/dri")).unwrap();
        std::fs::write(dir.path().join("dev/dri").join(node), "").unwrap();
    }
    let state = HWState::test_state_on(
        hw::HostFs::at(dir.path()),
        HW_ACCEL_NONE,
        "linux",
        ffargs::Info {
            encoders: HashSet::from(["h264_vaapi".into()]),
            ..Default::default()
        },
        hw::Config {
            run: Some(Arc::new(|_: &Context, argv: &[String]| {
                if argv.iter().any(|a| a == "vaapi=hw:/dev/dri/renderD129") {
                    let text = "/dev/dri/renderD129: Permission denied";
                    return (text.into(), Some(crate::error::Error::new("exit 1")));
                }
                (String::new(), None)
            })),
            ..config()
        },
    );
    state.run_once(&Context::background());
    let rows: Vec<String> = state
        .report()
        .iter()
        .map(|r| format!("{} {} {} {}", r.name, r.device, r.usable, r.reason))
        .collect();
    assert_eq!(
        rows,
        [
            "gpu /dev/dri/renderD130 false no_backend",
            "qsv /dev/dri/renderD128 false encoder_missing",
            "vaapi /dev/dri/renderD128 true ",
            "vaapi /dev/dri/renderD129 false permission_denied",
            "software  true ",
        ]
    );
    state.close();
}

/// An HDR source with burned-in subtitles is encoded on the GPU with the first
/// software-frame chain that works together with that encoder, while the same
/// source without them keeps the GPU's own chain. When no chain works with the
/// encoder, the burn-in is encoded in software.
#[test]
fn hdr_burn_in_uses_a_chain_that_was_proven_with_the_encoder() {
    // The last two columns: the same for a source that needs its Dolby Vision
    // RPU applied, which zscale does not do.
    for (broken, want_backend, want_chain, dovi_backend, dovi_chain) in [
        (&["libplacebo"][..], "qsv", "zscale", "qsv", "tonemapx"),
        (&[][..], "qsv", "libplacebo", "qsv", "libplacebo"),
        (
            &["libplacebo", "zscale", "tonemapx"][..],
            "",
            "libplacebo",
            "",
            "libplacebo",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("dev/dri/renderD128", ""),
            ("sys/class/drm/renderD128/device/vendor", "0x8086"),
        ] {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        // ffmpeg stand-in: every graph works, except a broken chain together
        // with the QSV encoder; a tone map moves the mean luma.
        let run = move |_: &Context, argv: &[String]| {
            let line = argv.join(" ");
            if line.contains("overlay=") && broken.iter().any(|b| line.contains(b)) {
                return (String::new(), Some(crate::error::Error::new("exit 1")));
            }
            if let Some((_, file)) = line.split_once("file=") {
                let file = file.split(' ').next().unwrap();
                let luma = if line.contains("-vf format=yuv420p,signalstats") {
                    60
                } else {
                    120
                };
                let _ = std::fs::write(file, format!("lavfi.signalstats.YAVG={luma}\n"));
            }
            (String::new(), None)
        };
        let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect();
        let state = HWState::test_state_on(
            hw::HostFs::at(dir.path()),
            "qsv",
            "linux",
            ffargs::Info {
                encoders: names(&["h264_qsv"]),
                filters: names(&["libplacebo", "zscale", "tonemap", "tonemapx", "vpp_qsv"]),
                ..Default::default()
            },
            hw::Config {
                run: Some(Arc::new(run)),
                ..config()
            },
        );
        state.run_once(&Context::background());
        let mut input = state.policy_base();
        input.source.hdr = true;
        let plain = policy::choose(&input);
        assert_eq!(
            (&*plain.profile.backend, &*plain.tone_map),
            ("qsv", "vpp_qsv")
        );
        input.burn = true;
        let burn = policy::choose(&input);
        assert_eq!(
            (&*burn.profile.backend, &*burn.tone_map),
            (want_backend, want_chain),
            "broken: {broken:?}"
        );
        input.source.dovi = true;
        for burn in [false, true] {
            input.burn = burn;
            let dovi = policy::choose(&input);
            assert_eq!(
                (&*dovi.profile.backend, &*dovi.tone_map),
                (dovi_backend, dovi_chain),
                "broken: {broken:?}, burn-in: {burn}"
            );
        }
        assert!(state.dovi_tone_map_any());
        state.close();
    }
}

/// The probe times a 4K HDR conversion with each software chain, so that the
/// policy knows what one costs here. The runner stands in for a slow server.
#[test]
fn the_probe_measures_what_a_4k_hdr_conversion_costs() {
    let state = run_state(
        HW_ACCEL_NONE,
        "linux",
        ffargs::Info {
            filters: HashSet::from(["zscale".into(), "tonemap".into()]),
            ..Default::default()
        },
        Arc::new(|_: &Context, argv: &[String]| {
            // The tone-map probe wants a brighter picture than without the chain.
            let line = argv.join(" ");
            if let Some((_, file)) = line.split_once("file=") {
                let file = file.split(' ').next().unwrap();
                let plain = line.contains("-vf format=yuv420p,signalstats");
                let luma = if plain { 60 } else { 120 };
                let _ = std::fs::write(file, format!("lavfi.signalstats.YAVG={luma}\n"));
            }
            let has = |text: &str| argv.iter().any(|a| a.contains(text));
            if has("sample.mkv") && !has("lavfi") {
                let long = has("2.000");
                let ms = match (has("h=480"), long) {
                    (_, false) => 10,
                    (true, true) => 60,
                    (false, true) => 200,
                };
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            (String::new(), None)
        }),
    );
    let costs = state.policy_base().software_costs;
    let rates = costs.get("").expect("the cost without a tone map");
    assert!(rates.picture > 0.0, "{rates:?}");
    assert!(costs.contains_key("zscale"), "{costs:?}");
    state.close();
}

/// A state whose probe waits in its first ffmpeg run until the sender of the
/// answer speaks.
fn held_state(mode: &str) -> (Arc<HWState>, std::sync::mpsc::Sender<()>) {
    let (open, gate) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let state = HWState::test_state(
        mode,
        "darwin",
        vt_info(),
        hw::Config {
            run: Some(Arc::new(move |_: &Context, _: &[String]| {
                // A closed channel lets every run through.
                let _ = gate.lock().unwrap().recv();
                (String::new(), None)
            })),
            grid: Some(Arc::new(ok_grid)),
            ..config()
        },
    );
    state.probe_once();
    (state, open)
}

fn soon() -> Instant {
    Instant::now() + std::time::Duration::from_millis(20)
}

fn later() -> Instant {
    Instant::now() + std::time::Duration::from_secs(60)
}

/// Before the first probe has finished the abilities are not known, and a wait
/// ends with the probe.
#[test]
fn an_unfinished_probe_is_not_an_answer() {
    let (state, open) = held_state("smart");
    assert!(state.untested_for(false));
    assert!(!state.wait_tested(FfmpegTest::Abilities, soon()));
    let waiter = {
        let state = state.clone();
        thread::spawn(move || state.wait_tested(FfmpegTest::Abilities, later()))
    };
    drop(open);
    assert!(waiter.join().unwrap());
    assert!(!state.untested_for(true));
    assert_eq!(state.active(), "videotoolbox");
    // No conversion could be timed here, which ends the wait for it too.
    assert!(state.wait_tested(FfmpegTest::Pace, later()));
    assert!(!state.policy_base().measuring_costs);

    // A new probe leaves the last answer in place.
    state.configure(&HWSettings {
        accel: "smart".into(),
        device: "other".into(),
        ..Default::default()
    });
    assert!(!state.untested_for(true));
    state.close();
}

/// With hardware off only the tone map of an HDR source is a question.
#[test]
fn hardware_off_leaves_only_hdr_untested() {
    let (state, open) = held_state("none");
    assert!(!state.untested_for(false));
    assert!(state.untested_for(true));
    drop(open);
    state.close();
}

/// A probe that dies answers with what it found, and a close ends every wait.
#[test]
fn nobody_waits_for_a_probe_that_is_gone() {
    let state = HWState::test_state(
        "smart",
        "darwin",
        vt_info(),
        hw::Config {
            run: Some(Arc::new(|_: &Context, _: &[String]| {
                panic!("the runner died")
            })),
            grid: Some(Arc::new(ok_grid)),
            ..config()
        },
    );
    state.probe_once();
    assert!(state.wait_tested(FfmpegTest::Pace, later()));
    assert!(!state.tone_map_any());

    let (state, open) = held_state("smart");
    let waiter = {
        let state = state.clone();
        thread::spawn(move || state.wait_tested(FfmpegTest::Abilities, later()))
    };
    let closer = {
        let state = state.clone();
        thread::spawn(move || state.close())
    };
    assert!(!waiter.join().unwrap());
    drop(open);
    closer.join().unwrap();
}
