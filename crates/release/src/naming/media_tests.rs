//! MediaInfoFormatter mappings, HDR parsing and the language token.

use super::media::*;
use super::pattern::Flavour;
use super::MediaFacts;

fn video(codec: &str, id: Option<&str>) -> MediaFacts {
    MediaFacts {
        video_codec: Some(codec.into()),
        video_codec_id: id.map(String::from),
        ..MediaFacts::default()
    }
}

#[test]
fn video_codecs() {
    let cases: [(&str, Option<&str>, &str, &str, &str); 30] = [
        ("h264", Some("x264"), "", "x264", "x264"),
        ("h264", None, "", "h264", "h264"),
        ("h264", None, "Movie.2010.1080p.AVC-GRP", "AVC", "AVC"),
        (
            "h264",
            None,
            "Movie.2010.1080p.x264-GRP.mkv",
            "x264",
            "x264",
        ),
        ("h264", None, "Movie.2010.H264-GRP", "h264", "h264"),
        ("hevc", Some("x265"), "", "x265", "x265"),
        ("hevc", None, "", "h265", "h265"),
        ("hevc", None, "Show.S01E01.HEVC", "HEVC", "HEVC"),
        ("hevc", None, "Show.S01E01.x265", "x265", "x265"),
        ("vvc", Some("x266"), "", "x266", "vvc"),
        ("vvc", None, "", "h266", "vvc"),
        ("vvc", None, "a.VVC.b", "VVC", "vvc"),
        ("mpeg2video", None, "", "MPEG2", "MPEG2"),
        ("mpeg1video", None, "", "MPEG", "MPEG"),
        ("mpeg4", Some("XVID"), "", "XviD", "XviD"),
        ("mpeg4", Some("xvid"), "", "XviD", "XviD"),
        ("msmpeg4v3", Some("DIV3"), "", "DivX", "DivX"),
        ("mpeg4", Some("DX50"), "", "DivX", "DivX"),
        ("mpeg4", Some("divx"), "", "DivX", "DivX"),
        ("mpeg4", Some("FMP4"), "", "", ""),
        ("vc1", None, "", "VC1", "VC1"),
        ("av1", None, "", "AV1", "AV1"),
        ("vp6f", None, "", "VP6", "VP6"),
        ("vp8", None, "", "VP8", "VP8"),
        ("vp9", None, "", "VP9", "VP9"),
        ("wmv3", None, "", "WMV", "WMV"),
        ("rawvideo", None, "", "", ""),
        ("cinepak", None, "", "", ""),
        ("prores", None, "", "prores", "prores"),
        (" ", None, "", "", ""),
    ];
    for (codec, id, scene, sonarr, radarr) in cases {
        let m = video(codec, id);
        assert_eq!(
            video_codec(&m, scene, Flavour::Sonarr),
            sonarr,
            "{codec} {id:?}"
        );
        assert_eq!(
            video_codec(&m, scene, Flavour::Radarr),
            radarr,
            "{codec} {id:?}"
        );
    }
    assert_eq!(video_codec(&MediaFacts::default(), "", Flavour::Sonarr), "");
}

#[test]
fn audio_codecs() {
    let cases: [(&str, Option<&str>, Option<&str>, &str); 27] = [
        ("truehd", Some("thd+"), None, "TrueHD Atmos"),
        (
            "truehd",
            None,
            Some("Dolby TrueHD + Dolby Atmos"),
            "TrueHD Atmos",
        ),
        ("truehd", None, None, "TrueHD"),
        ("flac", None, None, "FLAC"),
        ("dts", None, Some("DTS:X"), "DTS-X"),
        ("dts", None, Some("DTS-HD MA + DTS:X"), "DTS-X"),
        ("dts", None, Some("DTS-HD MA + DTS:X IMAX"), "DTS-X"),
        ("dts", None, Some("DTS-HD MA"), "DTS-HD MA"),
        ("dts", None, Some("DTS-ES"), "DTS-ES"),
        ("dts", None, Some("DTS-HD HRA"), "DTS-HD HRA"),
        ("dts", None, Some("DTS Express"), "DTS Express"),
        ("dts", None, Some("DTS 96/24"), "DTS 96/24"),
        ("dts", None, None, "DTS"),
        ("eac3", Some("ec+3"), None, "EAC3 Atmos"),
        (
            "eac3",
            None,
            Some("Dolby Digital Plus + Dolby Atmos"),
            "EAC3 Atmos",
        ),
        ("eac3", None, None, "EAC3"),
        ("ac3", None, None, "AC3"),
        ("aac", Some("A_AAC/MPEG4/LC/SBR"), None, "HE-AAC"),
        ("aac", None, Some("HE-AAC"), "HE-AAC"),
        ("aac", None, Some("xHE-AAC"), "xHE-AAC"),
        ("aac", None, Some("LC"), "AAC"),
        ("mp3", None, None, "MP3"),
        ("mp2", None, None, "MP2"),
        ("opus", None, None, "Opus"),
        ("pcm_s16le", None, None, "PCM"),
        ("adpcm_ima_wav", None, None, "PCM"),
        ("vorbis", None, None, "Vorbis"),
    ];
    for (codec, id, profile, want) in cases {
        let m = MediaFacts {
            audio_codec: Some(codec.into()),
            audio_codec_id: id.map(String::from),
            audio_profile: profile.map(String::from),
            ..MediaFacts::default()
        };
        assert_eq!(audio_codec(&m), want, "{codec} {id:?} {profile:?}");
    }
    for (codec, want) in [
        ("wmav1", "WMA"),
        ("wmav2", "WMA"),
        ("wmapro", "WMA"),
        ("alac", "alac"),
        ("", ""),
    ] {
        let m = MediaFacts {
            audio_codec: Some(codec.into()),
            ..MediaFacts::default()
        };
        assert_eq!(audio_codec(&m), want);
    }
    assert_eq!(audio_codec(&MediaFacts::default()), "");
}

#[test]
fn hdr_types() {
    let cases = [
        (None, "", "", ""),
        (Some(""), "", "", ""),
        (Some("SDR"), "", "", ""),
        (Some("Dolby Vision"), "HDR", "DV", "DV"),
        (Some("DV"), "HDR", "DV", "DV"),
        (Some("Dolby Vision / HDR10"), "HDR", "DV HDR10", "DV HDR10"),
        (
            Some("Dolby Vision, HDR10+"),
            "HDR",
            "DV HDR10Plus",
            "DV HDR10Plus",
        ),
        (Some("Dolby Vision / HLG"), "HDR", "DV HLG", "DV HLG"),
        (Some("Dolby Vision / SDR"), "HDR", "DV SDR", "DV SDR"),
        // What the probe stores.
        (Some("dolby_vision"), "HDR", "DV", "DV"),
        (Some("dolby_vision_hdr10"), "HDR", "DV HDR10", "DV HDR10"),
        (Some("dolby_vision_hlg"), "HDR", "DV HLG", "DV HLG"),
        (Some("dolby_vision_sdr"), "HDR", "DV SDR", "DV SDR"),
        (Some("hdr10"), "HDR", "HDR10", "HDR10"),
        (Some("HDR10"), "HDR", "HDR10", "HDR10"),
        (Some("HDR10+"), "HDR", "HDR10Plus", "HDR10Plus"),
        (Some("HDR10Plus"), "HDR", "HDR10Plus", "HDR10Plus"),
        (Some("HLG"), "HDR", "HLG", "HLG"),
        (Some("PQ"), "HDR", "PQ", "PQ"),
        (Some("something else"), "HDR", "HDR", ""),
    ];
    for (text, range, sonarr, radarr) in cases {
        let m = MediaFacts {
            hdr_format: text.map(String::from),
            ..MediaFacts::default()
        };
        assert_eq!(dynamic_range(&m), range, "{text:?}");
        assert_eq!(dynamic_range_type(&m, Flavour::Sonarr), sonarr, "{text:?}");
        assert_eq!(dynamic_range_type(&m, Flavour::Radarr), radarr, "{text:?}");
    }
}
