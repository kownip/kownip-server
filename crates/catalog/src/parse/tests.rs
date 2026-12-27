// --- parse ---------------------------------------------------------------

#[test]
fn parse_show() {
    type Case = (&'static str, &'static str, i64, Vec<(i64, i64)>);
    let tests: [Case; 17] = [
        (
            "Show Name (2019)/Season 01/Show Name - S01E02 - The Pilot.mkv",
            "Show Name",
            2019,
            vec![(1, 2)],
        ),
        (
            "Show Name (2019)/Season 01/Show Name - 1x02 - The Pilot.mkv",
            "Show Name",
            2019,
            vec![(1, 2)],
        ),
        (
            "Show.Name.S01E02.1080p.WEB-DL.x264-GRP.mkv",
            "Show Name",
            0,
            vec![(1, 2)],
        ),
        (
            "Show.Name.2020.S01E02.720p.mkv",
            "Show Name",
            2020,
            vec![(1, 2)],
        ),
        (
            "Show.Name.S01E01E02.1080p.mkv",
            "Show Name",
            0,
            vec![(1, 1), (1, 2)],
        ),
        (
            "Show.Name.S01E01-E02.1080p.mkv",
            "Show Name",
            0,
            vec![(1, 1), (1, 2)],
        ),
        (
            "Show.Name.S01E01E02E03.mkv",
            "Show Name",
            0,
            vec![(1, 1), (1, 2), (1, 3)],
        ),
        ("show.name.s01e02.mkv", "show name", 0, vec![(1, 2)]),
        (
            "Show Name/Season 1/Show.Name.1x02.HDTV.mkv",
            "Show Name",
            0,
            vec![(1, 2)],
        ),
        (
            "Show Name (2020)/Season 01/S01E02 - The Pilot.mkv",
            "Show Name",
            2020,
            vec![(1, 2)],
        ),
        (
            "Show Name - S01E02 - The Pilot.mkv",
            "Show Name",
            0,
            vec![(1, 2)],
        ),
        ("Show.Name.S00E05.1080p.mkv", "Show Name", 0, vec![(0, 5)]),
        ("Show.Name.S01E100.mkv", "Show Name", 0, vec![(1, 100)]),
        ("S01E02.mkv", "", 0, vec![(1, 2)]),
        ("Dune (2021).mkv", "Dune", 2021, vec![]),
        ("Show.Name.2020.1080p.mkv", "Show Name", 2020, vec![]),
        // Go's backslash path, as Windows reports it.
        (
            r"Show Name (2020)\Season 01\Show Name - S01E02.mkv",
            "Show Name",
            2020,
            vec![(1, 2)],
        ),
    ];
    for (rel, title, year, episodes) in tests {
        let got = super::parse_show(rel);
        assert_eq!(got.title, title, "{rel}");
        assert_eq!(got.year, year, "{rel}");
        let got_episodes: Vec<(i64, i64)> =
            got.episodes.iter().map(|e| (e.season, e.number)).collect();
        assert_eq!(got_episodes, episodes, "{rel}");
    }
}

/// (title, episodes) of the one file at `rel`, read alone.
fn alone(rel: &str) -> (String, Vec<(i64, i64)>) {
    let got = super::parse_show(rel);
    let episodes = got.episodes.iter().map(|e| (e.season, e.number)).collect();
    (got.title, episodes)
}

#[test]
fn parse_show_markers_in_other_spellings() {
    type Case = (&'static str, &'static str, Vec<(i64, i64)>);
    let cases: [Case; 13] = [
        ("Show_Name_S01E02_720p.mkv", "Show Name", vec![(1, 2)]),
        ("Show_1x02_Title.mkv", "Show", vec![(1, 2)]),
        ("Show.S01.E02.mkv", "Show", vec![(1, 2)]),
        ("Show S01 E02.mkv", "Show", vec![(1, 2)]),
        ("Show.S01E01-03.mkv", "Show", vec![(1, 1), (1, 2), (1, 3)]),
        // `-1080p` is no range.
        ("Show.S01E01-1080p.mkv", "Show", vec![(1, 1)]),
        ("Show.S2024E05.mkv", "Show", vec![(2024, 5)]),
        (
            "Show/Season 2/Show - Season 2 Episode 3.mkv",
            "Show",
            vec![(2, 3)],
        ),
        ("Show/Season 2/Show - Ep 05.mkv", "Show", vec![(2, 5)]),
        ("Show E04.mkv", "Show", vec![(1, 4)]),
        ("Show - EP04v2.mkv", "Show", vec![(1, 4)]),
        (
            "Hentai/Eroge! H Mo Game/Eroge! H mo Game mo Kaihatsu Zanmai - Episode 4.mp4",
            "Eroge! H mo Game mo Kaihatsu Zanmai",
            vec![(1, 4)],
        ),
        // A year before the number is the show's: it stays an episode.
        ("Show (2020) - Episode 4.mkv", "Show", vec![(1, 4)]),
    ];
    for (rel, title, episodes) in cases {
        assert_eq!(alone(rel), (title.to_string(), episodes), "{rel}");
    }
}

#[test]
fn parse_show_leaves_films_and_clips_alone() {
    let names = [
        "1920x1080 demo.mkv",
        "Star Wars Episode IV (1977).mkv",
        "Star Wars Episode 1 - The Phantom Menace (1999).mkv",
        "Vacance.2013.DVDRip.x264.AC3-TTSeo.mkv",
        "Purpose of Reunion (2015).mp4",
        "Movie.1080p.x265.10bit.AAC5.1.mkv",
        "Film CD1.avi",
        "Show.2024.03.15.mkv",
        "ashe_maree_130114_0730_myfreecams.mp4",
        "02.10.2025_WEBDL_Yurievij_Lucy Mochi_Lillie Nue_POV MAID THREESOME_1080p.mp4",
        "S3000E01.mkv",
    ];
    for name in names {
        assert_eq!(alone(name).1, vec![], "{name}");
    }
}

#[test]
fn season_folders_in_other_languages_and_years() {
    for name in [
        "Season 1",
        "season_02",
        "S03",
        "Specials",
        "Series 4",
        "Staffel 2",
        "Saison 1",
        "Temporada 3",
        "Season 2024",
        "Season 1 (2019)",
    ] {
        assert!(super::is_season_dir(name), "{name}");
    }
    for name in ["Seasoning", "Show", "S", "Season", "Season One"] {
        assert!(!super::is_season_dir(name), "{name}");
    }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| n.to_string()).collect()
}

/// (title, season, number) of each file of a folder, `None` when not placed.
fn placed(dir: &str, list: &[&str]) -> Vec<Option<(String, i64, i64)>> {
    super::episodes_in_folder(dir, &names(list))
        .into_iter()
        .map(|show| {
            show.placed()
                .then(|| (show.title, show.episodes[0].season, show.episodes[0].number))
        })
        .collect()
}

#[test]
fn a_run_of_bare_numbers_is_episodes() {
    let got = placed(
        "Frieren",
        &[
            "[SubsPlease] Frieren - 01 [1080p] [ABCD1234].mkv",
            "[SubsPlease] Frieren - 02 [1080p] [ABCD1235].mkv",
            "[SubsPlease] Frieren - 03 [1080p] [ABCD1236].mkv",
        ],
    );
    let want: Vec<_> = (1..=3)
        .map(|n| Some(("Frieren".to_string(), 1, n)))
        .collect();
    assert_eq!(got, want);

    // Alone, or two of them, it is not a run.
    assert_eq!(
        placed("Frieren", &["[SubsPlease] Frieren - 01 [1080p].mkv"]),
        vec![None]
    );
    assert_eq!(
        placed("Frieren", &["Frieren - 01.mkv", "Frieren - 02.mkv"]),
        vec![None, None]
    );
}

#[test]
fn a_run_of_numbers_alone_takes_its_title_and_season_from_the_folders() {
    assert_eq!(
        placed("Show", &["01.mkv", "02.mkv", "03.mkv"]),
        (1..=3)
            .map(|n| Some(("Show".to_string(), 1, n)))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        placed("Show/Season 2", &["01.mkv", "02.mkv", "03.mkv"]),
        (1..=3)
            .map(|n| Some(("Show".to_string(), 2, n)))
            .collect::<Vec<_>>()
    );
    let long = [
        "One Piece - 1071.mkv",
        "One Piece - 1072.mkv",
        "One Piece - 1073.mkv",
    ];
    assert_eq!(
        placed("One Piece", &long)
            .into_iter()
            .map(|p| p.map(|(_, s, n)| (s, n)))
            .collect::<Vec<_>>(),
        vec![Some((1, 1071)), Some((1, 1072)), Some((1, 1073))]
    );
    // At the library root, with no folder to name it, nothing names the series.
    assert_eq!(
        placed("", &["01.mkv", "02.mkv", "03.mkv"]),
        vec![None, None, None]
    );
}

#[test]
fn numbers_that_are_not_a_run_of_episodes() {
    // Sequels with their own years.
    assert_eq!(
        placed(
            "Films",
            &[
                "Ocean's 11 (2001).mkv",
                "Ocean's 12 (2004).mkv",
                "Ocean's 13 (2007).mkv"
            ]
        ),
        vec![None, None, None]
    );
    assert_eq!(
        placed(
            "Films",
            &[
                "Rocky II (1979).mkv",
                "Rocky III (1982).mkv",
                "Rocky IV (1985).mkv"
            ]
        ),
        vec![None, None, None]
    );
    // Far apart numbers.
    assert_eq!(
        placed("Misc", &["Clip 3.mp4", "Clip 41.mp4", "Clip 90.mp4"]),
        vec![None, None, None]
    );
    // Less than half of the folder.
    assert_eq!(
        placed(
            "Misc",
            &[
                "Clip 1.mp4",
                "Clip 2.mp4",
                "Clip 3.mp4",
                "a.mp4",
                "b.mp4",
                "c.mp4",
                "d.mp4"
            ]
        ),
        vec![None; 7]
    );
    // Time stamps and dates are not numbers.
    assert_eq!(
        placed(
            "Genjutsu",
            &[
                "ashe_maree_130114_0730_myfreecams.mp4",
                "ashe_maree_130114_0815_myfreecams.mp4",
                "ashe_maree_260416_0511_myfreecams.mp4",
                "02.10.2025_WEBDL_Yurievij_Lucy Mochi_1080p.mp4",
            ]
        ),
        vec![None; 4]
    );
    // A folder of one file per title, none with a number.
    assert_eq!(
        placed(
            "KAV",
            &[
                "Vacance.2013.DVDRip.x264.mkv",
                "Purpose of Reunion (2015).mp4"
            ]
        ),
        vec![None, None]
    );
}

#[test]
fn a_file_named_by_itself_does_not_need_the_run() {
    assert_eq!(
        placed("Show", &["Show S01E02.mkv", "extra.mkv"]),
        vec![Some(("Show".to_string(), 1, 2)), None]
    );
}

/// (season, number, named season) of each file of a folder; `None` when not
/// placed.
fn numbering(dir: &str, list: &[&str]) -> Vec<Option<(i64, i64, bool)>> {
    super::episodes_in_folder(dir, &names(list))
        .into_iter()
        .map(|show| {
            show.placed().then(|| {
                let e = show.episodes[0];
                (e.season, e.number, show.named_season)
            })
        })
        .collect()
}

#[test]
fn a_bare_number_in_a_season_folder_keeps_the_folders_season_and_names_none() {
    // Sonarr's anime naming: absolute numbers in season folders. The parse
    // keeps the folder's season and says the name gave none, so the number
    // may be read as an absolute one against the guide.
    let season2 = [
        "Star Courier Rin - 005 - Express Delivery.mkv",
        "Star Courier Rin - 006 - Fragile.mkv",
        "Star Courier Rin - 007 - Lost in Transit.mkv",
    ];
    assert_eq!(
        numbering("Star Courier Rin/Season 2", &season2),
        vec![
            Some((2, 5, false)),
            Some((2, 6, false)),
            Some((2, 7, false))
        ]
    );
    // At the show's root the season is 1, and the name gives none either.
    assert_eq!(
        numbering("Star Courier Rin", &season2),
        vec![
            Some((1, 5, false)),
            Some((1, 6, false)),
            Some((1, 7, false))
        ]
    );
    // A marker with no season (`Episode 5`, `E05`) gives none.
    for rel in [
        "Show/Season 2/Show - Episode 5.mkv",
        "Show/Season 2/Show E05.mkv",
    ] {
        let got = super::parse_show(rel);
        assert_eq!(
            (
                got.episodes[0].season,
                got.episodes[0].number,
                got.named_season
            ),
            (2, 5, false),
            "{rel}"
        );
    }
}

#[test]
fn an_explicit_season_is_named_whatever_the_folder_says() {
    for rel in [
        "Show/Season 2/Show - S02E05 - Title.mkv",
        "Show/Season 2/Show - 2x05.mkv",
        "Show/Season 2/Show - Season 2 Episode 5.mkv",
        // The name's season wins over the folder's.
        "Show/Season 3/Show - S02E05.mkv",
    ] {
        let got = super::parse_show(rel);
        assert_eq!(
            (
                got.episodes[0].season,
                got.episodes[0].number,
                got.named_season
            ),
            (2, 5, true),
            "{rel}"
        );
    }
    assert_eq!(
        numbering(
            "Show/Season 2",
            &[
                "Show - S02E05.mkv",
                "Show - S02E06.mkv",
                "Show - S02E07.mkv"
            ]
        ),
        vec![Some((2, 5, true)), Some((2, 6, true)), Some((2, 7, true))]
    );
}

#[test]
fn a_name_gives_every_episode_of_its_file() {
    let of = |rel: &str| {
        let show = super::parse_show(rel);
        let numbers = show.episodes.iter().map(|e| (e.season, e.number));
        numbers.collect::<Vec<_>>()
    };
    let two = vec![(1, 1), (1, 2)];
    let three = vec![(1, 1), (1, 2), (1, 3)];
    for name in [
        "Show S01E01E02.mkv",
        "Show S01E01-E02.mkv",
        "Show.S01.E01.E02.mkv",
        "Show S01E01-02.mkv",
        "Show S01E01 - E02 - Pilot.mkv",
        "Show S01E01+E02.mkv",
        "Show S01E01-S01E02.mkv",
        "Show S01E01S01E02.mkv",
        "Show 1x01x02.mkv",
        "Show 1x01-1x02.mkv",
        "Show 1x01-x02.mkv",
        "Show 1x01-02.mkv",
        "Show Season 1 Episode 1-2.mkv",
        "Season 1/Episodes 1-2.mkv",
        "Season 1/E01E02.mkv",
        "Season 1/E01-E02.mkv",
        "Season 1/E01-02.mkv",
    ] {
        assert_eq!(of(name), two, "{name}");
    }
    for name in [
        "Show S01E01E02E03.mkv",
        "Show S01E01-E03.mkv",
        "Show S01E01-03.mkv",
        "Show 1x01x02x03.mkv",
        "Show 1x01-1x03.mkv",
    ] {
        assert_eq!(of(name), three, "{name}");
    }
    // Not next to each other, and named one by one.
    assert_eq!(of("Show S01E01E03.mkv"), vec![(1, 1), (1, 3)]);
    // One episode.
    for name in [
        "Show S01E01 1080p.mkv",
        "Show S01E01-1080p.mkv",
        "Show S01E01-S02E01.mkv",
        "Show 1x01 1920x1080.mkv",
        "Show 1x01-720p.mkv",
        "Season 1/Episode 1 - 24 Hours.mkv",
    ] {
        assert_eq!(of(name), vec![(1, 1)], "{name}");
    }
}

#[test]
fn a_run_of_bare_numbers_can_hold_double_episodes() {
    let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let numbers = |files: &[&str]| -> Vec<Vec<i64>> {
        super::episodes_in_folder("Show", &names(files))
            .iter()
            .map(|show| show.episodes.iter().map(|e| e.number).collect())
            .collect()
    };
    assert_eq!(
        numbers(&[
            "[Group] Show - 01-02 [1080p].mkv",
            "[Group] Show - 03 [1080p].mkv",
            "[Group] Show - 04 [1080p].mkv",
        ]),
        vec![vec![1, 2], vec![3], vec![4]]
    );
    // An episode that two files hold is no run.
    assert_eq!(
        numbers(&["Show 01-02.mkv", "Show 02.mkv", "Show 03.mkv"]),
        vec![Vec::<i64>::new(), vec![], vec![]]
    );
}
