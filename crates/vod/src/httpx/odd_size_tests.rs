//! Films with an odd width or height, converted by the real ffmpeg. No encoder
//! takes an odd size in 4:2:0.
use super::*;
use crate::source::DirSource;
use crate::transcode::{ffargs, spec};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

pub(super) fn find(name: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

pub(super) fn run(program: &str, dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).current_dir(dir).args(args).output();
    let out = out.expect("the program runs");
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// An H.264 film of `width` x `height`. Its picture has an even size, as any in
/// 4:2:0, and the container states the odd one: ffmpeg decodes to that.
fn odd_film(ffmpeg: &str, dir: &Path, name: &str, (width, height): (u16, u16)) {
    let even = format!(
        "testsrc2=size={}x{}:rate=24:duration=3",
        width.next_multiple_of(2),
        height.next_multiple_of(2)
    );
    let encode = "-c:v libx264 -preset ultrafast -pix_fmt yuv420p even.mp4";
    let mut args = vec!["-v", "error", "-y", "-f", "lavfi", "-i", even.as_str()];
    args.extend(encode.split(' '));
    run(ffmpeg, dir, &args).expect("a film");
    let mut film = std::fs::read(dir.join("even.mp4")).unwrap();
    let find = |name: &[u8], from: usize| {
        let at = film[from..].windows(4).position(|four| four == name);
        from + at.expect("the box")
    };
    let size = find(b"avc1", find(b"stsd", 0)) + 28;
    film[size..size + 2].copy_from_slice(&width.to_be_bytes());
    film[size + 2..size + 4].copy_from_slice(&height.to_be_bytes());
    std::fs::write(dir.join("odd.mp4"), film).unwrap();
    if name != "odd.mp4" {
        let args = ["-v", "error", "-y", "-i", "odd.mp4", "-c", "copy", name];
        run(ffmpeg, dir, &args).expect("the film in its container");
    }
}

/// Width, height and shape of a pixel of the first video track.
fn picture(ffprobe: &str, file: &Path) -> String {
    let entries = "stream=width,height,sample_aspect_ratio";
    let args = "-v error -select_streams v:0 -of csv=p=0 -show_entries";
    let mut args: Vec<&str> = args.split(' ').collect();
    args.extend([entries, file.to_str().unwrap()]);
    run(ffprobe, Path::new("/"), &args).expect("a picture")
}

/// The playlist states the size that the stream has.
#[test]
fn a_film_of_an_odd_size_is_converted() {
    let (Some(ffmpeg), Some(ffprobe)) = (find("ffmpeg"), find("ffprobe")) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let source = Arc::new(DirSource::new(dir.path().to_str().unwrap()));
    let mut engine = Engine::new(source, 2000).unwrap();
    let options = TranscodeOptions {
        ffmpeg: ffmpeg.clone(),
        storage: "memory".into(),
        ..Default::default()
    };
    engine.enable_transcode(&options).unwrap();
    let engine = Arc::new(engine);
    let get = |path: String| {
        let answer = engine.handle_request(&Request {
            method: "GET".into(),
            path: path.clone(),
            ..Default::default()
        });
        let body = answer.body.to_vec();
        assert_eq!(
            answer.status,
            200,
            "{path}: {}",
            String::from_utf8_lossy(&body)
        );
        body
    };
    for (size, max_height, want) in [
        ((720, 405), 0, (720, 404)),
        ((720, 405), 480, (720, 404)),
        ((720, 405), 1080, (720, 404)),
        ((720, 405), 360, (640, 360)),
        ((853, 480), 0, (852, 480)),
        ((719, 405), 0, (718, 404)),
    ] {
        for container in ["mp4", "mkv"] {
            let name = format!("{}x{}.{container}", size.0, size.1);
            odd_film(&ffmpeg, dir.path(), &name, size);
            let tracks = format!("v1-qh{max_height}r0");
            let master = get(format!("/hlsfmp4/{name}/master-{tracks}.m3u8"));
            let master = String::from_utf8(master).unwrap();
            let stated = format!("RESOLUTION={}x{},", want.0, want.1);
            assert!(master.contains(&stated), "{name} {tracks}: {master}");

            let list = get(format!("/hlsfmp4/{name}/index-{tracks}.m3u8"));
            let list = String::from_utf8(list).unwrap();
            let init = list.split("URI=\"").nth(1).expect("an init segment");
            let init = init.split('"').next().unwrap();
            let first = list.lines().find(|line| !line.starts_with('#')).unwrap();
            let mut played = get(format!("/hlsfmp4/{name}/{init}"));
            played.extend(get(format!("/hlsfmp4/{name}/{first}")));
            let file = dir.path().join("played.mp4");
            std::fs::write(&file, played).unwrap();
            assert_eq!(
                picture(&ffprobe, &file),
                format!("{},{},1:1", want.0, want.1),
                "{name} {tracks}"
            );
        }
    }
    engine.close(Some(std::time::Duration::from_secs(5)));
    if let Some(rt) = engine.transcode.get() {
        rt.close(&crate::context::Context::background());
    }
}

/// What ffmpeg hands to the filters is not always the size that the file
/// states: it turns a film that was filmed upright, and cuts the borders that a
/// Matroska file names. HDR is cut before the tone map, which takes no odd size
/// either; this needs an ffmpeg with `zscale` (Homebrew: ffmpeg-full).
#[test]
fn an_odd_size_that_only_ffmpeg_knows_is_converted() {
    let (Some(ffmpeg), Some(ffprobe)) = (find("ffmpeg"), find("ffprobe")) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let make = |args: &str| {
        let args: Vec<&str> = args.split(' ').collect();
        run(&ffmpeg, dir.path(), &args).expect("a film");
    };
    odd_film(&ffmpeg, dir.path(), "odd.mp4", (719, 405));
    make("-v error -y -display_rotation 90 -i odd.mp4 -c copy turned.mp4");
    // The second picture is burned in, as a subtitle track is.
    make("-v error -y -i odd.mp4 -i even.mp4 -map 0:v -map 1:v -c copy burned.mkv");
    make("-v error -y -i odd.mp4 -vf setsar=16/15 -c:v ffv1 -pix_fmt yuv420p wide.mkv");
    let hdr = "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc";
    make(&format!(
        "-v error -y -i odd.mp4 -vf {hdr} -c:v ffv1 hdr.mkv"
    ));
    make("-v error -y -i hdr.mkv -i even.mp4 -map 0:v -map 1:v -c copy hdr-burned.mkv");

    let zscale = ffargs::TONE_MAP_ZSCALE;
    for (name, burn_pos, tone_map, max_height, want) in [
        ("odd.mp4", -1, "", 0, "718,404,1:1"),
        ("turned.mp4", -1, "", 0, "404,718,1:1"),
        ("burned.mkv", 1, "", 0, "718,404,1:1"),
        ("burned.mkv", 1, "", 360, "640,360,"),
        ("wide.mkv", -1, "", 0, "718,404,16:15"),
        ("hdr.mkv", -1, zscale, 0, "718,404,1:1"),
        ("hdr.mkv", -1, zscale, 360, "640,360,"),
        ("hdr-burned.mkv", 1, zscale, 0, "718,404,1:1"),
    ] {
        let mut args = ffargs::build(&ffargs::Job {
            ffmpeg: ffmpeg.clone(),
            input_url: name.into(),
            segment_ms: 2000,
            audio_pos: -1,
            burn_pos,
            tone_map: tone_map.into(),
            src_width: 720,
            src_height: 406,
            spec: spec::Spec {
                video_codec: "h264".into(),
                max_height,
                ..Default::default()
            },
            preset: "ultrafast".into(),
            ..Default::default()
        });
        // The input is a file, and the output too.
        let net = args.iter().position(|arg| arg == "-reconnect").unwrap();
        args.drain(net..net + 6);
        let muxer = args.iter().position(|arg| arg == "-output_ts_offset");
        args.truncate(muxer.unwrap());
        args.push("out.mp4".into());
        let args: Vec<&str> = args[1..].iter().map(String::as_str).collect();
        run(&ffmpeg, dir.path(), &args).unwrap_or_else(|why| panic!("{name}: {why}"));
        let got = picture(&ffprobe, &dir.path().join("out.mp4"));
        assert!(got.starts_with(want), "{name}: {got}, not {want}");
    }
}
