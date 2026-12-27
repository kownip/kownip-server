use vod::{httpx::*, source::*, tsdemux::*};
fn main() {
    for path in std::env::args().skip(1) {
        let p = std::path::Path::new(&path);
        let src = DirSource::new(p.parent().unwrap().to_string_lossy().into_owned());
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let f = src
            .open(&vod::context::Context::background(), &name.as_str().into())
            .unwrap();
        let mut head = vec![0; 65536.min(f.size() as usize)];
        f.read_at(&mut head, 0);
        let c = ReadCounters::default();
        println!("== {name} {:?}", identify(&head));
        let mut s = match Scanner::open(&c, &*f, &head) {
            Ok(s) => s,
            Err(e) => {
                println!("open {e}");
                continue;
            }
        };
        s.run(&c, &*f).unwrap();
        match s.finish() {
            Err(e) => println!("finish {e}"),
            Ok(s) => {
                for t in s.tracks {
                    let i = &t.media_info;
                    println!("{:?} idx{} codec {} lang {} frames {} keys {} first {} dur {} bytes {} step {} ns {} extra {} v {:?} a {:?} subs {}", i.media_type, t.container_index, vod::codec::track_name(i.codec_id), String::from_utf8_lossy(i.tags.lang_str.as_bytes()), t.frame_count, t.key_frame_count, t.first_frame_time_offset, t.total_frames_duration, t.total_frames_size, i.min_frame_duration, i.frame_duration_ns, i.extra_data.len(), i.video.as_ref().map(|v|(v.width,v.height)), i.audio.as_ref().map(|a|(a.channels,a.sample_rate)), t.subtitle_blocks.len());
                    println!(
                        "   {:?}",
                        t.frames
                            .iter()
                            .take(8)
                            .map(|f| (f.duration, f.pts_delay, f.key_frame))
                            .collect::<Vec<_>>()
                    );
                    if let vod::media::Packing::Ts(p) = &i.packing {
                        if i.media_type.0 == 0 {
                            println!(
                                "   runs {} clocks {:?} zero {} last {} others {}",
                                p.layout.runs.len(),
                                p.layout.clocks,
                                p.layout.zero,
                                p.layout.last,
                                p.layout.others
                            )
                        }
                    }
                }
            }
        }
    }
}
