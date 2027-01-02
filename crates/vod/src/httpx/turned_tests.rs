//! Films whose container tells the player to turn the picture or to cut its
//! borders, sent and converted by the real ffmpeg. What ffmpeg shows of the film
//! is what it has to show of the stream.
use super::odd_size_tests::{find, run};
use super::*;
use crate::source::DirSource;
use std::path::Path;
use std::sync::Arc;

/// The size of the first picture, and its four quarters as letters, in reading
/// order: the brightest channel of each.
fn shown(ffmpeg: &str, file: &Path) -> String {
    let file = file.to_str().unwrap();
    let args = ["-v", "error", "-y", "-i", file, "-frames:v", "1"];
    let dir = tempfile::tempdir().unwrap();
    run(ffmpeg, dir.path(), &[&args[..], &["full.ppm"]].concat()).expect("a picture");
    let scale = ["-vf", "format=rgb24,scale=2:2:flags=area", "small.ppm"];
    run(ffmpeg, dir.path(), &[&args[..], &scale].concat()).expect("a small picture");
    let full = std::fs::read(dir.path().join("full.ppm")).unwrap();
    let size = full.split(|&b| b == b'\n').nth(1).unwrap();
    let small = std::fs::read(dir.path().join("small.ppm")).unwrap();
    let quarters = small[small.len() - 12..].chunks(3).map(|rgb| {
        let most = *rgb.iter().max().unwrap();
        match rgb.iter().filter(|&&c| c > most / 2).count() {
            3 => 'w',
            _ => ['r', 'g', 'b'][rgb.iter().position(|&c| c == most).unwrap()],
        }
    });
    let quarters: String = quarters.collect();
    format!("{} {quarters}", String::from_utf8_lossy(size))
}

#[test]
fn a_turned_picture_is_upright_in_every_way_of_playing() {
    let Some(ffmpeg) = find("ffmpeg") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let make = |args: &str| {
        let args: Vec<&str> = args.split(' ').collect();
        run(&ffmpeg, dir.path(), &args).expect("a film");
    };
    // Red, green, blue and white quarters: every turn and mirror differs.
    let quarters = "color=black:s=320x180:r=24:d=3,\
                    drawbox=w=160:h=90:c=red:t=fill,\
                    drawbox=x=160:w=160:h=90:c=lime:t=fill,\
                    drawbox=y=90:w=160:h=90:c=blue:t=fill,\
                    drawbox=x=160:y=90:w=160:h=90:c=white:t=fill";
    make(&format!(
        "-v error -y -f lavfi -i {quarters} -c:v libx264 -preset ultrafast -g 24 -pix_fmt yuv420p plain.mp4"
    ));
    let mut films = vec![("plain.mp4".to_string(), "320 180 rgbw")];
    for (name, how, want) in [
        ("left", "-display_rotation 90", "180 320 gwrb"),
        ("right", "-display_rotation -90", "180 320 brwg"),
        ("over", "-display_rotation 180", "320 180 wbgr"),
        ("mirror", "-display_hflip", "320 180 grwb"),
        ("both", "-display_rotation 90 -display_hflip", ""),
    ] {
        for container in ["mp4", "mkv"] {
            let film = format!("{name}.{container}");
            make(&format!("-v error -y {how} -i plain.mp4 -c copy {film}"));
            films.push((film, want));
        }
    }
    // Borders of 32 pixels at the left and 20 at the top. ffmpeg writes none, so
    // they take the place of the colours, which are as long.
    make("-v error -y -i plain.mp4 -c copy cut.mkv");
    let mut cut = std::fs::read(dir.path().join("cut.mkv")).unwrap();
    let size = [0xb0, 0x82, 1, 64, 0xba, 0x81, 180];
    let video = cut.windows(7).position(|w| w == size).expect("the size");
    let colours = cut[video..]
        .windows(3)
        .position(|w| w == [0x55, 0xb0, 0x88]);
    let at = video + colours.expect("the colours");
    cut[at..at + 11].copy_from_slice(&[0x54, 0xcc, 0x81, 32, 0x54, 0xbb, 0x81, 20, 0xec, 0x81, 0]);
    std::fs::write(dir.path().join("cut.mkv"), cut).unwrap();
    films.push(("cut.mkv".into(), "288 160 rgbw"));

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
        let said = String::from_utf8_lossy(&body[..body.len().min(300)]).into_owned();
        assert_eq!(answer.status, 200, "{path}: {said}");
        body
    };
    for (film, want) in &films {
        let right = shown(&ffmpeg, &dir.path().join(film));
        assert!(right.starts_with(want), "{film}: {right}, not {want}");
        for (proto, tracks) in [("hls", "v1"), ("hlsfmp4", "v1"), ("hlsfmp4", "v1-qh0r0")] {
            let master = get(format!("/{proto}/{film}/master-{tracks}.m3u8"));
            let master = String::from_utf8(master).unwrap();
            let list = get(format!("/{proto}/{film}/index-{tracks}.m3u8"));
            let list = String::from_utf8(list).unwrap();
            let mut played = Vec::new();
            if let Some(init) = list.split("URI=\"").nth(1) {
                let init = init.split('"').next().unwrap();
                played = get(format!("/{proto}/{film}/{init}"));
            }
            let first = list.lines().find(|line| !line.starts_with('#')).unwrap();
            played.extend(get(format!("/{proto}/{film}/{first}")));
            let file = dir.path().join("played");
            std::fs::write(&file, played).unwrap();
            let got = shown(&ffmpeg, &file);
            // The frames of a film that is not converted keep their borders.
            let sent = film == "cut.mkv" && tracks == "v1";
            let right = if sent { "320 180 rgbw" } else { &right };
            assert_eq!(got, right, "{proto} {film} {tracks}");
            let size = right.rsplit_once(' ').unwrap().0.replace(' ', "x");
            let stated = format!("RESOLUTION={size},");
            assert!(
                master.contains(&stated),
                "{proto} {film} {tracks}: {master}"
            );
        }
    }
    engine.close(Some(std::time::Duration::from_secs(5)));
    if let Some(rt) = engine.transcode.get() {
        rt.close(&crate::context::Context::background());
    }
}
