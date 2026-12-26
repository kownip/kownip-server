use super::*;
fn v() -> Track {
    Track {
        media_type: MediaType::Video,
        codec_id: CodecId::AVC,
        codec_name: "avc1.42c01e".into(),
        bitrate: 2001238,
        width: 640,
        height: 360,
        timescale: 15360,
        min_frame_duration: 512,
        key_frame_bitrate: 154187,
        ..Default::default()
    }
}
fn a() -> Track {
    Track {
        media_type: MediaType::Audio,
        codec_id: CodecId::AAC,
        codec_name: "mp4a.40.2".into(),
        bitrate: 128089,
        timescale: 48000,
        channels: 2,
        ..Default::default()
    }
}
fn params<'a>(conf: &'a Config, tracks: &'a [Option<Track>]) -> MasterParams<'a> {
    MasterParams {
        conf,
        base_url: "",
        media_uri: "",
        tracks,
        container: ContainerFormat::MpegTs,
        sample_aes_cenc: false,
        closed_captions_set: false,
        closed_captions: &[],
        media_type_vod: true,
        is_live_event: false,
        clip_count: 1,
        audio_filtering_needed: false,
        has_multi_sequences: false,
        default_audio: 0,
        default_subtitle: 0,
        segments_ms: &[],
        rate_window_ms: 0,
    }
}
#[test]
fn master_shapes() {
    let conf = Config::default();
    let mut v = v();
    v.avg_bitrate = 1900000;
    let mut a = a();
    a.avg_bitrate = 120000;
    let tracks = [Some(v.clone()), Some(a.clone())];
    let mut p = params(&conf, &tracks);
    p.container = ContainerFormat::Fmp4;
    let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
    assert!(s.contains(",AVERAGE-BANDWIDTH=2020000\n"));
    assert!(!s.contains("CLOSED-CAPTIONS"));
    p.closed_captions_set = true;
    let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
    assert!(s.contains(",CLOSED-CAPTIONS=NONE\n"));
    let cc = [ClosedCaption {
        id: "CC1".into(),
        label: "English".into(),
        language: "en".into(),
        ..Default::default()
    }];
    p.closed_captions = &cc;
    let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
    assert!(s.contains("#EXT-X-MEDIA:TYPE=CLOSED-CAPTIONS,GROUP-ID=\"cc0\",NAME=\"English\",LANGUAGE=\"en\",AUTOSELECT=YES,DEFAULT=YES,INSTREAM-ID=\"CC1\"\n"));
    assert!(s.contains(",CLOSED-CAPTIONS=\"cc0\"\n"));
    for (transfer, dovi, expected) in [
        (1, false, ",VIDEO-RANGE=SDR"),
        (16, false, ",VIDEO-RANGE=PQ"),
        (18, false, ",VIDEO-RANGE=HLG"),
        (0, true, ",VIDEO-RANGE=PQ"),
        (0, false, ""),
    ] {
        let v = Track {
            transfer_chr: transfer,
            is_dovi: dovi,
            ..v.clone()
        };
        let tracks = [Some(v)];
        let mut p = params(&conf, &tracks);
        p.container = ContainerFormat::Fmp4;
        let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
        if expected.is_empty() {
            assert!(!s.contains("VIDEO-RANGE"));
        } else {
            assert!(s.contains(expected));
        }
    }
    let sub = Track {
        media_type: MediaType::Subtitle,
        label: ByteString(b"English".to_vec()),
        lang_str: ByteString(b"en".to_vec()),
        ..Default::default()
    };
    let tracks = [Some(v), Some(a), Some(sub)];
    let mut p = params(&conf, &tracks);
    p.container = ContainerFormat::Fmp4;
    let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
    assert!(s.contains("#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",NAME=\"English\",LANGUAGE=\"en\",AUTOSELECT=NO,DEFAULT=NO,URI=\"index.m3u8\""));
    assert!(s.contains(",SUBTITLES=\"subs\""));
}
/// BANDWIDTH is the rate of the busiest run of segments that is long enough,
/// and AVERAGE-BANDWIDTH that of all of them (RFC 8216, 4.3.4.2).
#[test]
fn the_rates_are_those_of_the_segments() {
    let conf = Config::default();
    let (mut v, mut a) = (v(), a());
    // 4 Mbit/s, 8 Mbit/s for a second (too short to count alone), 1 Mbit/s.
    let parts = [4000, 1000, 4000];
    v.segment_sizes = vec![2_000_000, 1_000_000, 500_000];
    a.segment_sizes = vec![50_000, 12_500, 50_000];
    let rates = |tracks: &[Option<Track>], parts: &[u64]| {
        let mut p = params(&conf, tracks);
        p.segments_ms = parts;
        p.rate_window_ms = 2000;
        let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
        let line = s.lines().find(|l| l.starts_with("#EXT-X-STREAM-INF"));
        let line = line.unwrap().to_string();
        let number = |key: &str| {
            let rest = line.split_once(key).map(|(_, rest)| rest.to_string())?;
            rest.split(',').next()?.parse::<u64>().ok()
        };
        (number("BANDWIDTH=").unwrap(), number("AVERAGE-BANDWIDTH="))
    };
    let both = [Some(v.clone()), Some(a.clone())];
    // The first two parts: 3 062 500 bytes in 5 s.
    assert_eq!(rates(&both, &parts), (4_900_000, Some(3_211_112)));
    // The audio has no sizes: its bitrate and a tenth.
    a.segment_sizes.clear();
    let both = [Some(v.clone()), Some(a.clone())];
    assert_eq!(rates(&both, &parts), (4_940_897, Some(3_252_009)));
    // Audio alone, and a stream with no sizes at all.
    a.segment_sizes = vec![50_000, 12_500, 90_000];
    assert_eq!(rates(&[Some(a.clone())], &parts), (180_000, Some(135_556)));
    let sum = u64::from(v.bitrate) + u64::from(a.bitrate);
    v.segment_sizes.clear();
    a.segment_sizes.clear();
    assert_eq!(rates(&[Some(v), Some(a)], &parts).0, sum);
}
/// Dolby Vision over a base layer: the variant is the base layer to all, and
/// names the Dolby Vision codec beside it where the segments can carry it.
#[test]
fn supplemental_codecs_are_named_in_fmp4() {
    let conf = Config::default();
    let mut video = v();
    video.supplemental_codecs = "dvh1.08.06/db1p".into();
    let tracks = [Some(video)];
    let mut p = params(&conf, &tracks);
    for (container, named) in [
        (ContainerFormat::Fmp4, true),
        (ContainerFormat::MpegTs, false),
    ] {
        p.container = container;
        let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
        let wanted = "CODECS=\"avc1.42c01e\",SUPPLEMENTAL-CODECS=\"dvh1.08.06/db1p\"";
        assert_eq!(s.contains(wanted), named, "{s}");
        assert_eq!(s.contains("SUPPLEMENTAL"), named, "{s}");
    }
}
/// Apple's players play a variant silently when its audio group has no default,
/// so a file whose tracks carry no default flag gets one per group.
#[test]
fn every_audio_group_has_a_default() {
    let conf = Config::default();
    let track = |index, codec_id, name: &str, is_default| {
        let mut t = a();
        (t.index, t.codec_id, t.codec_name) = (index, codec_id, name.into());
        (t.default_set, t.is_default) = (true, is_default);
        t.label = ByteString(format!("track {index}").into_bytes());
        Some(t)
    };
    let mut tracks = vec![
        Some(v()),
        track(0, CodecId::AAC, "mp4a.40.2", false),
        track(1, CodecId::AAC, "mp4a.40.2", true),
        track(2, CodecId::EAC3, "ec-3", false),
        track(3, CodecId::EAC3, "ec-3", false),
    ];
    let defaults = |tracks: &[Option<Track>]| {
        let mut p = params(&conf, tracks);
        p.container = ContainerFormat::Fmp4;
        let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
        s.lines()
            .filter(|l| l.starts_with("#EXT-X-MEDIA:TYPE=AUDIO"))
            .map(|l| l.contains("AUTOSELECT=YES,DEFAULT=YES"))
            .collect::<Vec<_>>()
    };
    assert_eq!(defaults(&tracks), [false, true, true, false]);
    tracks.remove(2);
    assert_eq!(defaults(&tracks), [true, true, false]);
}
#[test]
fn same_codec_labeled_audio_groups() {
    let conf = Config::default();
    let mut a1 = a();
    a1.codec_id = CodecId::FLAC;
    a1.codec_name = "fLaC".into();
    a1.label = ByteString(b"FLAC 2.0".to_vec());
    a1.lang_str = ByteString(b"ja".to_vec());
    let mut a2 = a1.clone();
    a2.index = 1;
    a2.label = ByteString(b"Commentary".to_vec());
    let tracks = [Some(v()), Some(a1), Some(a2)];
    let mut p = params(&conf, &tracks);
    p.container = ContainerFormat::Fmp4;
    let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
    for want in ["#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio8\",NAME=\"FLAC 2.0\",LANGUAGE=\"ja\",AUTOSELECT=YES,DEFAULT=YES,CHANNELS=\"2\",URI=\"index-a1.m3u8\"\n","#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio8\",NAME=\"Commentary\",LANGUAGE=\"ja\",AUTOSELECT=NO,DEFAULT=NO,CHANNELS=\"2\",URI=\"index-a2.m3u8\"\n","CODECS=\"avc1.42c01e,fLaC\",AUDIO=\"audio8\"\n","index-v1.m3u8\n"] {assert!(s.contains(want),"{want}: {s}");}
    assert_eq!(s.matches("#EXT-X-STREAM-INF").count(), 1);
    assert!(!s.contains("index-v1-a1.m3u8"));
}

/// V-S2: FRAME-RATE uses a declared nanosecond frame duration (Matroska) over
/// the frame duration rounded to the track's timescale; without one it stays
/// timescale / min_frame_duration, as the reference writes it.
#[test]
fn frame_rate_prefers_the_declared_nanosecond_duration() {
    let conf = Config::default();
    let rate = |frame_duration_ns: u64| {
        let video = Track {
            timescale: 1000,
            min_frame_duration: 42,
            frame_duration_ns,
            ..v()
        };
        let tracks = [Some(video)];
        let out =
            String::from_utf8(build_master_playlist(&params(&conf, &tracks)).unwrap()).unwrap();
        let at = out.find("FRAME-RATE=").unwrap() + "FRAME-RATE=".len();
        out[at..at + 6].to_string()
    };
    assert_eq!(rate(41_708_333), "23.976");
    assert_eq!(rate(0), "23.809");
}

#[test]
fn only_an_sdh_subtitle_has_characteristics() {
    let conf = Config::default();
    let sub = |label: &str, sdh: bool, forced: bool| {
        Some(Track {
            media_type: MediaType::Subtitle,
            label: ByteString(label.as_bytes().to_vec()),
            lang_str: ByteString(b"eng".to_vec()),
            sdh,
            forced,
            ..Default::default()
        })
    };
    let tracks = [
        Some(a()),
        sub("English", false, false),
        sub("English (SDH)", true, false),
        sub("Signs", true, true),
    ];
    let p = params(&conf, &tracks);
    let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
    let line = |name: &str| {
        s.lines()
            .find(|line| line.contains(&format!("NAME=\"{name}\"")))
            .unwrap_or_else(|| panic!("no {name} in {s}"))
    };
    let sdh = "CHARACTERISTICS=\"public.accessibility.describes-spoken-dialog,public.accessibility.describes-music-and-sound\",URI=";
    assert!(!line("English").contains("CHARACTERISTICS"));
    assert!(line("English (SDH)").contains(sdh));
    assert!(line("Signs").contains("FORCED=YES,"));
    assert!(line("Signs").contains(sdh));
    assert!(!s
        .lines()
        .any(|l| l.contains("TYPE=AUDIO") && l.contains("CHARACTERISTICS")));
}
/// Apple's players offer an Atmos rendition as one only by this value.
#[test]
fn an_atmos_rendition_says_so_in_its_channels() {
    let conf = Config::default();
    let audio = |index, label: &[u8], dec3: &[u8]| {
        let info = media::MediaInfo {
            media_type: MediaType::Audio,
            codec_id: CodecId::EAC3,
            extra_data: dec3.to_vec(),
            audio: Some(Box::new(media::AudioInfo {
                channels: 6,
                ..Default::default()
            })),
            ..Default::default()
        };
        Some(Track {
            label: ByteString(label.to_vec()),
            ..track_from_media_info(&info, index, "ec-3", false)
        })
    };
    let atmos = audio(0, b"Atmos", &[0x20, 0, 0x20, 0x0f, 0, 1, 16]);
    let plain = audio(1, b"Plain", &[0x20, 0, 0x20, 0x0f, 0]);
    let tracks = [Some(v()), atmos, plain];
    let mut p = params(&conf, &tracks);
    p.container = ContainerFormat::Fmp4;
    let s = String::from_utf8(build_master_playlist(&p).unwrap()).unwrap();
    for (name, channels) in [("Atmos", "16/JOC"), ("Plain", "6")] {
        let line = s.lines().find(|l| l.contains(name)).unwrap();
        assert!(line.contains(&format!("CHANNELS=\"{channels}\"")), "{line}");
    }
}

/// Media3 reads each number as a signed int of 32 bits.
#[test]
fn no_rate_is_over_a_signed_int() {
    let conf = Config::default();
    let (mut v, mut a) = (v(), a());
    v.bitrate = u32::MAX;
    v.avg_bitrate = u32::MAX;
    v.key_frame_bitrate = u32::MAX;
    (a.bitrate, a.avg_bitrate) = (u32::MAX, u32::MAX);
    for tracks in [
        vec![Some(v.clone())],
        vec![Some(v), Some(a.clone())],
        vec![Some(a)],
    ] {
        let s = build_master_playlist(&params(&conf, &tracks)).unwrap();
        let s = String::from_utf8(s).unwrap();
        let mut rates = s.split("BANDWIDTH=").skip(1).peekable();
        assert!(rates.peek().is_some());
        for rate in rates {
            let rate = rate.split([',', '\n']).next().unwrap();
            assert_eq!(rate.parse::<i32>(), Ok(i32::MAX), "{s}");
        }
    }
}
