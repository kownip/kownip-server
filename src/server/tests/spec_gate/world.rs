//! The app the areas send their requests to: real router, every optional
//! feature on, made-up data. It is built through the API (libraries, scan,
//! metadata from the TMDB stand-in) and the stores where the API has no route.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use super::{get, post, Gate};
use crate::app::tests::ProbeAnything;
use crate::app::Deps;
use kownip_mocks::tmdb;
use moss_platform::secrets::Secret;
use moss_vodengine::storage::stream::OnDemand;
use moss_vodengine::MediaInfo;

/// What every file holds: one video track, two audio tracks, two text
/// subtitles, one picture subtitle, chapters and a font.
fn rich_info(id: &str) -> MediaInfo {
    serde_json::from_value(json!({
        "id": id, "container": "matroska", "version": "v1", "size_bytes": 40_000,
        "duration_ms": 600_000, "bitrate_bps": 8_500_000,
        "tracks": [
            {"index": 0, "number": 1, "type": "video", "codec": "avc1.640028", "codec_name": "h264",
             "default": true, "duration_ms": 600_000, "bitrate_bps": 8_000_000,
             "video": {"width": 1920, "height": 1080, "frame_rate": 23.976}},
            {"index": 1, "number": 1, "type": "audio", "codec": "mp4a.40.2", "codec_name": "aac",
             "language": "eng", "title": "Stereo", "default": true, "duration_ms": 600_000,
             "audio": {"channels": 2, "sample_rate": 48_000, "layout": "stereo"}},
            {"index": 2, "number": 2, "type": "audio", "codec": "ec-3", "codec_name": "eac3",
             "language": "ger", "duration_ms": 600_000,
             "audio": {"channels": 6, "sample_rate": 48_000, "layout": "5.1"}},
            {"index": 3, "number": 1, "type": "subtitle", "codec_name": "subrip",
             "subtitle_format": "srt", "language": "eng", "default": true, "duration_ms": 600_000},
            {"index": 4, "number": 2, "type": "subtitle", "codec_name": "subrip",
             "subtitle_format": "srt", "language": "ger", "forced": true, "duration_ms": 600_000},
            {"index": 5, "number": 3, "type": "subtitle", "codec_name": "hdmv_pgs_subtitle",
             "subtitle_format": "pgs", "language": "eng", "duration_ms": 600_000}
        ],
        "extra": {"chapters": [
            {"start_ms": 0, "end_ms": 60_000, "title": "Intro"},
            {"start_ms": 60_000, "end_ms": 560_000, "title": "Part A"},
            {"start_ms": 560_000, "end_ms": 600_000, "title": "End Credits"}
        ], "attachments": [
            {"index": 0, "name": "Sans.ttf", "mime_type": "font/ttf", "size_bytes": 900, "offset": 100}
        ]}
    }))
    .expect("media info")
}

pub(super) struct World {
    pub g: Gate,
    pub engine: Arc<ProbeAnything>,
    pub _tmdb: tmdb::Server,
    pub films: String,
    pub shows: String,
    pub spare: String,
    pub films_dir: PathBuf,
    pub shows_dir: PathBuf,
    pub batman: String,
    pub batman_returns: String,
    pub dune: String,
    pub series: String,
    pub season: String,
    pub episode: String,
    pub episode2: String,
    pub batman_file: String,
    pub dune_file: String,
    pub episode_file: String,
    pub collection: String,
    pub person: String,
}

const MOVIE_FILES: &[&str] = &[
    "Batman (1989)/Batman (1989).mkv",
    "Batman Returns (1992)/Batman Returns (1992).mkv",
    "Amélie (2001)/Amélie (2001).mkv",
];

const SHOW_FILES: &[&str] = &[
    "Breaking Bad (2008)/Season 01/Breaking Bad - S01E01 - Pilot.mkv",
    "Breaking Bad (2008)/Season 01/Breaking Bad - S01E02 - Cat's in the Bag.mkv",
    // No episode number: the scan leaves it out and says so (`skipped`).
    "Extras/Behind the scenes.mp4",
];

impl World {
    pub(super) async fn build() -> World {
        World::build_with(|_| {}).await
    }

    pub(super) async fn build_with(extra: impl FnOnce(&mut moss_config::Config)) -> World {
        World::build_over(Vec::new(), extra).await
    }

    /// A world whose TMDB knows `titles` only; none is the built-in ones.
    pub(super) async fn build_over(
        titles: Vec<tmdb::Title>,
        extra: impl FnOnce(&mut moss_config::Config),
    ) -> World {
        let tmdb = tmdb::Server::start(titles).await;
        let (url, tvdb) = (tmdb.url().to_string(), tmdb.tvdb_url());
        let mut engine = ProbeAnything::new(rich_info);
        engine.transcode = serde_json::from_value(json!({"hwaccel": "qsv", "hw_backends": [
            {"Name": "qsv", "Usable": true, "Codecs": ["h264"], "Speed": 6.5, "FirstSegment": 1.1},
            {"Name": "vaapi", "Reason": "device_missing", "Detail": "no render node"},
            {"Name": "nvenc", "Reason": "testing"}]}))
        .expect("capabilities");
        let engine = Arc::new(engine);
        let deps = Deps {
            engine: Some(Arc::clone(&engine) as Arc<dyn moss_vodengine::Engine>),
            ..Deps::default()
        };
        let g = Gate::with(deps, move |cfg| {
            cfg.tmdb_api_key = Secret::new("stub-key");
            cfg.tmdb_base_url = url;
            cfg.tvdb_api_key = Secret::new("stub-key");
            cfg.tvdb_base_url = tvdb;
            extra(cfg);
        })
        .await;
        let films_dir = g.env.scratch_dir("films");
        let shows_dir = g.env.scratch_dir("shows");
        let spare_dir = g.env.scratch_dir("spare");
        for (dir, files) in [(&films_dir, MOVIE_FILES), (&shows_dir, SHOW_FILES)] {
            for file in files {
                let path = dir.join(file);
                std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
                std::fs::write(path, format!("video-{file}")).expect("write");
            }
        }
        let films = Self::library(&g, "Films", "movies", &films_dir).await;
        // Dune streams from a Usenet provider that no client has: an import
        // left its stream mark, and the scan adds it.
        let dune_id = moss_catalog::new_id();
        let stream = serde_json::to_string(&OnDemand::Usenet {
            file_id: dune_id.clone(),
            layout_key: "0123456789abcdef01234567".into(),
            size: 40_000,
            name: "Dune.mkv".into(),
            job: None,
            client: None,
        })
        .expect("stream");
        moss_catalog::file_quality::put_stream_mark(
            &g.env.app.db,
            &films,
            "Dune (2021)/Dune (2021).mkv",
            "Dune.2021.1080p.WEB-DL.H.264-GRP",
            None,
            None,
            moss_catalog::file_quality::StreamMark {
                stream: &stream,
                file_id: &dune_id,
            },
        )
        .await
        .expect("stream mark");
        let shows = Self::library(&g, "Shows", "shows", &shows_dir).await;
        let spare = Self::library(&g, "Spare", "movies", &spare_dir).await;
        for library in [&films, &shows] {
            Self::job(&g, &format!("/api/v1/libraries/{library}/scan")).await;
            Self::job(&g, &format!("/api/v1/libraries/{library}/metadata/refresh")).await;
        }
        let mut world = World {
            g,
            engine,
            _tmdb: tmdb,
            films,
            shows,
            spare,
            films_dir,
            shows_dir,
            batman: String::new(),
            batman_returns: String::new(),
            dune: String::new(),
            series: String::new(),
            season: String::new(),
            episode: String::new(),
            episode2: String::new(),
            batman_file: String::new(),
            dune_file: String::new(),
            episode_file: String::new(),
            collection: String::new(),
            person: String::new(),
        };
        world.find_titles().await;
        world.decorate().await;
        world
    }

    async fn library(g: &Gate, name: &str, kind: &str, dir: &std::path::Path) -> String {
        let made = g
            .send(
                post("/api/v1/libraries")
                    .json(json!({"name": name, "kind": kind, "root_path": dir})),
                201,
            )
            .await;
        made.s("id")
    }

    /// Starts the job at `path` (a POST) and waits for it to finish.
    pub(super) async fn job(g: &Gate, path: &str) {
        let (status, body, _) = g.env.call(http::Method::POST, path, None).await;
        assert_eq!(status, 202, "POST {path}: {body}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let (_, job, _) = g.env.call(http::Method::GET, path, None).await;
            let state = job["state"].as_str().unwrap_or_default();
            if state == "completed" || state == "failed" {
                assert_eq!(state, "completed", "{path}: {job}");
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{path} did not finish: {job}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// Stores the image `kind` of the owner, as a metadata refresh does.
    pub(super) async fn art(&self, owner_kind: &str, owner_id: &str, kind: &str) {
        let app = &self.g.env.app;
        let file_path = format!("images/{owner_id}/{kind}.jpg");
        let path = std::path::Path::new(&app.config.data_dir).join(&file_path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, moss_catalog::image_sizes::testing::jpeg(1000, 1500)).expect("write");
        let image = moss_catalog::Image {
            owner_kind: owner_kind.to_string(),
            owner_id: owner_id.to_string(),
            kind: kind.to_string(),
            file_path,
            ..moss_catalog::Image::default()
        };
        app.store
            .replace_images(owner_kind, owner_id, kind, &[image])
            .await
            .expect("image");
    }

    /// Adds what the TMDB stand-in does not have: logos, season posters,
    /// stills, a cast with a photo, and HDR in one film.
    async fn decorate(&mut self) {
        let db = &self.g.env.app.db;
        db.query(
            "UPDATE tracks SET hdr_format = 'hdr10' WHERE video_file_id = ? AND type = 'video'",
        )
        .bind(self.batman_file.clone())
        .execute(db)
        .await
        .expect("hdr");
        for (owner, id, kind) in [
            (
                moss_catalog::OWNER_MOVIE,
                &self.batman,
                moss_catalog::IMAGE_LOGO,
            ),
            (
                moss_catalog::OWNER_SERIES,
                &self.series,
                moss_catalog::IMAGE_LOGO,
            ),
            (
                moss_catalog::OWNER_SEASON,
                &self.season,
                moss_catalog::IMAGE_POSTER,
            ),
            (
                moss_catalog::OWNER_EPISODE,
                &self.episode,
                moss_catalog::IMAGE_THUMB,
            ),
            (
                moss_catalog::OWNER_EPISODE,
                &self.episode,
                moss_catalog::IMAGE_STILL,
            ),
        ] {
            self.art(owner, id, kind).await;
        }
        let credit = |kind: &str, job: &str| moss_catalog::Credit {
            provider: "tmdb".into(),
            provider_id: "31".into(),
            credit_id: format!("c-{kind}"),
            name: "Ann Example".into(),
            original_name: "Ann Example".into(),
            kind: kind.into(),
            character: if kind == "cast" {
                "Vicki".into()
            } else {
                String::new()
            },
            department: if kind == "crew" {
                "Directing".into()
            } else {
                String::new()
            },
            job: job.into(),
            order: (kind == "cast").then_some(0),
            episode_count: 1,
            ..moss_catalog::Credit::default()
        };
        let credits = [credit("cast", ""), credit("crew", "Director")];
        let store = &self.g.env.app.store;
        for (owner, id) in [
            (moss_catalog::OWNER_MOVIE, &self.batman),
            (moss_catalog::OWNER_SERIES, &self.series),
            (moss_catalog::OWNER_SEASON, &self.season),
            (moss_catalog::OWNER_EPISODE, &self.episode),
        ] {
            let people = store
                .replace_credits(owner, id, "tmdb", &credits)
                .await
                .expect("credits");
            self.person = people[0].person_id.clone();
        }
        self.art(
            moss_catalog::OWNER_PERSON,
            &self.person,
            moss_catalog::IMAGE_PROFILE,
        )
        .await;
    }

    async fn find_titles(&mut self) {
        let page = self.g.send(get("/api/v1/titles").q("limit=100"), 200).await;
        let items = page.json["items"].as_array().cloned().unwrap_or_default();
        let id_of = |title: &str| -> String {
            items
                .iter()
                .find(|t| t["title"] == title)
                .and_then(|t| t["id"].as_str())
                .unwrap_or_else(|| panic!("no title {title} in {items:?}"))
                .to_string()
        };
        self.batman = id_of("Batman");
        self.batman_returns = id_of("Batman Returns");
        self.dune = id_of("Dune");
        self.series = id_of("Breaking Bad");
        let show = self
            .g
            .send(get("/api/v1/series/{id}").p("id", &self.series), 200)
            .await;
        self.season = show.json["seasons"][0]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let episodes = self
            .g
            .send(
                get("/api/v1/series/{id}/episodes").p("id", &self.series),
                200,
            )
            .await;
        let list: Vec<Value> = episodes.json["items"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        self.episode = list[0]["id"].as_str().unwrap_or_default().to_string();
        self.episode2 = list[1]["id"].as_str().unwrap_or_default().to_string();
        let file_of = async |movie: &str| {
            let movie = self
                .g
                .send(get("/api/v1/movies/{id}").p("id", movie), 200)
                .await;
            movie.json["files"][0]["id"]
                .as_str()
                .expect("a file")
                .to_string()
        };
        let files = (file_of(&self.batman).await, file_of(&self.dune).await);
        (self.batman_file, self.dune_file) = files;
        let episode = self
            .g
            .send(get("/api/v1/episodes/{id}").p("id", &self.episode), 200)
            .await;
        self.episode_file = episode.json["files"][0]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let collections = self.g.send(get("/api/v1/collections"), 200).await;
        self.collection = collections.json["items"][0]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
    }
}
