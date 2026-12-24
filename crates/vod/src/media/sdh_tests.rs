use super::*;

fn track(media_type: MediaType, title: &str, flag: bool) -> Track {
    let mut track = Track {
        hearing_impaired: flag,
        ..Default::default()
    };
    track.media_info.media_type = media_type;
    track.media_info.tags.title = ByteString(title.as_bytes().to_vec());
    track
}

#[test]
fn the_flag_or_the_title_makes_a_subtitle_sdh() {
    for (title, flag, want) in [
        ("", true, true),
        ("English", true, true),
        ("SDH", false, true),
        ("English (SDH)", false, true),
        ("English [CC]", false, true),
        ("eng.sdh.forced", false, true),
        ("English for the Hearing-Impaired", false, true),
        ("Deaf and Hard of Hearing", false, true),
        ("", false, false),
        ("English", false, false),
        ("Accents", false, false),
        ("Hard", false, false),
    ] {
        let got = track(MediaType::Subtitle, title, flag).is_sdh();
        assert_eq!(got, want, "{title:?} {flag}");
    }
    // The titles and the flag of other tracks say nothing about a subtitle.
    assert!(!track(MediaType::Audio, "SDH", true).is_sdh());
}
