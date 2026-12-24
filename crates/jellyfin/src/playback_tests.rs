//! Contract tests of playback and watch state: PlaybackInfo, the file as a
//! stream, a subtitle and a download, the playback reports, played and
//! unplayed, user data and favorites.

use axum::body::Body;
use http::{header, Method, StatusCode};
use moss_catalog::testing::{episode, file_of, library_named, movie, season, series};
use moss_catalog::{Library, Movie, Series, VideoFile, KIND_MOVIES, KIND_SHOWS};
use moss_catalog::{OWNER_EPISODE, OWNER_MOVIE};
use moss_platform::timestamp::Timestamp;
use moss_playback::progress::Entry;
use serde_json::{json, Value};

use crate::browse_tests::DUNE_PROBE;
use crate::ids;
use crate::tests::{request, Answer, Harness, TEST_VTT};

/// The bytes of Dune's file on disk.
const BYTES: usize = 1000;

struct Fixture {
    h: Harness,
    token: String,
    alice: String,
    dune: Movie,
    dune_file: VideoFile,
    hidden: Movie,
    hidden_file: VideoFile,
    dark: Series,
    season_one: String,
    episodes: Vec<String>,
    _root: tempfile::TempDir,
}

fn content() -> Vec<u8> {
    (0..BYTES).map(|i| (i % 251) as u8).collect()
}

/// `library`'s files are under `root`.
async fn root_at(h: &Harness, library: &Library, root: &std::path::Path) {
    h.db.query("UPDATE libraries SET root_path = ? WHERE id = ?")
        .bind(root.to_string_lossy().into_owned())
        .bind(library.id.clone())
        .execute(h.db.db())
        .await
        .expect("root");
}

/// A probed file of `owner` with Dune's tracks, `duration_ms` long, with
/// bytes on disk under `root`.
async fn playable_file(
    h: &Harness,
    kind: &str,
    owner: &str,
    library: &Library,
    root: &std::path::Path,
    rel: &str,
    duration_ms: i64,
) -> VideoFile {
    let file = file_of(&h.store, kind, owner, library, rel, true).await;
    h.db.query("UPDATE video_files SET duration_ms = ?, container = ?, size = ? WHERE id = ?")
        .bind(duration_ms)
        .bind("matroska")
        .bind(BYTES as i64)
        .bind(file.id.clone())
        .execute(h.db.db())
        .await
        .expect("probe");
    h.db.query("INSERT INTO video_file_media (file_id, media_info) VALUES (?, ?)")
        .bind(file.id.clone())
        .bind(DUNE_PROBE)
        .execute(h.db.db())
        .await
        .expect("media info");
    std::fs::write(root.join(rel), content()).expect("file");
    file
}

async fn fixture() -> Fixture {
    let h = Harness::new(None).await;
    let alice = h.user("alice", false).await;
    let root = tempfile::tempdir().expect("root");
    let films = library_named(&h.store, "Films", KIND_MOVIES).await;
    let shows = library_named(&h.store, "Shows", KIND_SHOWS).await;
    let secret = library_named(&h.store, "Secret", KIND_MOVIES).await;
    for library in [&films, &shows, &secret] {
        root_at(&h, library, root.path()).await;
    }
    h.grants.set(&alice.id, &[&films.id, &shows.id]);

    let dune = movie(&h.store, &films, "Dune", 2021).await;
    let dune_file = playable_file(
        &h,
        OWNER_MOVIE,
        &dune.id,
        &films,
        root.path(),
        "Dune (2021).mkv",
        7_200_000,
    )
    .await;
    let hidden = movie(&h.store, &secret, "Hidden", 2000).await;
    let hidden_file = playable_file(
        &h,
        OWNER_MOVIE,
        &hidden.id,
        &secret,
        root.path(),
        "Hidden.mkv",
        7_200_000,
    )
    .await;

    let dark = series(&h.store, &shows, "Dark", 2017).await;
    let one = season(&h.store, &dark, 1).await;
    let two = season(&h.store, &dark, 2).await;
    let mut episodes = Vec::new();
    for (season, number) in [(&one, 1), (&one, 2), (&two, 1)] {
        let e = episode(&h.store, season, number, &format!("Episode {number}")).await;
        playable_file(
            &h,
            OWNER_EPISODE,
            &e.id,
            &shows,
            root.path(),
            &format!("{}.mkv", e.id),
            2_700_000,
        )
        .await;
        episodes.push(e.id);
    }

    let token = h.token("alice").await;
    Fixture {
        h,
        token,
        alice: alice.id,
        dune,
        dune_file,
        hidden,
        hidden_file,
        dark,
        season_one: one.id,
        episodes,
        _root: root,
    }
}

/// A device that plays Matroska with HEVC up to 5.1, 10 bits and HDR10, and
/// AAC or E-AC-3, and takes SRT subtitles as files.
fn device() -> Value {
    json!({
        "MaxStreamingBitrate": 120000000,
        "DirectPlayProfiles": [
            {"Container": "mkv,mp4", "Type": "Video", "VideoCodec": "h264,hevc", "AudioCodec": "aac,eac3"}
        ],
        "CodecProfiles": [
            {"Type": "Video", "Codec": "hevc", "Conditions": [
                {"Condition": "LessThanEqual", "Property": "VideoLevel", "Value": "153"},
                {"Condition": "LessThanEqual", "Property": "VideoBitDepth", "Value": "10"},
                {"Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR|HDR10"}
            ]}
        ],
        "SubtitleProfiles": [
            {"Format": "srt", "Method": "External"},
            {"Format": "pgssub", "Method": "Embed"}
        ]
    })
}

impl Fixture {
    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> Answer {
        let builder = request(method, path).header("X-Emby-Token", &self.token);
        let request = match body {
            Some(body) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string())),
            None => builder.body(Body::empty()),
        };
        self.h.send(request.unwrap()).await
    }

    async fn ok(&self, method: Method, path: &str, body: Option<Value>) -> Value {
        let answer = self.send(method, path, body).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.body);
        answer.json()
    }

    async fn info(&self, id: &str, body: Value) -> Value {
        self.ok(
            Method::POST,
            &format!("/Items/{id}/PlaybackInfo"),
            Some(body),
        )
        .await
    }

    async fn report(&self, path: &str, body: Value) {
        let answer = self.send(Method::POST, path, Some(body)).await;
        assert_eq!(
            answer.status,
            StatusCode::NO_CONTENT,
            "{path}: {}",
            answer.body
        );
    }

    async fn stored(&self, kind: &str, id: &str) -> Option<Entry> {
        self.h
            .context
            .media
            .progress
            .store()
            .get(&self.alice, kind, id)
            .await
            .ok()
    }

    fn source_id(&self) -> String {
        ids::media_source(&self.dune_file.id)
    }

    fn listed(&self, session: &str) -> bool {
        self.h
            .context
            .playback
            .sessions
            .is_listed_for(session, &self.alice, Timestamp::now())
    }

    fn open_sessions(&self) -> usize {
        self.h
            .context
            .playback
            .sessions
            .snapshot(Timestamp::now())
            .len()
    }
}

// --- PlaybackInfo --------------------------------------------------------------

#[tokio::test]
async fn playback_info_offers_a_fitting_file_for_direct_play() {
    let f = fixture().await;
    let answer = f
        .info(
            &f.dune.id,
            json!({"UserId": f.alice, "DeviceProfile": device()}),
        )
        .await;
    assert!(answer.get("ErrorCode").is_none(), "{answer}");
    let session = answer["PlaySessionId"]
        .as_str()
        .expect("session")
        .to_string();
    assert!(f.listed(&session), "the start opened a moss session");
    let sources = answer["MediaSources"].as_array().expect("sources");
    assert_eq!(sources.len(), 1);
    let source = &sources[0];
    assert_eq!(source["Id"], json!(f.source_id()));
    assert_eq!(source["SupportsDirectPlay"], json!(true));
    assert_eq!(source["SupportsDirectStream"], json!(true));
    assert_eq!(source["SupportsTranscoding"], json!(false));
    assert_eq!(
        source["DirectStreamUrl"],
        json!(format!(
            "/Videos/{}/stream.mkv?Static=true&MediaSourceId={}&PlaySessionId={session}&ApiKey={}",
            f.dune.id,
            f.source_id(),
            f.token
        ))
    );
    let streams = source["MediaStreams"].as_array().expect("streams");
    assert_eq!(streams[3]["DeliveryMethod"], json!("External"));
    assert_eq!(streams[3]["IsExternal"], json!(false));
    assert_eq!(streams[3]["SupportsExternalStream"], json!(true));
    assert_eq!(
        streams[3]["DeliveryUrl"],
        json!(format!(
            "/Videos/{}/{}/Subtitles/3/0/Stream.srt?ApiKey={}",
            f.dune.id,
            f.source_id(),
            f.token
        ))
    );
    assert_eq!(streams[4]["DeliveryMethod"], json!("Embed"));
    assert!(streams[4].get("DeliveryUrl").is_none());
    // The same ids and numbering as the item's own sources.
    let item = f
        .ok(Method::GET, &format!("/Items/{}", f.dune.id), None)
        .await;
    let detail = &item["MediaSources"][0];
    assert_eq!(detail["Id"], source["Id"]);
    assert_eq!(
        detail["MediaStreams"][3]["DeliveryUrl"],
        streams[3]["DeliveryUrl"]
    );
}

#[tokio::test]
async fn playback_info_without_a_fit_is_no_compatible_stream() {
    let f = fixture().await;
    let h264_only = json!({"DirectPlayProfiles": [
        {"Container": "mkv", "Type": "Video", "VideoCodec": "h264"}
    ]});
    let mp4_only = json!({"DirectPlayProfiles": [{"Container": "mp4", "Type": "Video"}]});
    let sdr_only = json!({
        "DirectPlayProfiles": [{"Container": "mkv", "Type": "Video"}],
        "CodecProfiles": [{"Type": "Video", "Codec": "hevc", "Conditions": [
            {"Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR"}
        ]}]
    });
    let low_bitrate = json!({"DeviceProfile": device(), "MaxStreamingBitrate": 1_000_000});
    let no_direct = json!({"DeviceProfile": device(), "EnableDirectPlay": false});
    for body in [
        json!({"DeviceProfile": h264_only}),
        json!({"DeviceProfile": mp4_only}),
        json!({"DeviceProfile": sdr_only}),
        low_bitrate,
        no_direct,
    ] {
        let answer = f.info(&f.dune.id, body.clone()).await;
        assert_eq!(answer["MediaSources"], json!([]), "{body}");
        assert_eq!(answer["ErrorCode"], json!("NoCompatibleStream"), "{body}");
        assert!(answer["PlaySessionId"].is_string());
    }
    assert_eq!(f.open_sessions(), 0, "a refused start leaves no session");
}

#[tokio::test]
async fn playback_info_takes_a_media_source_in_either_form() {
    let f = fixture().await;
    let dashed = f.dune_file.id.clone();
    let body = json!({"DeviceProfile": device()});
    // The path names the media source.
    let answer = f.info(&f.source_id(), body.clone()).await;
    assert_eq!(answer["MediaSources"][0]["Id"], json!(f.source_id()));
    // MediaSourceId in the query, dashed and dashless, and in the body.
    for path in [
        format!("/Items/{}/PlaybackInfo?MediaSourceId={dashed}", f.dune.id),
        format!(
            "/Items/{}/PlaybackInfo?mediasourceid={}",
            f.dune.id,
            f.source_id().to_uppercase()
        ),
    ] {
        let answer = f.ok(Method::POST, &path, Some(body.clone())).await;
        assert_eq!(
            answer["MediaSources"][0]["Id"],
            json!(f.source_id()),
            "{path}"
        );
    }
    let answer = f
        .info(
            &f.dune.id,
            json!({
                "DeviceProfile": device(),
                "MediaSourceId": f.source_id(),
                "AudioStreamIndex": "1",
                "SubtitleStreamIndex": 4
            }),
        )
        .await;
    let source = &answer["MediaSources"][0];
    assert_eq!(source["DefaultAudioStreamIndex"], json!(1));
    assert_eq!(source["DefaultSubtitleStreamIndex"], json!(4));
    // A GET without a profile plays the file as it is.
    let answer = f
        .ok(
            Method::GET,
            &format!("/Items/{}/PlaybackInfo", f.dune.id),
            None,
        )
        .await;
    assert_eq!(answer["MediaSources"][0]["SupportsDirectPlay"], json!(true));
    // A source of another item, or of a library Alice may not see.
    for path in [
        format!(
            "/Items/{}/PlaybackInfo?MediaSourceId={}",
            f.dune.id, f.hidden_file.id
        ),
        format!("/Items/{}/PlaybackInfo", f.hidden.id),
        format!(
            "/Items/{}/PlaybackInfo",
            ids::media_source(&f.hidden_file.id)
        ),
    ] {
        let answer = f.send(Method::POST, &path, Some(body.clone())).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
    }
}

// --- the file ------------------------------------------------------------------

#[tokio::test]
async fn a_static_stream_plays_without_playback_info() {
    let f = fixture().await;
    let path = format!(
        "/Videos/{}/stream.mkv?Static=true&MediaSourceId={}&PlaySessionId=infuse-own&api_key={}",
        f.dune.id,
        f.source_id(),
        f.token
    );
    let whole = f.h.get(&path).await;
    assert_eq!(whole.status, StatusCode::OK, "{}", whole.body);
    assert_eq!(whole.bytes, content());
    assert!(whole.headers.get(header::CONTENT_ENCODING).is_none());
    assert_eq!(
        whole.headers[header::CONTENT_LENGTH],
        BYTES.to_string().as_str()
    );
    assert!(whole.headers.contains_key(header::ETAG));
    assert!(whole.headers[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("video/"));

    let ranged =
        f.h.send(
            request(Method::GET, &path)
                .header(header::RANGE, "bytes=10-19")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(ranged.status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(ranged.bytes, content()[10..20].to_vec());
    assert_eq!(ranged.headers[header::CONTENT_RANGE], "bytes 10-19/1000");

    let stale =
        f.h.send(
            request(Method::GET, &path)
                .header(header::RANGE, "bytes=10-19")
                .header(header::IF_RANGE, "\"not-the-etag\"")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(
        stale.status,
        StatusCode::OK,
        "a stale If-Range gets the whole file"
    );

    let head =
        f.h.send(request(Method::HEAD, &path).body(Body::empty()).unwrap())
            .await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.bytes.is_empty());
    assert_eq!(
        head.headers[header::CONTENT_LENGTH],
        BYTES.to_string().as_str()
    );

    // Any case, no container, the item id alone.
    let plain =
        f.h.get(&format!(
            "/videos/{}/STREAM?static=TRUE&ApiKey={}",
            f.dune.id, f.token
        ))
        .await;
    assert_eq!(plain.status, StatusCode::OK);
    assert_eq!(plain.bytes, content());
    // Infuse's own session is not a moss session: nothing is listed.
    assert_eq!(f.open_sessions(), 0);

    // Another library, another item's source, no token.
    for refused in [
        format!(
            "/Videos/{}/stream?Static=true&api_key={}",
            f.hidden.id, f.token
        ),
        format!(
            "/Videos/{}/stream?Static=true&MediaSourceId={}&api_key={}",
            f.dune.id,
            ids::media_source(&f.hidden_file.id),
            f.token
        ),
    ] {
        assert_eq!(
            f.h.get(&refused).await.status,
            StatusCode::NOT_FOUND,
            "{refused}"
        );
    }
    let anonymous = format!("/Videos/{}/stream?Static=true", f.dune.id);
    assert_eq!(f.h.get(&anonymous).await.status, StatusCode::UNAUTHORIZED);

    // Then a progress report of Infuse's own session is saved by the item.
    f.report(
        "/Sessions/Playing/Progress",
        json!({
            "ItemId": ids::media_source(&f.dune.id),
            "MediaSourceId": f.source_id(),
            "PlaySessionId": "infuse-own",
            "PositionTicks": 600_000_000_i64,
            "IsPaused": false
        }),
    )
    .await;
    let stored = f.stored(OWNER_MOVIE, &f.dune.id).await.expect("saved");
    assert_eq!(stored.position_ms, 60_000);
    assert_eq!(stored.duration_ms, 7_200_000);
    assert_eq!(stored.video_file_id, f.dune_file.id);
    assert!(!stored.watched);
}

#[tokio::test]
async fn a_stream_of_a_moss_session_counts_for_it() {
    let f = fixture().await;
    let answer = f.info(&f.dune.id, json!({"DeviceProfile": device()})).await;
    let url = answer["MediaSources"][0]["DirectStreamUrl"]
        .as_str()
        .unwrap()
        .to_string();
    let before = f.h.context.playback.counter.total();
    let streamed = f.h.get(&url).await;
    assert_eq!(streamed.status, StatusCode::OK, "{}", streamed.body);
    assert_eq!(streamed.bytes, content());
    assert_eq!(f.h.context.playback.counter.total() - before, BYTES as u64);
}

#[tokio::test]
async fn a_download_follows_the_library_grants() {
    let f = fixture().await;
    let answer = f
        .send(Method::GET, &format!("/Items/{}/Download", f.dune.id), None)
        .await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.bytes, content());
    assert!(answer.headers[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .starts_with("attachment"));
    let head = f
        .send(
            Method::HEAD,
            &format!("/Items/{}/Download", f.source_id()),
            None,
        )
        .await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.bytes.is_empty());
    let hidden = f
        .send(
            Method::GET,
            &format!("/Items/{}/Download", f.hidden.id),
            None,
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let anonymous = f.h.get(&format!("/Items/{}/Download", f.dune.id)).await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
}

// --- subtitles -----------------------------------------------------------------

#[tokio::test]
async fn a_text_subtitle_comes_whole_with_its_length() {
    let f = fixture().await;
    let base = format!("/Videos/{}/{}/Subtitles", f.dune.id, f.source_id());
    let srt = f
        .send(Method::GET, &format!("{base}/3/0/Stream.srt"), None)
        .await;
    assert_eq!(srt.status, StatusCode::OK, "{}", srt.body);
    assert_eq!(
        srt.body,
        "1\n00:00:01,000 --> 00:00:02,000\nOne\n\n2\n00:00:03,000 --> 00:00:04,500\n<i>Two</i>\n\n"
    );
    assert_eq!(
        srt.headers[header::CONTENT_LENGTH],
        srt.bytes.len().to_string().as_str()
    );
    assert_eq!(srt.headers[header::CONTENT_TYPE], "application/x-subrip");
    assert!(srt.headers.get(header::CONTENT_ENCODING).is_none());
    assert!(srt.headers.get(header::TRANSFER_ENCODING).is_none());

    let vtt =
        f.h.get(&format!(
            "/videos/{}/{}/subtitles/3/stream.VTT?api_key={}",
            f.dune.id, f.dune_file.id, f.token
        ))
        .await;
    assert_eq!(vtt.status, StatusCode::OK, "{}", vtt.body);
    assert_eq!(vtt.body, TEST_VTT);
    assert_eq!(
        vtt.headers[header::CONTENT_LENGTH],
        vtt.bytes.len().to_string().as_str()
    );

    // From 2 s: the first cue is over, the second counts from there.
    let later = f
        .send(Method::GET, &format!("{base}/3/20000000/Stream.srt"), None)
        .await;
    assert_eq!(
        later.body,
        "1\n00:00:01,000 --> 00:00:02,500\n<i>Two</i>\n\n"
    );

    // A picture subtitle, no such stream, a format moss does not convert to.
    for (path, status) in [
        (format!("{base}/4/0/Stream.srt"), StatusCode::NOT_FOUND),
        (format!("{base}/9/0/Stream.srt"), StatusCode::NOT_FOUND),
        (format!("{base}/3/0/Stream.ass"), StatusCode::BAD_REQUEST),
        (format!("{base}/3/0/Stream.ttml"), StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(
            f.send(Method::GET, &path, None).await.status,
            status,
            "{path}"
        );
    }
    let hidden = format!(
        "/Videos/{}/{}/Subtitles/3/0/Stream.srt",
        f.hidden.id,
        ids::media_source(&f.hidden_file.id)
    );
    assert_eq!(
        f.send(Method::GET, &hidden, None).await.status,
        StatusCode::NOT_FOUND
    );
}

// --- reports -------------------------------------------------------------------

#[tokio::test]
async fn a_report_without_a_position_keeps_the_bookmark() {
    let f = fixture().await;
    let item = json!(f.dune.id);
    f.report(
        "/Sessions/Playing",
        json!({"ItemId": item, "PositionTicks": 300_000_000_i64}),
    )
    .await;
    for body in [
        json!({"ItemId": item, "PositionTicks": 0}),
        json!({"ItemId": item}),
    ] {
        f.report("/Sessions/Playing/Stopped", body).await;
    }
    let stored = f.stored(OWNER_MOVIE, &f.dune.id).await.expect("kept");
    assert_eq!(stored.position_ms, 30_000);
    // Reports always answer 204, even about nothing known.
    for body in [
        json!({"ItemId": "nope", "PositionTicks": 10}),
        json!({"ItemId": f.hidden.id, "PositionTicks": 10}),
        json!({}),
    ] {
        f.report("/Sessions/Playing/Progress", body).await;
    }
    assert!(f.stored(OWNER_MOVIE, &f.hidden.id).await.is_none());
    let not_json =
        f.h.send(
            request(Method::POST, "/Sessions/Playing/Progress")
                .header("X-Emby-Token", &f.token)
                .body(Body::from("{"))
                .unwrap(),
        )
        .await;
    assert_eq!(not_json.status, StatusCode::NO_CONTENT);
    let ping = f
        .send(Method::POST, "/Sessions/Playing/Ping?playSessionId=x", None)
        .await;
    assert_eq!(ping.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_watched_item_stays_watched_after_a_later_low_report() {
    let f = fixture().await;
    let played = f
        .ok(
            Method::POST,
            &format!("/UserPlayedItems/{}", f.dune.id),
            None,
        )
        .await;
    assert_eq!(played["Played"], json!(true));
    f.report(
        "/Sessions/Playing/Progress",
        json!({"ItemId": f.dune.id, "PositionTicks": 100_000_000_i64}),
    )
    .await;
    let stored = f.stored(OWNER_MOVIE, &f.dune.id).await.expect("stored");
    assert!(stored.watched && stored.replay);
    assert_eq!(stored.position_ms, 10_000);

    // A place that an app sets on its own keeps the mark too, and resumes.
    let data = f
        .ok(
            Method::POST,
            &format!("/UserItems/{}/UserData", f.dune.id),
            Some(json!({"PlaybackPositionTicks": 200_000_000_i64})),
        )
        .await;
    assert_eq!(data["Played"], json!(true));
    assert_eq!(data["PlaybackPositionTicks"], json!(200_000_000_i64));
}

#[tokio::test]
async fn stopped_ends_the_moss_session_it_names() {
    let f = fixture().await;
    let answer = f.info(&f.dune.id, json!({"DeviceProfile": device()})).await;
    let session = answer["PlaySessionId"].as_str().unwrap().to_string();
    f.report(
        "/Sessions/Playing/Progress",
        json!({"ItemId": f.dune.id, "PlaySessionId": session, "PositionTicks": 50_000_000_i64}),
    )
    .await;
    assert!(f.listed(&session));
    f.report(
        "/Sessions/Playing/Stopped",
        json!({"ItemId": f.dune.id, "PlaySessionId": session, "PositionTicks": 60_000_000_i64}),
    )
    .await;
    assert!(!f.listed(&session), "the session is over");
    let stored = f.stored(OWNER_MOVIE, &f.dune.id).await.expect("stored");
    assert_eq!(stored.position_ms, 6_000);
}

/// The user's other devices hear once that a play ended, with or without a
/// moss session.
#[tokio::test]
async fn stopped_is_announced_without_a_session_too() {
    let f = fixture().await;
    let answer = f.info(&f.dune.id, json!({"DeviceProfile": device()})).await;
    let session = answer["PlaySessionId"].as_str().unwrap().to_string();
    let mut changes = f.h.db.changes().subscribe();
    let told = |changes: &mut tokio::sync::broadcast::Receiver<moss_platform::changes::Batch>| {
        std::iter::from_fn(|| changes.try_recv().ok())
            .flat_map(|batch| batch.to_vec())
            .collect::<Vec<_>>()
    };
    let mine = [moss_platform::changes::Change::progress(
        &f.alice, &f.dune.id,
    )];
    let at = |ticks: i64| json!({"ItemId": f.dune.id, "PositionTicks": ticks});

    f.report("/Sessions/Playing/Progress", at(50_000_000)).await;
    assert_eq!(told(&mut changes), mine, "the first progress");
    f.report("/Sessions/Playing/Progress", at(60_000_000)).await;
    assert_eq!(told(&mut changes), [], "a position that moves on");
    f.report("/Sessions/Playing/Stopped", at(70_000_000)).await;
    assert_eq!(told(&mut changes), mine, "the end");
    // Another user's or an unknown item is not announced.
    f.report(
        "/Sessions/Playing/Stopped",
        json!({"ItemId": f.hidden.id, "PlaySessionId": session, "PositionTicks": 10}),
    )
    .await;
    assert!(
        !told(&mut changes)
            .iter()
            .any(|change| change.id == f.hidden.id),
        "a hidden item"
    );
}

// --- played, user data, favorites ----------------------------------------------

#[tokio::test]
async fn played_and_unplayed_mark_a_movie() {
    let f = fixture().await;
    let path = format!("/Users/{}/PlayedItems/{}", f.alice, f.dune.id);
    let played = f.ok(Method::POST, &path, None).await;
    assert_eq!(played["Played"], json!(true));
    assert_eq!(played["ItemId"], json!(f.dune.id));
    assert!(f.stored(OWNER_MOVIE, &f.dune.id).await.unwrap().watched);
    let unplayed = f
        .ok(
            Method::DELETE,
            &format!("/UserPlayedItems/{}", f.dune.id),
            None,
        )
        .await;
    assert_eq!(unplayed["Played"], json!(false));
    assert!(f.stored(OWNER_MOVIE, &f.dune.id).await.is_none());
    let hidden = f
        .send(
            Method::POST,
            &format!("/UserPlayedItems/{}", f.hidden.id),
            None,
        )
        .await;
    assert_eq!(hidden.status, StatusCode::NOT_FOUND);
    let other_user = f
        .send(
            Method::POST,
            &format!("/Users/{}/PlayedItems/{}", "0".repeat(32), f.dune.id),
            None,
        )
        .await;
    assert_eq!(other_user.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn played_and_unplayed_mark_every_episode_of_a_series_or_season() {
    let f = fixture().await;
    let season = f
        .ok(
            Method::POST,
            &format!("/UserPlayedItems/{}", f.season_one),
            None,
        )
        .await;
    assert_eq!(season["Played"], json!(true));
    assert_eq!(season["UnplayedItemCount"], json!(0));
    assert!(
        f.stored(OWNER_EPISODE, &f.episodes[0])
            .await
            .unwrap()
            .watched
    );
    assert!(f.stored(OWNER_EPISODE, &f.episodes[2]).await.is_none());

    let series = f
        .ok(
            Method::POST,
            &format!("/UserPlayedItems/{}", f.dark.id),
            None,
        )
        .await;
    assert_eq!(series["Played"], json!(true));
    assert_eq!(series["UnplayedItemCount"], json!(0));
    for episode in &f.episodes {
        assert!(f.stored(OWNER_EPISODE, episode).await.unwrap().watched);
    }
    let cleared = f
        .ok(
            Method::DELETE,
            &format!("/UserPlayedItems/{}", f.dark.id),
            None,
        )
        .await;
    assert_eq!(cleared["Played"], json!(false));
    assert_eq!(cleared["UnplayedItemCount"], json!(3));
    for episode in &f.episodes {
        assert!(f.stored(OWNER_EPISODE, episode).await.is_none());
    }
}

#[tokio::test]
async fn user_data_sets_the_position_and_played() {
    let f = fixture().await;
    let path = format!("/UserItems/{}/UserData", f.dune.id);
    let data = f
        .ok(
            Method::POST,
            &path,
            Some(json!({"PlaybackPositionTicks": 300_000_000_i64})),
        )
        .await;
    assert_eq!(data["Played"], json!(false));
    assert_eq!(data["PlaybackPositionTicks"], json!(300_000_000_i64));
    let data = f
        .ok(
            Method::POST,
            &format!("/Users/{}/Items/{}/UserData", f.alice, f.dune.id),
            Some(json!({"Played": true})),
        )
        .await;
    assert_eq!(data["Played"], json!(true));
    let data = f
        .ok(
            Method::POST,
            &path,
            Some(json!({"Played": false, "PlaybackPositionTicks": 0})),
        )
        .await;
    assert_eq!(data["Played"], json!(false));
    assert!(f.stored(OWNER_MOVIE, &f.dune.id).await.is_none());
    // Played on a series marks its episodes.
    let series = f
        .ok(
            Method::POST,
            &format!("/UserItems/{}/UserData", f.dark.id),
            Some(json!({"Played": true})),
        )
        .await;
    assert_eq!(series["UnplayedItemCount"], json!(0));
}

#[tokio::test]
async fn favorites_change_nothing() {
    let f = fixture().await;
    for (method, path) in [
        (Method::POST, format!("/UserFavoriteItems/{}", f.dune.id)),
        (Method::DELETE, format!("/UserFavoriteItems/{}", f.dune.id)),
        (
            Method::POST,
            format!("/Users/{}/FavoriteItems/{}", f.alice, f.dark.id),
        ),
    ] {
        let data = f.ok(method, &path, None).await;
        assert_eq!(data["IsFavorite"], json!(false), "{path}");
    }
    assert!(f.stored(OWNER_MOVIE, &f.dune.id).await.is_none());
    let encodings = f
        .send(Method::DELETE, "/Videos/ActiveEncodings", None)
        .await;
    assert_eq!(encodings.status, StatusCode::NO_CONTENT);
}
