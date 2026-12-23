//! The insights' arithmetic, one rule at a time.

use super::*;
use moss_playback::history::logic::MODE_REMUX;

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;
const T0: i64 = 1_800_000_000_000;

fn row(id: &str, user: &str, owner: &str, started: i64, watch: i64, done: bool) -> Row {
    Row {
        session_id: id.to_string(),
        user_id: user.to_string(),
        owner_kind: "movie".to_string(),
        owner_id: owner.to_string(),
        library_id: "l1".to_string(),
        mode: MODE_REMUX.to_string(),
        started_at: Timestamp(T0 + started),
        last_seen_at: Timestamp(T0 + started + watch),
        ended_at: Some(Timestamp(T0 + started + watch)),
        watch_ms: watch,
        completed: done,
        ..Row::default()
    }
}

fn filter(from: i64, to: i64) -> Filter {
    Filter {
        from: Timestamp(T0 + from),
        to: Timestamp(T0 + to),
        ..Filter::default()
    }
}

#[test]
fn a_viewing_that_began_before_the_range_is_not_a_play_of_it() {
    let rows = vec![
        // Began a day before the range, continued in it.
        row("a", "u", "m1", -2 * HOUR, 40 * MIN, false),
        row("b", "u", "m1", 3 * HOUR, 40 * MIN, false),
        // Began in the range.
        row("c", "u", "m2", HOUR, 40 * MIN, false),
        // Began in the range but is too short and not completed.
        row("d", "u", "m3", HOUR, 10_000, false),
    ];
    let plays = plays(&rows, &filter(0, DAY));
    assert_eq!(plays.len(), 1);
    assert_eq!(plays[0].owner_id, "m2");
}

#[test]
fn a_play_counts_in_the_library_and_method_of_its_sessions() {
    let mut first = row("a", "u", "m1", 0, 10 * MIN, false);
    first.mode = MODE_TRANSCODE.to_string();
    let mut second = row("b", "u", "m1", HOUR, 20 * MIN, false);
    second.library_id = "l2".to_string();
    let rows = vec![first, second];
    let all = plays(&rows, &filter(0, DAY));
    assert_eq!(all.len(), 1);
    // The first session's library, the longest session's method.
    assert_eq!(all[0].library_id, "l1");
    assert!(all[0].direct);
    assert_eq!(all[0].watch_ms, 30 * MIN);
    let mut l2 = filter(0, DAY);
    l2.library_id = Some("l2".to_string());
    assert!(plays(&rows, &l2).is_empty());
}

#[test]
fn a_play_with_copied_video_is_direct() {
    let mut audio_only = row("a", "u", "m1", 0, 10 * MIN, false);
    audio_only.mode = MODE_TRANSCODE.to_string();
    audio_only.play_method = METHOD_DIRECT_STREAM.to_string();
    let all = plays(&[audio_only], &filter(0, DAY));
    assert!(all[0].direct);
    assert_eq!(all[0].method, METHOD_DIRECT_STREAM);
}

#[test]
fn every_play_lands_in_one_bucket() {
    let rows: Vec<Row> = (0..48)
        .map(|h| {
            row(
                &format!("s{h}"),
                "u",
                &format!("m{h}"),
                h * HOUR,
                MIN,
                false,
            )
        })
        .collect();
    let all = plays(&rows, &filter(0, 2 * DAY));
    let starts = super::buckets::starts(
        Timestamp(T0),
        Timestamp(T0 + 2 * DAY),
        Tz::UTC,
        super::buckets::Bucket::Day,
    );
    let points = playback_series(&all, &starts, Timestamp(T0), Timestamp(T0 + 2 * DAY));
    assert_eq!(points.len(), starts.len());
    let total: i64 = points.iter().map(|p| p.movie_plays + p.episode_plays).sum();
    assert_eq!(total, 48);
    let methods: i64 = points
        .iter()
        .map(|p| p.direct_plays + p.transcode_plays)
        .sum();
    assert_eq!(methods, 48);
    assert_eq!(hours(&all, Tz::UTC).iter().sum::<i64>(), 48);
}

#[test]
fn ranking_and_unfinished() {
    let mut stats: BTreeMap<String, Stat> = BTreeMap::new();
    let stat = |plays, watch_ms, viewers, completed| Stat {
        plays,
        watch_ms,
        viewers,
        completed,
    };
    stats.insert("a".into(), stat(5, 10, 1, 5));
    stats.insert("b".into(), stat(3, 50, 3, 0));
    stats.insert("c".into(), stat(4, 20, 2, 1));
    stats.insert("d".into(), stat(2, 99, 1, 0));
    let names = |list: Vec<(String, Stat)>| list.into_iter().map(|(k, _)| k).collect::<Vec<_>>();
    assert_eq!(names(ranked(&stats, Sort::Plays)), ["a", "c", "b", "d"]);
    assert_eq!(names(ranked(&stats, Sort::Watch)), ["d", "b", "c", "a"]);
    assert_eq!(names(ranked(&stats, Sort::Viewers)), ["b", "c", "a", "d"]);
    // At least three plays; b left 3 of 3, c 3 of 4, a none.
    assert_eq!(names(unfinished(&stats, 3)), ["b", "c", "a"]);
}

#[test]
fn first_plays_after_the_add() {
    let key = |id: &str| TitleKey {
        kind: "movie",
        id: id.to_string(),
    };
    let rows = vec![
        row("a", "u", "m1", 2 * HOUR, MIN, false),
        row("b", "u", "m2", 6 * HOUR, MIN, false),
        row("c", "v", "m2", 5 * HOUR, MIN, false),
    ];
    let all = plays(&rows, &filter(0, DAY));
    let added = vec![
        (key("m1"), Timestamp(T0 + HOUR)),
        (key("m2"), Timestamp(T0)),
        (key("m3"), Timestamp(T0)),
    ];
    // m1 after 1 h, m2 after 5 h, m3 never: the median of 1 h and 5 h.
    assert_eq!(first_plays(&added, &all), (2, Some(3 * HOUR)));
    assert_eq!(first_plays(&added[2..], &all), (0, None));
    assert_eq!(median(&mut [5, 1, 3]), Some(3));
}

#[test]
fn resolutions_by_either_side() {
    assert_eq!(resolution(3840, 1600), "2160p");
    assert_eq!(resolution(3840, 2160), "2160p");
    assert_eq!(resolution(1920, 800), "1080p");
    assert_eq!(resolution(1440, 1080), "1080p");
    assert_eq!(resolution(1280, 720), "720p");
    assert_eq!(resolution(720, 576), "SD");
    assert_eq!(resolution(0, 0), "Unknown");
}

#[test]
fn a_failed_start_ended_without_bytes() {
    let mut r = row("a", "u", "m", 0, 0, false);
    assert!(failed_start(&r));
    r.bytes = 1;
    assert!(!failed_start(&r));
    r.bytes = 0;
    r.ended_at = None;
    assert!(!failed_start(&r), "an open session may still get its bytes");
}

#[test]
fn the_play_method_falls_back_to_the_mode() {
    let mut r = row("a", "u", "m", 0, MIN, false);
    assert_eq!(method(&r), METHOD_DIRECT_PLAY);
    r.mode = MODE_TRANSCODE.to_string();
    assert_eq!(method(&r), METHOD_TRANSCODE);
    r.play_method = METHOD_DIRECT_STREAM.to_string();
    assert_eq!(method(&r), METHOD_DIRECT_STREAM);
}

#[test]
fn label_counts_leave_out_small_and_unlabelled_rows() {
    let mut rows = [
        row("a", "u", "m", 0, MIN, false),
        row("b", "u", "m", 0, MIN, false),
        row("c", "u", "m", 0, MIN, false),
    ];
    rows[0].end_reason = "idle".to_string();
    rows[1].end_reason = "idle".to_string();
    rows[2].end_reason = "stopped".to_string();
    let all: Vec<&Row> = rows.iter().collect();
    let label = |r: &Row| Some(r.end_reason.clone());
    assert_eq!(
        label_counts(&all, label, 0),
        [("idle".to_string(), 2), ("stopped".to_string(), 1)]
    );
    assert_eq!(label_counts(&all, label, 2), [("idle".to_string(), 2)]);
    assert!(label_counts(&all, |_| None, 0).is_empty());
    assert_eq!(method_counts(&all), [3, 0, 0]);
}
