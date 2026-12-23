//! Every frame of the separate HLS video fragments is presented when the
//! source presents it, counted from the first video frame.
//!
//! The fragments are read here as ISO/IEC 14496-12 says, the sign of the trun
//! offsets included. ffprobe gives the times of the source, but it cannot read
//! the fragments for this test: it takes every trun offset as signed, also in
//! a version 0 trun, where browsers and hls.js do not.
use super::*;
use crate::source::DirSource;
use std::process::Command;
use std::sync::Arc;

fn run(bin: &str, dir: &std::path::Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new(bin)
        .current_dir(dir)
        .args(["-v", "error"])
        .args(args)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{bin} {args:?}: {error}");
    out.stdout
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

/// The payload of the first box at `path`.
fn child<'a>(mut b: &'a [u8], path: &[&[u8; 4]]) -> &'a [u8] {
    for name in path {
        loop {
            let size = be32(b, 0) as usize;
            if &b[4..8] == *name {
                b = &b[8..size];
                break;
            }
            b = &b[size..];
        }
    }
    b
}

/// The presentation time of each frame of a one-track video fragment, in ticks.
fn presentation_times(fragment: &[u8]) -> Vec<i64> {
    let tfdt = child(fragment, &[b"moof", b"traf", b"tfdt"]);
    let mut dts = match tfdt[0] {
        0 => i64::from(be32(tfdt, 4)),
        _ => i64::from_be_bytes(tfdt[4..12].try_into().unwrap()),
    };
    let trun = child(fragment, &[b"moof", b"traf", b"trun"]);
    assert_eq!(be32(trun, 0) & 0xff_ffff, 0xf01);
    let mut times = Vec::new();
    for sample in trun[12..].as_chunks::<16>().0 {
        let offset = be32(sample, 12);
        times.push(match trun[0] {
            0 => dts + i64::from(offset),
            _ => dts + i64::from(offset as i32),
        });
        dts += i64::from(be32(sample, 0));
    }
    assert_eq!(times.len(), be32(trun, 4) as usize);
    times
}

#[test]
fn every_frame_of_a_video_fragment_is_presented_when_the_source_presents_it() {
    let on_path = |bin| Command::new(bin).arg("-version").output().is_ok();
    if !on_path("ffmpeg") || !on_path("ffprobe") {
        return;
    }
    let _slot = crate::test_support::child_slot();
    let dir = tempfile::tempdir().unwrap();
    // B-frames at 23.976 fps. The first frame's delay is two frames, 7507.5
    // ticks at 90 kHz in both timescales, so it does not rescale exactly.
    for (name, timescale) in [("film.mp4", "24000"), ("bluray.mp4", "96000")] {
        let args = "-y -f lavfi -i testsrc2=s=160x90:r=24000/1001:d=12 -c:v libx264 \
             -preset veryfast -bf 3 -g 50 -sc_threshold 0 -pix_fmt yuv420p -video_track_timescale";
        let mut args: Vec<&str> = args.split_whitespace().collect();
        args.extend([timescale, name]);
        run("ffmpeg", dir.path(), &args);
        let args = "-select_streams v -show_entries packet=pts_time -of csv=p=0";
        let mut args: Vec<&str> = args.split_whitespace().collect();
        args.push(name);
        let packets = String::from_utf8(run("ffprobe", dir.path(), &args)).unwrap();
        let mut source: Vec<f64> = packets
            .split_whitespace()
            .map(|t| t.trim_end_matches(',').parse().unwrap())
            .collect();
        source.sort_by(f64::total_cmp);

        let root = dir.path().to_string_lossy().into_owned();
        let engine = Arc::new(Engine::new(Arc::new(DirSource::new(root)), 4000).unwrap());
        let get = |file: &str| {
            let response = engine.handle_request(&Request {
                method: "GET".into(),
                path: format!("/hlsfmp4/{name}/{file}"),
                ..Default::default()
            });
            assert_eq!(response.status, 200, "{name} {file}");
            response.body
        };
        let playlist = String::from_utf8(get("index-v1.m3u8").to_vec()).unwrap();
        let (mut served, mut start, mut length) = (Vec::new(), 0.0, 0.0);
        for line in playlist.lines() {
            if let Some(seconds) = line.strip_prefix("#EXTINF:") {
                length = seconds.trim_end_matches(',').parse().unwrap();
            } else if line.starts_with("seg-") {
                let times = presentation_times(&get(line));
                let first = *times.iter().min().unwrap() as f64 / 90000.0;
                assert!(
                    (first - start).abs() < 0.1,
                    "{name} {line} starts at {first}, the playlist says {start}"
                );
                start += length;
                served.extend(times);
            }
        }
        served.sort_unstable();
        assert!(playlist.matches("seg-").count() >= 3, "{playlist}");
        assert_eq!(served.len(), source.len(), "{name}");
        for (at, want) in served.iter().zip(&source) {
            let (at, want) = (*at as f64 / 90000.0, want - source[0]);
            assert!((at - want).abs() < 0.0001, "{name}: {at}, not {want}");
        }
    }
}
