//! Starts playback: [`Service::start`] picks a file for a movie or an episode,
//! asks the selection package for a target, opens the session and returns a
//! signed URL the player can open. [`routes`] serves it as
//! `POST /api/v1/items/{id}/playback`. Everything it needs from storage, the
//! vod engine and the signer is a small consumer-defined trait so the rules
//! can be tested without a real engine. Port of `internal/playback/start`.

pub mod delivery;
pub mod facts;
pub mod routes;
pub mod save;
pub mod user_defaults;

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::Serialize;

use crate::admission::{Conversion, Limiter, Player};
use crate::selection::{self, ClientProfile, DefaultsHolder, Preferences};
use crate::{NextLookup, SkippedEpisode};
use moss_catalog::probe::{probed, stale, Prober};
use moss_catalog::VideoFile;
use moss_metadata::segments::chapters::{self, Chapter};
use moss_metadata::segments::store::PlaybackSegment;
use moss_platform::db::{Db, DbConn, DbRef};
use moss_platform::identity;
use moss_platform::timestamp::{Duration, Timestamp};
use moss_vodengine::{FfmpegTest, MediaInfo, Speed, Target, TRACK_AUDIO, TRACK_VIDEO};

pub use delivery::Delivery;
pub use facts::{
    audio_facts, find_track, output_facts, video_facts, AudioFacts, OutputFacts, VideoFacts,
};
pub use user_defaults::{StoredPreferences, UserPreferences};

/// The kinds of owner a playback start can resolve, and the owner kind of the
/// item being played.
pub use moss_catalog::{OWNER_EPISODE, OWNER_MOVIE};

/// An item id resolved to the kind of owner it names and that owner's live
/// files.
#[derive(Debug, Clone, Default)]
pub struct ItemFiles {
    /// [`OWNER_MOVIE`] or [`OWNER_EPISODE`].
    pub owner_kind: String,
    /// Set for episodes.
    pub series_id: String,
    /// The owner's live files.
    pub files: Vec<VideoFile>,
    /// What the playback sessions show about the item.
    pub info: ItemInfo,
    /// The language the film or series was made in, as its metadata writes it;
    /// empty when that is not known.
    pub original_language: String,
}

/// The display data of a movie or an episode. For an episode, `year` is the
/// series' year.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemInfo {
    /// The item's title.
    pub title: String,
    /// The series' id, for episodes.
    pub series_id: String,
    /// The series title, for episodes.
    pub series_title: String,
    /// The season number.
    pub season: i64,
    /// The episode number.
    pub episode: i64,
    /// The year.
    pub year: i64,
}

/// Supplies the live files of a movie or an episode and, for episodes, the next
/// episode. `item_files` reports [`moss_catalog::Error::NotFound`] for an id that
/// names neither.
///
/// The `_on` forms run on a connection the start holds (handoff O34); the
/// default takes its own, which is what a test double wants.
#[async_trait]
pub trait Items: Send + Sync {
    /// Resolves an item id.
    async fn item_files(&self, item_id: &str) -> moss_catalog::Result<ItemFiles>;
    /// As [`Items::item_files`], on one held connection.
    async fn item_files_on(
        &self,
        _db: &mut DbRef<'_>,
        item_id: &str,
    ) -> moss_catalog::Result<ItemFiles> {
        self.item_files(item_id).await
    }
    /// The episode that follows `episode_id`, if any.
    async fn next_episode(&self, episode_id: &str) -> moss_catalog::Result<NextLookup>;
    /// As [`Items::next_episode`], on one held connection.
    async fn next_episode_on(
        &self,
        _db: &mut DbRef<'_>,
        episode_id: &str,
    ) -> moss_catalog::Result<NextLookup> {
        self.next_episode(episode_id).await
    }
}

/// The catalog answers the start endpoint's questions: a movie's or an
/// episode's live files, and the episode that follows another.
///
/// The store's file listing alone does not distinguish an unknown id from an
/// item with no files, so the item lookup runs first to surface
/// [`moss_catalog::Error::NotFound`]. A movie wins when an id somehow names both,
/// because ids are opaque and movie resolution is the historical case.
#[async_trait]
impl Items for moss_catalog::Store {
    async fn item_files(&self, item_id: &str) -> moss_catalog::Result<ItemFiles> {
        match self.get_movie(item_id).await {
            Ok(movie) => {
                let files = self.list_movie_files(item_id).await?;
                return Ok(ItemFiles {
                    owner_kind: OWNER_MOVIE.to_string(),
                    series_id: String::new(),
                    files,
                    original_language: movie.original_language,
                    info: ItemInfo {
                        title: movie.title,
                        year: movie.year,
                        ..ItemInfo::default()
                    },
                });
            }
            Err(moss_catalog::Error::NotFound) => {}
            Err(e) => return Err(e),
        }

        let episode = self.get_episode(item_id).await?;
        let season = self.get_season(&episode.season_id).await?;
        let series = self.get_series(&episode.series_id).await?;
        let files = self.list_episode_files(item_id).await?;
        Ok(ItemFiles {
            owner_kind: OWNER_EPISODE.to_string(),
            series_id: episode.series_id.clone(),
            files,
            original_language: series.original_language,
            info: ItemInfo {
                title: episode.title,
                series_id: episode.series_id,
                series_title: series.title,
                season: season.number,
                episode: episode.number,
                year: series.year,
            },
        })
    }

    async fn next_episode(&self, episode_id: &str) -> moss_catalog::Result<NextLookup> {
        crate::find_next_episode(self, episode_id).await
    }

    async fn item_files_on(
        &self,
        db: &mut DbRef<'_>,
        item_id: &str,
    ) -> moss_catalog::Result<ItemFiles> {
        match self.get_movie_on(db, item_id).await {
            Ok(movie) => {
                let files = self.list_movie_files_on(db, item_id).await?;
                return Ok(ItemFiles {
                    owner_kind: OWNER_MOVIE.to_string(),
                    series_id: String::new(),
                    files,
                    original_language: movie.original_language,
                    info: ItemInfo {
                        title: movie.title,
                        year: movie.year,
                        ..ItemInfo::default()
                    },
                });
            }
            Err(moss_catalog::Error::NotFound) => {}
            Err(e) => return Err(e),
        }

        let episode = self.get_episode_on(db, item_id).await?;
        let season = self.get_season_on(db, &episode.season_id).await?;
        let series = self.get_series_on(db, &episode.series_id).await?;
        let files = self.list_episode_files_on(db, item_id).await?;
        Ok(ItemFiles {
            owner_kind: OWNER_EPISODE.to_string(),
            series_id: episode.series_id.clone(),
            files,
            original_language: series.original_language,
            info: ItemInfo {
                title: episode.title,
                series_id: episode.series_id,
                series_title: series.title,
                season: season.number,
                episode: episode.number,
                year: series.year,
            },
        })
    }

    async fn next_episode_on(
        &self,
        db: &mut DbRef<'_>,
        episode_id: &str,
    ) -> moss_catalog::Result<NextLookup> {
        crate::find_next_episode_on(self, db, episode_id).await
    }
}

/// The subset of the vod engine the start endpoint needs: one conversation,
/// answered on one blocking thread (handoff O31).
///
/// Go called the engine three times on the request's own goroutine
/// (capabilities, a verdict per target selection tried, the manifest location).
/// The port keeps the same calls, in the same order and with the same inputs,
/// but asks them through one [`moss_vodengine::run_on_engine`] hop: each hop
/// is a `spawn_blocking` round trip, and three of them cost more than the rest
/// of the request (9.5 measured 0.80x of Go at concurrency 1).
#[async_trait]
pub trait Engine: Send + Sync {
    /// Runs the start's whole engine conversation: capabilities, the verdicts
    /// selection asks for, and the manifest's location.
    async fn plan(&self, plan: EnginePlan) -> moss_vodengine::Result<EngineAnswers>;
}

/// Everything one playback start asks the engine.
pub struct EnginePlan {
    /// The file whose manifest is wanted.
    pub file_id: String,
    /// The file's probed facts.
    pub info: MediaInfo,
    /// The client's profile.
    pub profile: ClientProfile,
    /// The request's track preferences.
    pub preferences: Preferences,
    /// `"auto"`, `"original"` or a quality preset.
    pub quality: String,
    /// The subtitle track to burn in; 0 burns nothing.
    pub burn: i64,
    /// The stream is saved on a device, not played (see [`save::saved_target`]).
    pub save: bool,
    /// The server and user defaults selection fills in from.
    pub defaults: selection::Defaults,
    /// How long the plan may wait for a part of the engine's ffmpeg test that
    /// it depends on.
    pub wait_until: Instant,
}

/// What the engine answered in that one hop.
pub struct EngineAnswers {
    /// The target selection chose, or why no target can be served.
    pub selection: std::result::Result<selection::Selection, selection::Error>,
    /// The manifest's relative path. Present exactly when `selection` is `Ok`
    /// and not a direct play, which has no manifest.
    pub location: Option<moss_vodengine::Result<String>>,
    /// The backend the engine's new transcodes use; empty for software or
    /// when the engine cannot transcode.
    pub hwaccel: String,
}

/// Asks `sync` everything one start needs, in Go's order: capabilities, then a
/// verdict per target selection tries, then the manifest's location.
///
/// Selection is synchronous, as Go's is, and its can-serve callback is the sync
/// engine itself: this runs on the engine's blocking thread, so every answer is
/// available where selection asks for it.
///
/// Right after the server started the engine still tests its ffmpeg. A plan
/// that needs an answer of that test waits for it, until
/// [`EnginePlan::wait_until`]; every other plan goes on. Without the abilities
/// there is no answer then ([`selection::Error::NotTested`]). Without the pace
/// the conversion is possible all the same, so its speed counts as not measured.
///
/// Before that test, an engine can still wait for its ffmpeg to say what it can
/// do ([`Capabilities::transcode_pending`]). What plays without a conversion
/// goes on; a refusal is none yet, and waits like a missing ability.
///
/// [`Capabilities::transcode_pending`]: moss_vodengine::Capabilities::transcode_pending
pub fn plan_on(sync: &dyn moss_vodengine::SyncEngine, plan: EnginePlan) -> EngineAnswers {
    let mut skip_pace = false;
    let (capabilities, selection) = loop {
        let capabilities = sync.capabilities();
        let can_serve = |info: &MediaInfo, target: &Target| {
            let mut verdict = sync.can_serve(info, target)?;
            if skip_pace && verdict.speed == Speed::Measuring {
                verdict.speed = Speed::NotMeasured;
            }
            Ok(verdict)
        };
        let selection = selection::select_with_defaults(
            &plan.info,
            &capabilities,
            &plan.profile,
            plan.preferences.clone(),
            &plan.quality,
            plan.burn,
            &can_serve,
            &plan.defaults,
        );
        let selection = match selection {
            Err(selection::Error::CannotPlay(_)) if capabilities.transcode_pending => {
                Err(selection::Error::NotTested(FfmpegTest::Encoders))
            }
            selection => selection,
        };
        match selection {
            Err(selection::Error::NotTested(part)) if sync.wait_tested(part, plan.wait_until) => {}
            Err(selection::Error::NotTested(FfmpegTest::Pace)) => skip_pace = true,
            selection => break (capabilities, selection),
        }
    };
    let location = selection
        .as_ref()
        .ok()
        .filter(|selection| selection.mode != selection::MODE_DIRECT)
        .map(|selection| match plan.save {
            true => sync.location(&plan.file_id, &save::saved_target(&plan.info, selection)),
            false => sync.location(&plan.file_id, &selection.target),
        });
    EngineAnswers {
        selection,
        location,
        hwaccel: capabilities
            .transcode
            .as_ref()
            .map(|transcode| transcode.hwaccel.clone())
            .unwrap_or_default(),
    }
}

/// Every [`moss_vodengine::Engine`] is a start engine: the conversation runs
/// in one `spawn_blocking` through [`moss_vodengine::run_on_engine`].
#[async_trait]
impl<T: moss_vodengine::Engine> Engine for T {
    async fn plan(&self, plan: EnginePlan) -> moss_vodengine::Result<EngineAnswers> {
        moss_vodengine::run_on_engine(self, move |sync| plan_on(sync, plan)).await
    }
}

/// Tells whether a file's source can be read now. A start checks it for
/// every file before it probes or plays, so a file whose download source is
/// gone answers 503 `source_unavailable` with the reason at once, and an
/// on-demand file whose post list cannot be read answers 422
/// `invalid_stream_layout`. Files on disk always pass.
#[async_trait]
pub trait Sources: Send + Sync {
    /// Checks the source of `file`.
    async fn check(
        &self,
        file: &VideoFile,
    ) -> Result<(), moss_vodengine::storage::stream::CheckError>;
}

/// The refusal for a file whose source check failed.
fn check_failure(file_id: &str, why: moss_vodengine::storage::stream::CheckError) -> StartError {
    match why {
        moss_vodengine::storage::stream::CheckError::Unavailable(why) => {
            StartError::SourceUnavailable {
                file_id: file_id.to_string(),
                why,
            }
        }
        moss_vodengine::storage::stream::CheckError::InvalidLayout(reason) => {
            tracing::warn!(file = %file_id, error = %reason, "playback: invalid stream layout");
            StartError::InvalidStreamLayout
        }
    }
}

/// How long a start waits for an on-demand probe.
pub const DEFAULT_PROBE_TIMEOUT: Duration = Duration(30 * 1_000_000_000);

/// How long a probe goes on in the background after a start gave up waiting:
/// as long as the scan's probe task may run.
pub const DEFAULT_PROBE_HAND_OFF: Duration = moss_catalog::probe::PROBE_TIMEOUT;

/// How long a start waits for the ffmpeg test that the engine runs after the
/// server started.
const ENGINE_TEST_TIMEOUT: Duration = Duration(15 * 1_000_000_000);

/// The `Retry-After` of a `preparing` answer, in seconds.
const PREPARING_RETRY_AFTER: i64 = 5;

/// Issues one signed URL path segment per playback.
pub trait Signer: Send + Sync {
    /// The token for `file_id`, claiming `session_id`, valid for `ttl` from
    /// `now`.
    fn issue_session(
        &self,
        file_id: &str,
        session_id: &str,
        ttl: Duration,
        now: Timestamp,
    ) -> String;
}

impl Signer for crate::signedlink::Signer {
    fn issue_session(
        &self,
        file_id: &str,
        session_id: &str,
        ttl: Duration,
        now: Timestamp,
    ) -> String {
        crate::signedlink::Signer::issue_session(self, file_id, session_id, ttl, now)
    }
}

/// Records each playback the start answers, so the streams can list it while
/// the signed link is in use. `open` returns the id the link carries.
#[async_trait]
pub trait Sessions: Send + Sync {
    /// Opens the session and returns its id.
    async fn open(&self, session: OpenedSession, now: Timestamp) -> Result<String, String>;
}

/// Where one section of a start runs its reads: on one connection held for the
/// section, or, when the service has no database, on whatever each collaborator
/// opens itself.
///
/// A section never spans the engine hop: a connection that sits idle while vod
/// works is one no other request can have (handoff O34).
pub(crate) enum Held {
    /// One pooled connection, held until the value is dropped.
    One(DbConn),
    /// No database: the collaborators take their own connections.
    None,
}

impl Held {
    /// An executor for the held connection, if there is one.
    fn db(&mut self) -> Option<DbRef<'_>> {
        match self {
            Held::One(conn) => Some(DbRef::Conn(conn)),
            Held::None => None,
        }
    }

    /// The item's live files and display data.
    async fn item_files(
        &mut self,
        items: &dyn Items,
        item_id: &str,
    ) -> moss_catalog::Result<ItemFiles> {
        match self.db() {
            Some(mut db) => items.item_files_on(&mut db, item_id).await,
            None => items.item_files(item_id).await,
        }
    }

    /// The episode that follows `episode_id`, if any.
    async fn next_episode(
        &mut self,
        items: &dyn Items,
        episode_id: &str,
    ) -> moss_catalog::Result<NextLookup> {
        match self.db() {
            Some(mut db) => items.next_episode_on(&mut db, episode_id).await,
            None => items.next_episode(episode_id).await,
        }
    }

    /// The library that holds the item.
    async fn owner_library(
        &mut self,
        owners: &dyn OwnerLibraries,
        owner_kind: &str,
        owner_id: &str,
    ) -> moss_catalog::Result<String> {
        match self.db() {
            Some(mut db) => {
                owners
                    .owner_library_id_on(&mut db, owner_kind, owner_id)
                    .await
            }
            None => owners.owner_library_id(owner_kind, owner_id).await,
        }
    }

    /// The saved position of the item, and whether it should resume.
    async fn resume_position(
        &mut self,
        progress: &dyn Progress,
        user_id: &str,
        owner_kind: &str,
        item_id: &str,
    ) -> (i64, bool) {
        match self.db() {
            Some(mut db) => {
                progress
                    .resume_position_on(&mut db, user_id, owner_kind, item_id)
                    .await
            }
            None => progress.resume_position(user_id, owner_kind, item_id).await,
        }
    }

    /// The user's stored documents for `keys`.
    async fn prefs_get_many(
        &mut self,
        prefs: &dyn UserPreferences,
        user_id: &str,
        keys: &[&str],
    ) -> std::result::Result<std::collections::BTreeMap<String, Vec<u8>>, String> {
        match self.db() {
            Some(mut db) => prefs.get_many_on(&mut db, user_id, keys).await,
            None => prefs.get_many(user_id, keys).await,
        }
    }

    /// The user's stored document under `key`.
    async fn prefs_get(
        &mut self,
        prefs: &dyn UserPreferences,
        user_id: &str,
        key: &str,
    ) -> std::result::Result<Option<Vec<u8>>, String> {
        match self.db() {
            Some(mut db) => {
                let mut stored = prefs.get_many_on(&mut db, user_id, &[key]).await?;
                Ok(stored.remove(key))
            }
            None => prefs.get(user_id, key).await,
        }
    }

    /// The file's skip segments for its current content. None without a
    /// database; a read failure is logged and gives none, because segments
    /// never block playback.
    async fn segments(&mut self, file: &VideoFile) -> Vec<PlaybackSegment> {
        let Some(mut db) = self.db() else {
            return Vec::new();
        };
        let key = moss_metadata::segments::content_key(file.size, file.duration_ms);
        match moss_metadata::segments::store::playback_segments_on(&mut db, &file.id, &key).await {
            Ok(segments) => segments,
            Err(e) => {
                tracing::warn!(file = %file.id, error = %e, "start: read segments");
                Vec::new()
            }
        }
    }

    /// Whether the user may see `library_id`, asked on the held connection.
    async fn can_see(
        &mut self,
        user: Option<&identity::User>,
        access: Option<&dyn identity::Access>,
        library_id: &str,
    ) -> Result<bool, identity::Error> {
        let mut db = self.db();
        identity::can_see_on(db.as_mut(), user, access, library_id).await
    }
}

/// Describes a playback the start has answered. The fields after `expires_at`
/// are what the sessions list shows; a `None` or zero one is unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenedSession {
    /// The signed-in user.
    pub user_id: String,
    /// "movie" or "episode".
    pub kind: String,
    /// The item id.
    pub item_id: String,
    /// The item's display data.
    pub item: ItemInfo,
    /// The series of an episode; empty for a movie.
    pub series_id: String,
    /// The file being served.
    pub file_id: String,
    /// The library the file belongs to.
    pub library_id: String,
    /// "direct", "remux" or "transcode".
    pub mode: String,
    /// Set for transcodes only.
    pub transcode_reason: String,
    /// The link's expiry.
    pub expires_at: Timestamp,
    /// "file", "hls" or "dash".
    pub protocol: String,
    /// "mpegts", "fmp4" or "webm"; empty for a direct play.
    pub packager: String,
    /// The item's duration.
    pub duration_ms: i64,
    /// The saved position in the answer; 0 for the beginning.
    pub start_ms: i64,
    /// Empty when the client sent none.
    pub client_name: String,
    /// The client's version; empty when it sent none.
    pub client_version: String,
    /// The client's address; empty when unknown.
    pub client_ip: String,
    /// Whether the address is outside the server's local networks.
    pub remote: bool,
    /// How the stream is made: the play method, the encoder and the rest.
    pub delivery: Delivery,
    /// The source video track.
    pub video: Option<VideoFacts>,
    /// The chosen audio track.
    pub audio: Option<AudioFacts>,
    /// Transcodes only.
    pub output: Option<OutputFacts>,
    /// Whether only a Watch Party room pass covers the file: the user does not
    /// see its library.
    pub via_pass: bool,
}

/// Records the starts that were refused with a reason, for the admin
/// insights. A failure to record is the recorder's to log; it never changes
/// the answer.
#[async_trait]
pub trait Refusals: Send + Sync {
    /// Records one refused start.
    async fn refused(&self, refusal: crate::history::refusals::Refusal);
}

#[async_trait]
impl Refusals for crate::history::refusals::Store {
    async fn refused(&self, refusal: crate::history::refusals::Refusal) {
        if let Err(error) = self.add(&refusal).await {
            tracing::warn!(%error, "history: record a refused start");
        }
    }
}

/// Optional saved-position lookup. `None` leaves `resume_position_ms` null.
#[async_trait]
pub trait Progress: Send + Sync {
    /// The saved position of `item_id` for `user_id`, if it should resume.
    async fn resume_position(&self, user_id: &str, owner_kind: &str, item_id: &str) -> (i64, bool);
    /// As [`Progress::resume_position`], on one held connection.
    async fn resume_position_on(
        &self,
        _db: &mut DbRef<'_>,
        user_id: &str,
        owner_kind: &str,
        item_id: &str,
    ) -> (i64, bool) {
        self.resume_position(user_id, owner_kind, item_id).await
    }
}

/// Maps an item to the library that holds it. [`moss_catalog::Store`] implements it.
#[async_trait]
pub trait OwnerLibraries: Send + Sync {
    /// The library id of the item.
    async fn owner_library_id(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> moss_catalog::Result<String>;
    /// As [`OwnerLibraries::owner_library_id`], on one held connection.
    async fn owner_library_id_on(
        &self,
        _db: &mut DbRef<'_>,
        owner_kind: &str,
        owner_id: &str,
    ) -> moss_catalog::Result<String> {
        self.owner_library_id(owner_kind, owner_id).await
    }
}

#[async_trait]
impl OwnerLibraries for moss_catalog::Store {
    async fn owner_library_id(
        &self,
        owner_kind: &str,
        owner_id: &str,
    ) -> moss_catalog::Result<String> {
        moss_catalog::Store::owner_library_id(self, owner_kind, owner_id).await
    }

    async fn owner_library_id_on(
        &self,
        db: &mut DbRef<'_>,
        owner_kind: &str,
        owner_id: &str,
    ) -> moss_catalog::Result<String> {
        moss_catalog::Store::owner_library_id_on(self, db, owner_kind, owner_id).await
    }
}

/// Answers whether a Watch Party room pass lets a user play an item.
#[async_trait]
pub trait RoomPasses: Send + Sync {
    /// The file `user_id` may play in room `room_id` for `item_id`, if the
    /// room's pass allows it.
    async fn pass_file(&self, room_id: &str, user_id: &str, item_id: &str) -> Option<String>;
}

/// Starts playback of movies and episodes, for `/api/v1` and any other client
/// layer. Built once with the collaborators the app holds.
pub struct Service {
    items: Arc<dyn Items>,
    engine: Arc<dyn Engine>,
    signer: Arc<dyn Signer>,
    ttl: Duration,
    progress: Option<Arc<dyn Progress>>,
    admission: Option<Arc<Limiter>>,
    sessions: Option<Arc<dyn Sessions>>,
    refusals: Option<Arc<dyn Refusals>>,
    prober: Option<Arc<dyn Prober>>,
    sources: Option<Arc<dyn Sources>>,
    probe_timeout: Duration,
    probe_hand_off: Duration,
    access: Option<Arc<dyn identity::Access>>,
    owners: Option<Arc<dyn OwnerLibraries>>,
    ttl_provider: Option<Arc<dyn Fn() -> Duration + Send + Sync>>,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    defaults: Option<Arc<DefaultsHolder>>,
    prefs: Option<Arc<dyn UserPreferences>>,
    /// Lets a Watch Party room member without library access play the room's item.
    passes: Option<Arc<dyn RoomPasses>>,
    /// The database whose connection the start holds while it reads (O34).
    /// Without one every collaborator takes its own, which is what a test with
    /// no database gets.
    db: Option<Db>,
    /// Reads the file's skip segments into the start response.
    segments: bool,
}

/// The playback start routes are served by the service itself (see [`routes`]).
pub type Handler = Service;

impl Service {
    /// Builds a playback start service. `ttl` is how long the issued URL stays
    /// valid.
    pub fn new(
        items: Arc<dyn Items>,
        engine: Arc<dyn Engine>,
        signer: Arc<dyn Signer>,
        ttl: Duration,
    ) -> Service {
        Service {
            items,
            engine,
            signer,
            ttl,
            progress: None,
            admission: None,
            sessions: None,
            refusals: None,
            prober: None,
            sources: None,
            probe_timeout: DEFAULT_PROBE_TIMEOUT,
            probe_hand_off: DEFAULT_PROBE_HAND_OFF,
            access: None,
            owners: None,
            ttl_provider: None,
            now: Arc::new(Timestamp::now),
            defaults: None,
            prefs: None,
            passes: None,
            db: None,
            segments: false,
        }
    }

    /// Lets the start hold one connection for the reads before the engine hop
    /// and one for the reads after it (handoff O34, two acquires).
    pub fn with_db(mut self, db: Db) -> Service {
        self.db = Some(db);
        self
    }

    /// Adds the file's skip segments to the start response (read on the
    /// second held connection; needs [`Service::with_db`]).
    pub fn with_segments(mut self) -> Service {
        self.segments = true;
        self
    }

    /// The connection one section of the start holds, or none when the service
    /// has no database.
    async fn held(&self) -> Result<Held, StartError> {
        match &self.db {
            Some(db) => Ok(Held::One(db.acquire().await.map_err(|e| {
                StartError::Internal(format!("acquire a connection: {e}"))
            })?)),
            None => Ok(Held::None),
        }
    }

    /// Adds saved-position lookup.
    pub fn with_progress(mut self, progress: Arc<dyn Progress>) -> Service {
        self.progress = Some(progress);
        self
    }

    /// Applies the server-wide track defaults to requests that leave their
    /// preferences open.
    pub fn with_defaults(mut self, defaults: Arc<DefaultsHolder>) -> Service {
        self.defaults = Some(defaults);
        self
    }

    /// Lets the signed-in user's saved track choices stand between the request
    /// and the server defaults.
    pub fn with_user_preferences(mut self, prefs: Arc<dyn UserPreferences>) -> Service {
        self.prefs = Some(prefs);
        self
    }

    /// Lets a start probe an un-probed file on demand instead of answering 409
    /// `not_probed`. A probe that outlives `timeout` goes on in the
    /// background and the start answers 503 `preparing`. A timeout of zero or
    /// less means [`DEFAULT_PROBE_TIMEOUT`].
    pub fn with_prober(mut self, prober: Arc<dyn Prober>, timeout: Duration) -> Service {
        self.prober = Some(prober);
        if timeout.nanos() > 0 {
            self.probe_timeout = timeout;
        }
        self
    }

    /// Checks each file's source before the probe and the play (see
    /// [`Sources`]).
    pub fn with_sources(mut self, sources: Arc<dyn Sources>) -> Service {
        self.sources = Some(sources);
        self
    }

    /// Sets how long a probe goes on in the background after the start gave
    /// up waiting (default [`DEFAULT_PROBE_HAND_OFF`]).
    pub fn with_probe_hand_off(mut self, max: Duration) -> Service {
        self.probe_hand_off = max;
        self
    }

    /// Makes the endpoint answer 404 for an item in a library the user may not
    /// see, before any link is issued.
    pub fn with_access(
        mut self,
        access: Arc<dyn identity::Access>,
        owners: Arc<dyn OwnerLibraries>,
    ) -> Service {
        self.access = Some(access);
        self.owners = Some(owners);
        self
    }

    /// Lets a request that names a Watch Party room play the room's current item
    /// with a room pass, without library access.
    pub fn with_room_passes(mut self, passes: Arc<dyn RoomPasses>) -> Service {
        self.passes = Some(passes);
        self
    }

    /// Adds the transcode admission limiter. It applies only to transcode
    /// answers; a remux is never refused.
    pub fn with_admission(mut self, admission: Arc<Limiter>) -> Service {
        self.admission = Some(admission);
        self
    }

    /// Adds the playback session registry. Without one no session opens, and
    /// the link then carries an empty session claim.
    pub fn with_sessions(mut self, sessions: Arc<dyn Sessions>) -> Service {
        self.sessions = Some(sessions);
        self
    }

    /// Records each start that is refused with a reason (see [`Refusals`]).
    pub fn with_refusals(mut self, refusals: Arc<dyn Refusals>) -> Service {
        self.refusals = Some(refusals);
        self
    }

    /// Makes the link lifetime read at issue time, so a change applies to links
    /// issued afterwards without a restart.
    pub fn with_ttl_provider(
        mut self,
        provider: Arc<dyn Fn() -> Duration + Send + Sync>,
    ) -> Service {
        self.ttl_provider = Some(provider);
        self
    }

    /// Overrides the time source, so tests can pin `expires_at`.
    pub fn with_clock(mut self, now: Arc<dyn Fn() -> Timestamp + Send + Sync>) -> Service {
        self.now = now;
        self
    }

    /// Checks that the user may play the item. `Ok(None)`: the user sees its
    /// library (or the service checks no access). `Ok(Some(file_id))`: only a
    /// Watch Party room pass covers it, and only that one file. Otherwise the item
    /// is not found.
    async fn check_access(
        &self,
        held: &mut Held,
        current_user: Option<&identity::User>,
        user_id: &str,
        owner_kind: &str,
        item_id: &str,
        watch_party: &str,
    ) -> Result<Option<String>, StartError> {
        if self.access.is_none() {
            return Ok(None);
        }
        // Cannot fail: with_access sets access and owners together.
        let owners = self.owners.as_ref().expect("access comes with owners");
        match held
            .owner_library(owners.as_ref(), owner_kind, item_id)
            .await
        {
            Ok(library_id) => {
                let visible = held
                    .can_see(current_user, self.access.as_deref(), &library_id)
                    .await
                    .map_err(|e| StartError::Internal(e.to_string()))?;
                if visible {
                    return Ok(None);
                }
                let pass = match (&self.passes, watch_party.is_empty()) {
                    (Some(passes), false) => passes.pass_file(watch_party, user_id, item_id).await,
                    _ => None,
                };
                match pass {
                    Some(file_id) => Ok(Some(file_id)),
                    None => Err(StartError::ItemNotFound(item_id.to_string())),
                }
            }
            Err(moss_catalog::Error::NotFound) => {
                Err(StartError::ItemNotFound(item_id.to_string()))
            }
            Err(e) => Err(StartError::Internal(format!(
                "library of item {item_id}: {e}"
            ))),
        }
    }

    /// Probes `file` and returns the saved row. It waits at most the probe
    /// timeout. A failure is [`StartError::ProbeFailed`]; the cause goes to
    /// the log. A source that could not be read is
    /// [`StartError::SourceUnavailable`]. On a timeout the probe goes on in the
    /// background and the answer is [`StartError::Preparing`].
    async fn probe_now(&self, file: &VideoFile) -> Result<VideoFile, StartError> {
        // Cannot fail: probe_now is only reached from a service built with
        // with_prober (choose_file refuses an unprobed file otherwise).
        let prober = self.prober.as_ref().expect("caller checks");
        let probe = prober.probe_now(&file.id);
        tokio::pin!(probe);
        let probed_row = tokio::select! {
            got = &mut probe => got,
            _ = tokio::time::sleep(self.probe_timeout.std()) => {
                // Hand the probe over while this start still waits for it,
                // so it never runs without a waiter.
                prober.probe_in_background(&file.id, self.probe_hand_off).await;
                return Err(StartError::Preparing {
                    file_id: file.id.clone(),
                    retry_after_s: PREPARING_RETRY_AFTER,
                });
            }
        };
        match probed_row {
            Ok(got) if probed(&got) => Ok(got),
            Err(moss_catalog::Error::SourceUnavailable(why)) => {
                tracing::warn!(file = %file.id, reason = why.reason(), "start: the file's source is not available");
                Err(StartError::SourceUnavailable {
                    file_id: file.id.clone(),
                    why,
                })
            }
            Err(e) => {
                tracing::warn!(file = %file.id, error = %e, "start: probe failed");
                Err(StartError::ProbeFailed(file.id.clone()))
            }
            Ok(_) => {
                tracing::warn!(file = %file.id, "start: probe failed: the file changed or went away");
                Err(StartError::ProbeFailed(file.id.clone()))
            }
        }
    }
}

impl Service {
    /// Asks the engine how `file` would play. Its source is checked, and it is
    /// probed when the stored probe is missing or out of date.
    async fn plan_file(&self, mut file: VideoFile, ask: &Ask) -> Result<Planned, StartError> {
        if let Some(sources) = &self.sources {
            sources
                .check(&file)
                .await
                .map_err(|why| check_failure(&file.id, why))?;
        }
        if !probed(&file) || (self.prober.is_some() && stale(&file)) {
            file = self.probe_now(&file).await?;
        }

        let info: MediaInfo = serde_json::from_str(&file.media_info).map_err(|e| {
            StartError::Internal(format!("decode media info for file {}: {e}", file.id))
        })?;

        let mut defaults = self
            .defaults
            .as_ref()
            .map(|holder| holder.get())
            .unwrap_or_default();
        defaults
            .original_language
            .clone_from(&ask.original_language);
        // The user's choices sit between the server defaults and the request:
        // the request's own preferences still win inside selection.
        defaults = ask.user_choices.overlay(defaults, &info);
        defaults = ask.series_choices.overlay(defaults, &info);

        // One hop for the whole conversation: capabilities, the verdict per
        // target selection tries, and the manifest location (O31).
        let subtitle_languages = save::subtitle_languages(&ask.preferences, &defaults);
        let answers = self
            .engine
            .plan(EnginePlan {
                file_id: file.id.clone(),
                info: info.clone(),
                profile: ask.profile.clone(),
                preferences: ask.preferences.clone(),
                quality: ask.quality.clone(),
                burn: ask.burn,
                save: ask.save,
                defaults,
                wait_until: ask.wait_until,
            })
            .await
            .map_err(|e| StartError::Internal(format!("plan playback of file {}: {e}", file.id)))?;
        if let Err(selection::Error::NotTested(_)) = answers.selection {
            return Err(StartError::Preparing {
                file_id: file.id,
                retry_after_s: PREPARING_RETRY_AFTER,
            });
        }
        Ok(Planned {
            file,
            info,
            answers,
            subtitle_languages,
        })
    }

    /// The file of the item to play (`file_id`, or empty for any), and how.
    async fn plan_item(
        &self,
        files: &[VideoFile],
        file_id: &str,
        ask: &Ask,
    ) -> Result<Planned, StartError> {
        let file = choose_file(files, file_id, self.prober.is_some())?;
        let planned = self.plan_file(file, ask).await?;
        // A track number is of the chosen file, so another file cannot stand in.
        let any_file = file_id.is_empty()
            && ask.burn == 0
            && ask.preferences.audio_track == 0
            && ask.preferences.subtitle_track == 0;
        if any_file && planned.shows_wrong_unconverted() {
            if let Some(better) = self.plan_other_file(files, &planned, ask).await {
                return Ok(better);
            }
        }
        Ok(planned)
    }

    /// Another file of the item to play in place of `chosen`, whose Dolby Vision
    /// picture this client cannot show as it is: one of the same edition that
    /// plays with no video conversion and, when `chosen` could be converted, in
    /// the same audio language. When `chosen` cannot play at all, one that is
    /// converted will do. A file that fails here is passed over: the start
    /// goes on with `chosen`.
    async fn plan_other_file(
        &self,
        files: &[VideoFile],
        chosen: &Planned,
        ask: &Ask,
    ) -> Option<Planned> {
        let refused = chosen.mode().is_none();
        let mut others: Vec<&VideoFile> = files
            .iter()
            .filter(|f| f.id != chosen.file.id && f.edition == chosen.file.edition && probed(f))
            .collect();
        // The files that need no new probe first: it costs time and downloads.
        others.sort_by_key(|f| stale(f));
        let mut converted = None;
        for file in others {
            let Ok(other) = self.plan_file(file.clone(), ask).await else {
                continue;
            };
            let Some(mode) = other.mode() else { continue };
            if !refused && other.audio_language() != chosen.audio_language() {
                continue;
            }
            if mode != moss_vodengine::MODE_TRANSCODE {
                return Some(other);
            }
            if refused && converted.is_none() {
                converted = Some(other);
            }
        }
        converted
    }

    /// Starts playback of `item_id` for `user` (`None` when no one is signed
    /// in): checks the request, picks the file, probes it when needed, plans
    /// the target with the engine, opens the session and signs the URL. A
    /// start refused for a reason a person can act on (see
    /// [`StartError::refusal_code`]) is recorded with the
    /// [`Service::with_refusals`] recorder.
    pub async fn start(
        &self,
        user: Option<&identity::User>,
        item_id: &str,
        request: StartRequest,
    ) -> Result<StartResponse, StartError> {
        let client_name = request.client_name.trim().to_string();
        let result = self.start_item(user, item_id, request).await;
        if let (Err(error), Some(refusals)) = (&result, &self.refusals) {
            if let Some(code) = error.refusal_code() {
                refusals
                    .refused(crate::history::refusals::Refusal {
                        user_id: user.map(|user| user.id.clone()).unwrap_or_default(),
                        title_id: item_id.to_string(),
                        reason: code.as_str().to_string(),
                        client_name,
                        refused_at: (self.now)(),
                    })
                    .await;
            }
        }
        result
    }

    async fn start_item(
        &self,
        user: Option<&identity::User>,
        item_id: &str,
        request: StartRequest,
    ) -> Result<StartResponse, StartError> {
        let user_id = user.map(|user| user.id.clone()).unwrap_or_default();
        let StartRequest {
            profile,
            mut preferences,
            mut file_id,
            quality,
            below_height,
            burn_subtitle,
            subtitle_track,
            audio_track,
            client_name,
            client_version,
            player_id,
            client_ip,
            watch_party,
        } = request;

        profile
            .validate()
            .map_err(|e| StartError::Invalid(InvalidRequest::Profile(e.to_string())))?;
        preferences
            .validate()
            .map_err(|e| StartError::Invalid(InvalidRequest::Preferences(e.to_string())))?;
        let quality = selection::parse_quality(&quality)
            .map_err(|e| StartError::Invalid(InvalidRequest::Quality(e.to_string())))?;
        if let Some(height) = below_height {
            if height < 1 {
                return Err(StartError::Invalid(InvalidRequest::Quality(
                    "below_height must be 1 or more".to_string(),
                )));
            }
            preferences.below_height = height;
        }
        let mut burn = 0;
        if let Some(requested) = burn_subtitle {
            if requested < 1 {
                return Err(StartError::Invalid(InvalidRequest::BurnSubtitleRange));
            }
            burn = requested;
        }
        if let Some(requested) = subtitle_track {
            if requested < 1 || burn_subtitle.is_some() {
                return Err(StartError::Invalid(InvalidRequest::SubtitleTrack {
                    out_of_range: requested < 1,
                }));
            }
            preferences.subtitle_track = requested;
        }
        if let Some(requested) = audio_track {
            if requested < 1 {
                return Err(StartError::Invalid(InvalidRequest::AudioTrack {
                    out_of_range: true,
                }));
            }
            preferences.audio_track = requested;
        }
        let client_name = client_name.trim().to_string();
        if client_name.chars().count() > MAX_CLIENT_NAME {
            return Err(StartError::Invalid(InvalidRequest::ClientName));
        }
        let client_version = client_version.trim().to_string();
        if client_version.chars().count() > MAX_CLIENT_VERSION {
            return Err(StartError::Invalid(InvalidRequest::ClientVersion));
        }
        let player_id = player_id.trim().to_string();
        if player_id.chars().count() > MAX_PLAYER_ID {
            return Err(StartError::Invalid(InvalidRequest::PlayerId));
        }

        // One connection for the reads before the engine hop (O34): the item,
        // the library check and the user's saved choices. It is released
        // before the probe and the hop, which are engine work.
        let mut held = self.held().await?;
        let item = match held.item_files(self.items.as_ref(), item_id).await {
            Ok(item) => item,
            Err(moss_catalog::Error::NotFound) => {
                return Err(StartError::ItemNotFound(item_id.to_string()))
            }
            Err(e) => return Err(StartError::Internal(format!("item {item_id}: {e}"))),
        };
        let mut via_pass = false;
        if let Some(pass_file) = self
            .check_access(
                &mut held,
                user,
                &user_id,
                &item.owner_kind,
                item_id,
                &watch_party,
            )
            .await?
        {
            // The room's file is the only one the pass covers.
            file_id = pass_file;
            via_pass = true;
        }
        if item.files.is_empty() {
            return Err(StartError::NoPlayableFile(kind_name(&item.owner_kind)));
        }

        // The user's saved choices are read on the same connection as the item.
        let user_choices = self.user_choices(&mut held, &user_id).await;
        let series_choices = self
            .series_choices(&mut held, &user_id, &item.series_id)
            .await;
        // The probe and the engine hop are engine work: the connection is let
        // go first, so it never sits idle while vod runs (O34).
        drop(held);

        let ask = Ask {
            profile,
            preferences,
            quality,
            burn,
            save: false,
            user_choices,
            series_choices,
            original_language: item.original_language.clone(),
            wait_until: Instant::now() + ENGINE_TEST_TIMEOUT.std(),
        };
        let Planned {
            file,
            info,
            answers,
            ..
        } = self.plan_item(&item.files, &file_id, &ask).await?;
        let selection = answers.selection.map_err(|e| refusal(&file.id, burn, e))?;

        let direct = selection.mode == selection::MODE_DIRECT;
        let location = if direct {
            direct_location(&file, &info)
        } else {
            stream_location(&file.id, answers.location)?
        };

        let now = (self.now)();
        let ttl = self.ttl_provider.as_ref().map(|f| f()).unwrap_or(self.ttl);
        let expires = now.add(ttl);
        let unavailable = selection.unavailable.clone();
        // The second connection: the reads after the hop, and nothing else. A
        // start with nothing to read there (a movie with no saved position)
        // takes none, because a pooled connection costs a round trip both ways.
        let mut held =
            if self.progress.is_some() || item.owner_kind == OWNER_EPISODE || self.segments {
                self.held().await?
            } else {
                Held::None
            };
        let resume_ms = match &self.progress {
            None => None,
            Some(progress) => {
                let (ms, ok) = held
                    .resume_position(progress.as_ref(), &user_id, &item.owner_kind, item_id)
                    .await;
                ok.then_some(ms)
            }
        };
        let next = if item.owner_kind == OWNER_EPISODE {
            held.next_episode(self.items.as_ref(), item_id)
                .await
                .map_err(|e| StartError::Internal(format!("next episode after {item_id}: {e}")))?
        } else {
            NextLookup::default()
        };
        let segments = if self.segments {
            held.segments(&file).await
        } else {
            Vec::new()
        };
        drop(held);
        let client_ip_text = client_ip.map(|ip| ip.to_string()).unwrap_or_default();
        // Admission runs last, once every other answer is ready. A remux is
        // never refused, and neither is an audio-only conversion: the video is
        // not converted, so it is not the load the limit bounds.
        let mut slot = None;
        if selection.mode == moss_vodengine::MODE_TRANSCODE {
            if let (Some(admission), Some(spec)) =
                (self.admission.as_ref(), selection.target.transcode.as_ref())
            {
                slot = Some(
                    admission
                        .admit(Conversion {
                            file_id: file.id.clone(),
                            spec: spec.clone(),
                            audio_track: selection.audio,
                            packager: selection.target.packager.clone(),
                            player: Player {
                                user_id: user_id.clone(),
                                player_id,
                                item_id: item_id.to_string(),
                                client_name: client_name.clone(),
                                client_ip: client_ip_text.clone(),
                            },
                        })
                        .map_err(StartError::TranscodeBusy)?,
                );
            }
        }
        // The session opens only now, for the same reason: a refused start must
        // not leave a session behind. Its id is the claim the link carries.
        let mut session_id = String::new();
        if let Some(sessions) = &self.sessions {
            let video = video_facts(&info, selection.video);
            let output = output_facts(selection.target.transcode.as_ref(), video.as_ref());
            let delivery = delivery::delivery(
                &info,
                &selection,
                &answers.hwaccel,
                subtitle_document(&info, &selection).is_some(),
            );
            session_id = sessions
                .open(
                    OpenedSession {
                        user_id: user_id.clone(),
                        kind: kind_name(&item.owner_kind).to_string(),
                        item_id: item_id.to_string(),
                        item: item.info.clone(),
                        series_id: item.series_id.clone(),
                        file_id: file.id.clone(),
                        library_id: file.library_id.clone(),
                        mode: selection.mode.clone(),
                        transcode_reason: selection.transcode_reason.clone(),
                        expires_at: expires,
                        protocol: selection.target.protocol.clone(),
                        packager: selection.target.packager.clone(),
                        duration_ms: info.duration_ms as i64,
                        start_ms: resume_ms.unwrap_or_default(),
                        client_name: client_name.clone(),
                        client_version,
                        client_ip: client_ip_text,
                        remote: client_ip
                            .is_some_and(|ip| !moss_platform::http::address::is_refused(ip)),
                        delivery,
                        video,
                        audio: audio_facts(&info, selection.audio),
                        output,
                        via_pass,
                    },
                    now,
                )
                .await
                .map_err(|e| {
                    StartError::Internal(format!("open session for file {}: {e}", file.id))
                })?;
            if let Some(slot) = slot {
                slot.belongs_to(&session_id);
            }
        }
        // One token serves both URLs, so the signed-link check accepts either
        // and they share the single expires_at.
        let token = self.signer.issue_session(&file.id, &session_id, ttl, now);
        let rel = location.trim_start_matches('/').to_string();
        // The track is offered from the probed metadata alone: the start
        // reads nothing from the source for it, so a source that fails now
        // (a refused download connection) does not take the track away. A
        // subtitle fetch that fails later is the client's to report.
        // A direct play's subtitles are in the file, read by the client itself.
        let subtitle = if direct {
            None
        } else {
            subtitle_document(&info, &selection)
                .and_then(|document| document.reference(&token, &file.id, &selection.target))
        };
        let mut processing = TrackProcessing::default();
        if direct {
            if selection.video != 0 {
                processing.video = selection::MODE_DIRECT.to_string();
            }
            if selection.audio != 0 {
                processing.audio = selection::MODE_DIRECT.to_string();
            }
        } else if selection.video != 0 {
            processing.video = moss_vodengine::MODE_REMUX.to_string();
            if selection.target.transcode.is_some() {
                processing.video = moss_vodengine::MODE_TRANSCODE.to_string();
            }
        }
        if selection.audio != 0 && !direct {
            processing.audio = moss_vodengine::MODE_REMUX.to_string();
            if selection.target.converts_audio() {
                processing.audio = moss_vodengine::MODE_TRANSCODE.to_string();
            }
        }
        Ok(StartResponse {
            session_id,
            url: format!("/video/{token}/{rel}"),
            expires_at: expires.rfc3339(),
            file_id: file.id.clone(),
            protocol: selection.target.protocol.clone(),
            packager: selection.target.packager.clone(),
            mode: selection.mode.clone(),
            transcode_reason: selection.transcode_reason.clone(),
            transcode_reasons: selection.transcode_reasons.clone(),
            lowered_for_speed: selection.lowered_for_speed,
            container: if direct {
                info.container.clone()
            } else {
                String::new()
            },
            tracks: TrackSelection {
                video: selection.video,
                audio: selection.audio,
                subtitle: selection.subtitle,
            },
            processing,
            subtitle,
            unavailable,
            resume_position_ms: resume_ms,
            next_missing: next.missing(),
            next_episode: next.next,
            segments,
            chapters: chapters::list(&file.media_info),
        })
    }

    /// The skip segments of the item's default file, or of `file_id` when it is
    /// not empty, with the start's access check. A Watch Party room member
    /// names the room in `watch_party`. A start can play another file than the
    /// default one (`plan_other_file`), so its caller names the file it got.
    pub async fn segments(
        &self,
        user: Option<&identity::User>,
        item_id: &str,
        file_id: &str,
        watch_party: &str,
    ) -> Result<Segments, StartError> {
        let user_id = user.map(|user| user.id.clone()).unwrap_or_default();
        let mut file_id = file_id.to_string();
        let mut held = self.held().await?;
        let item = match held.item_files(self.items.as_ref(), item_id).await {
            Ok(item) => item,
            Err(moss_catalog::Error::NotFound) => {
                return Err(StartError::ItemNotFound(item_id.to_string()))
            }
            Err(e) => return Err(StartError::Internal(format!("item {item_id}: {e}"))),
        };
        if let Some(pass_file) = self
            .check_access(
                &mut held,
                user,
                &user_id,
                &item.owner_kind,
                item_id,
                watch_party,
            )
            .await?
        {
            file_id = pass_file;
        }
        if item.files.is_empty() {
            return Err(StartError::NoPlayableFile(kind_name(&item.owner_kind)));
        }
        // No probe here: a file that was never probed has no segments yet.
        let file = choose_file(&item.files, &file_id, true)?;
        let segments = held.segments(&file).await;
        drop(held);
        Ok(Segments {
            file_id: file.id.clone(),
            segments,
        })
    }
}

/// The longest `client_name` a start takes, in characters.
pub const MAX_CLIENT_NAME: usize = 64;

/// The longest `client_version` a start takes, in characters.
pub const MAX_CLIENT_VERSION: usize = 64;

/// The longest `player_id` a start takes, in characters.
pub const MAX_PLAYER_ID: usize = 64;

/// What a playback start asks for.
#[derive(Debug, Clone, Default)]
pub struct StartRequest {
    /// What the client can play.
    pub profile: ClientProfile,
    /// The track choices; open fields fall back to the user's and the server's
    /// defaults.
    pub preferences: Preferences,
    /// The file to play; empty picks one.
    pub file_id: String,
    /// `"auto"`, `"original"` or a quality preset; empty means auto.
    pub quality: String,
    /// With the quality auto: the height of the conversion that did not keep
    /// up, so that a new one is lower.
    pub below_height: Option<i64>,
    /// The subtitle track number drawn into the picture; `None` burns nothing.
    pub burn_subtitle: Option<i64>,
    /// An explicit subtitle track selection.
    pub subtitle_track: Option<i64>,
    /// An explicit audio track (`Track.number`); it wins over the audio
    /// languages.
    pub audio_track: Option<i64>,
    /// Labels the session in the streams list. Blank means none.
    pub client_name: String,
    /// The version of the app that plays. Blank means none.
    pub client_version: String,
    /// The id the player made up for itself, the same for every stream it asks
    /// for. A new stream replaces its old one in the limit on conversions.
    /// Blank means none.
    pub player_id: String,
    /// The client's address, as the transport resolved it; `None` when
    /// unknown.
    pub client_ip: Option<std::net::IpAddr>,
    /// A Watch Party room id: a member with a room pass may play its current item.
    pub watch_party: String,
}

/// Why a playback start or a segments read was refused.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// A request field is invalid.
    #[error("invalid request: {0:?}")]
    Invalid(InvalidRequest),
    /// The item does not exist, or the user may not see it.
    #[error("item {0} not found")]
    ItemNotFound(String),
    /// The item has no files. Holds the item's noun ("movie" or "episode").
    #[error("{0} has no files")]
    NoPlayableFile(&'static str),
    /// The requested file is not one of the item's files.
    #[error("file {0} not found")]
    FileNotInItem(String),
    /// The file has no probe data and cannot be probed now. `None` when no
    /// file was named and none of the item's files is probed.
    #[error("not probed")]
    NotProbed(Option<String>),
    /// The file's download source cannot be read now.
    #[error("file {file_id}: {}", why.message())]
    SourceUnavailable {
        /// The file.
        file_id: String,
        /// Why the source is not available.
        why: moss_vodengine::storage::stream::Unavailable,
    },
    /// An on-demand file's post list cannot be read, so it cannot be played.
    #[error("invalid stream layout")]
    InvalidStreamLayout,
    /// An on-demand probe, or the engine's ffmpeg test that this start depends
    /// on, still runs: retry after `retry_after_s` seconds.
    #[error("file {file_id} is being prepared")]
    Preparing {
        /// The file being probed.
        file_id: String,
        /// When to ask again, in seconds.
        retry_after_s: i64,
    },
    /// Probing the file failed; the cause is in the log.
    #[error("failed to probe file {0}")]
    ProbeFailed(String),
    /// No target fits the client's profile.
    #[error("cannot play")]
    CannotPlay(Box<selection::CannotPlayError>),
    /// The engine does not know the file.
    #[error("file {0} not found")]
    FileNotFound(String),
    /// The server converts as many videos as it may; the hint says when to
    /// retry.
    #[error("the server converts as many videos as it may")]
    TranscodeBusy(Duration),
    /// A failure the client cannot fix. The text is for the log.
    #[error("{0}")]
    Internal(String),
}

/// The request field a start refuses, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvalidRequest {
    /// The profile cannot describe a real client.
    Profile(String),
    /// The preferences are out of bounds.
    Preferences(String),
    /// The quality is not a known preset.
    Quality(String),
    /// `burn_subtitle` is below 1.
    BurnSubtitleRange,
    /// `burn_subtitle` names no subtitle track the file can burn.
    BurnSubtitleTrack(String),
    /// `subtitle_track` is below 1 (`out_of_range`) or comes with
    /// `burn_subtitle`.
    SubtitleTrack {
        /// The track number is below 1.
        out_of_range: bool,
    },
    /// `audio_track` is below 1 (`out_of_range`) or names no audio track of
    /// the file.
    AudioTrack {
        /// The track number is below 1.
        out_of_range: bool,
    },
    /// `client_name` is longer than [`MAX_CLIENT_NAME`].
    ClientName,
    /// `client_version` is longer than [`MAX_CLIENT_VERSION`].
    ClientVersion,
    /// `player_id` is longer than [`MAX_PLAYER_ID`].
    PlayerId,
}

/// Every code [`StartError::refusal_code`] gives. The insights list them, and
/// kow has words for each.
pub const REFUSAL_CODES: [moss_platform::api::ErrorCode; 8] = [
    crate::codes::CANNOT_PLAY,
    crate::codes::NO_PLAYABLE_FILE,
    crate::codes::FILE_NOT_FOUND,
    moss_metadata::codes::NOT_PROBED,
    crate::codes::PROBE_FAILED,
    crate::codes::SOURCE_UNAVAILABLE,
    crate::codes::INVALID_STREAM_LAYOUT,
    crate::codes::TRANSCODE_BUSY,
];

impl StartError {
    /// The error code under which a start refused for a reason a person can
    /// act on (not a malformed request, an unknown item or an internal
    /// failure) is recorded as a refused start; `None` for every other
    /// error.
    pub fn refusal_code(&self) -> Option<moss_platform::api::ErrorCode> {
        match self {
            StartError::CannotPlay(_) => Some(crate::codes::CANNOT_PLAY),
            StartError::NoPlayableFile(_) => Some(crate::codes::NO_PLAYABLE_FILE),
            StartError::FileNotInItem(_) => Some(crate::codes::FILE_NOT_FOUND),
            StartError::NotProbed(_) => Some(moss_metadata::codes::NOT_PROBED),
            StartError::ProbeFailed(_) => Some(crate::codes::PROBE_FAILED),
            StartError::SourceUnavailable { .. } => Some(crate::codes::SOURCE_UNAVAILABLE),
            StartError::InvalidStreamLayout => Some(crate::codes::INVALID_STREAM_LAYOUT),
            StartError::TranscodeBusy(_) => Some(crate::codes::TRANSCODE_BUSY),
            StartError::Invalid(_)
            | StartError::ItemNotFound(_)
            | StartError::Preparing { .. }
            | StartError::FileNotFound(_)
            | StartError::Internal(_) => None,
        }
    }
}

/// How each selected track is served: `direct`, `remux` or `transcode`. Empty
/// for a track that is not played.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TrackProcessing {
    /// The video track's mode.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub video: String,
    /// The audio track's mode.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub audio: String,
}

/// The per-type track numbers a start chose; 0 is none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TrackSelection {
    /// The video track.
    pub video: i64,
    /// The audio track.
    pub audio: i64,
    /// The subtitle track.
    pub subtitle: i64,
}

/// Names the source subtitles of the selected track for the client to render:
/// the segmented routes of the track.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SubtitleRef {
    /// The track number.
    pub number: i64,
    /// `vtt`, `ass` or `pgs`.
    pub format: String,
    /// The source codec.
    pub codec: String,
    /// The track's language, if known.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub language: String,
    /// The segmented routes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub segments: Option<SubtitleSegments>,
}

/// The segmented routes of a subtitle track. A segment holds the cues (for a
/// PGS track the display sets) that start in it; the playlist's `#EXTINF` lines give the grid. Every URL
/// shares the session's token.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SubtitleSegments {
    /// The subtitle playlist (`index-tN.m3u8`).
    pub playlist_url: String,
    /// One segment, with `{index}` where the segment's number goes: the
    /// WebVTT cues of a `vtt` track, the `[Events]` lines of an `ass` track,
    /// the `.sup` display sets of a `pgs` track.
    /// The number is the one in the segment's name in the playlist. The
    /// numbers can skip: a key-frame interval longer than a segment takes
    /// several.
    pub segment_url: String,
    /// After a seek, the client also fetches the segments this far before
    /// the target: a cue on screen there started up to this much earlier.
    pub lookback_ms: u64,
    /// The ASS header (script info and styles), for an `ass` track only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header_url: Option<String>,
    /// The fonts attached to the file, for an `ass` track only: empty when it
    /// has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fonts: Option<Vec<SubtitleFont>>,
}

/// A font attached to the file, which the styles of an ASS track name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SubtitleFont {
    /// Where the font is, with the session's token.
    pub url: String,
    /// The attachment's file name; empty when the file gives none.
    pub name: String,
    /// The media type that `url` answers with.
    pub mime: String,
}

/// What a playback start answers.
#[derive(Debug, Clone, Default, Serialize)]
pub struct StartResponse {
    /// The signed URL, relative to the server: the manifest, or the file for
    /// a direct play.
    pub url: String,
    /// The session the link was issued for: the id a player stops it by.
    /// Empty (and left out) when the server keeps no sessions.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    /// When the link stops working, RFC 3339.
    pub expires_at: String,
    /// The file being served.
    pub file_id: String,
    /// `file`, `hls` or `dash`.
    pub protocol: String,
    /// `mpegts`, `fmp4` or `webm`; empty for a direct play.
    pub packager: String,
    /// `direct`, `remux` or `transcode`.
    pub mode: String,
    /// Why the start transcodes; empty otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transcode_reason: String,
    /// Every reason for it, by track; empty when the start does not transcode.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub transcode_reasons: Vec<selection::TrackReason>,
    /// The conversion is lower than the file, because this server does not make
    /// a higher one in time. Only the quality `auto` does that.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub lowered_for_speed: bool,
    /// The file's container, for a direct play only.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub container: String,
    /// The chosen tracks.
    pub tracks: TrackSelection,
    /// How each chosen track is served.
    pub processing: TrackProcessing,
    /// The selected subtitle track the client renders itself.
    pub subtitle: Option<SubtitleRef>,
    /// The tracks the client must not choose.
    pub unavailable: Vec<selection::UnavailableTrack>,
    /// Where to resume; `None` when the item starts from the beginning.
    pub resume_position_ms: Option<i64>,
    /// The episode that follows, for an episode.
    pub next_episode: Option<crate::NextEpisode>,
    /// The first episode without a file when no later episode has one.
    pub next_missing: Option<SkippedEpisode>,
    /// Skip segments of the file (intro, credits, ...), in time order.
    pub segments: Vec<PlaybackSegment>,
    /// The chapters in the file, in time order.
    pub chapters: Vec<Chapter>,
}

/// The skip segments of one file.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Segments {
    /// The file the segments belong to.
    pub file_id: String,
    /// In time order.
    pub segments: Vec<PlaybackSegment>,
}

/// The signed path of a direct play, after the token:
/// `file/<fileID>/stream.<ext>`. The last segment is only a name, so a player
/// that guesses the format from the URL sees the file's own extension; the
/// mount serves the file the token names whatever it says. An extension that
/// is not plain letters and digits is replaced by the container's.
fn direct_location(file: &VideoFile, info: &MediaInfo) -> String {
    let from_path = std::path::Path::new(&file.rel_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|ext| {
            !ext.is_empty() && ext.len() <= 8 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
        });
    let ext = from_path.unwrap_or_else(|| {
        match info.container.as_str() {
            "matroska" => "mkv",
            "webm" => "webm",
            "mp4" => "mp4",
            "mpegts" => "ts",
            _ => "bin",
        }
        .to_string()
    });
    format!("{}/{}/stream.{ext}", selection::PROTOCOL_FILE, file.id)
}

/// The noun used in client-facing messages.
fn kind_name(kind: &str) -> &'static str {
    match kind {
        OWNER_MOVIE => "movie",
        OWNER_EPISODE => "episode",
        _ => "item",
    }
}

/// The part of a start request that is the same for every file of the item.
struct Ask {
    profile: ClientProfile,
    preferences: Preferences,
    quality: String,
    burn: i64,
    save: bool,
    user_choices: user_defaults::UserChoices,
    series_choices: user_defaults::UserChoices,
    original_language: String,
    /// See [`EnginePlan::wait_until`]; one limit for every file it looks at.
    wait_until: Instant,
}

/// One file of the item, and how the engine would play it.
struct Planned {
    file: VideoFile,
    info: MediaInfo,
    answers: EngineAnswers,
    /// See [`save::subtitle_languages`].
    subtitle_languages: Vec<String>,
}

impl Planned {
    /// The mode selection chose, `None` when nothing can be served.
    fn mode(&self) -> Option<&str> {
        self.answers
            .selection
            .as_ref()
            .ok()
            .map(|s| s.mode.as_str())
    }

    /// The language of the audio selection chose.
    fn audio_language(&self) -> Option<&str> {
        let number = self.answers.selection.as_ref().ok()?.audio;
        let mut audio = self
            .info
            .tracks
            .iter()
            .filter(|t| t.track_type == TRACK_AUDIO);
        audio
            .find(|t| t.number == number)
            .map(|t| t.language.as_str())
    }

    /// Whether the client gets this file only through a conversion of its
    /// Dolby Vision picture, or not at all.
    fn shows_wrong_unconverted(&self) -> bool {
        match &self.answers.selection {
            Ok(selection) => {
                selection.mode == moss_vodengine::MODE_TRANSCODE
                    && selection.transcode_reason != selection::TRANSCODE_REASON_QUALITY
                    && selection::needs_dolby_vision(&self.info, selection.video)
            }
            Err(selection::Error::CannotPlay(_)) => self.info.tracks.iter().any(|track| {
                track.track_type == TRACK_VIDEO
                    && selection::needs_dolby_vision(&self.info, track.number)
            }),
            Err(_) => false,
        }
    }
}

/// The stream's location that the engine answered: [`plan_on`] gives one exactly
/// when selection chose vod.
fn stream_location(
    file_id: &str,
    location: Option<moss_vodengine::Result<String>>,
) -> Result<String, StartError> {
    match location {
        Some(Ok(location)) => Ok(location),
        Some(Err(e)) if e.is(&moss_vodengine::ERR_NOT_FOUND) => {
            Err(StartError::FileNotFound(file_id.to_string()))
        }
        Some(Err(e))
            if e.is(&moss_vodengine::ERR_UNSUPPORTED_FORMAT)
                || e.is(&moss_vodengine::ERR_UNSUPPORTED_CODEC) =>
        {
            Err(StartError::CannotPlay(Box::new(
                selection::CannotPlayError {
                    reasons: Vec::new(),
                    cause: Some(e.message().to_string()),
                    message: String::new(),
                },
            )))
        }
        Some(Err(e)) => Err(StartError::Internal(format!(
            "location for file {file_id}: {e}"
        ))),
        None => Err(StartError::Internal(format!(
            "location for file {file_id}: the engine answered no selection"
        ))),
    }
}

/// The start's answer to a selection that found nothing to serve.
fn refusal(file_id: &str, burn: i64, error: selection::Error) -> StartError {
    match error {
        // The request names a burn-in or a subtitle track, never both.
        selection::Error::InvalidSubtitle(e) => StartError::Invalid(if burn > 0 {
            InvalidRequest::BurnSubtitleTrack(e)
        } else {
            InvalidRequest::SubtitleTrack {
                out_of_range: false,
            }
        }),
        selection::Error::InvalidAudio(_) => StartError::Invalid(InvalidRequest::AudioTrack {
            out_of_range: false,
        }),
        selection::Error::CannotPlay(e) => StartError::CannotPlay(e),
        // The profile and the preferences were validated before the plan, so
        // this is an engine or programming failure and not the client's fault.
        e => StartError::Internal(format!("select target for file {file_id}: {e}")),
    }
}

/// Returns the requested file, or picks one deterministically: only probed
/// files are eligible, an empty edition wins over a labeled one, and ties go to
/// the lowest `rel_path`. The store already returns the list in `rel_path`
/// order, so the first probed empty-edition file wins; if every eligible file
/// has an edition, the first probed file wins.
pub fn choose_file(
    files: &[VideoFile],
    file_id: &str,
    probeable: bool,
) -> Result<VideoFile, StartError> {
    if !file_id.is_empty() {
        for file in files {
            if file.id != file_id {
                continue;
            }
            if !probed(file) && !probeable {
                return Err(StartError::NotProbed(Some(file.id.clone())));
            }
            return Ok(file.clone());
        }
        return Err(StartError::FileNotInItem(file_id.to_string()));
    }

    let mut first: Option<&VideoFile> = None;
    let mut first_unprobed: Option<&VideoFile> = None;
    let mut plain_unprobed: Option<&VideoFile> = None;
    for file in files {
        if !probed(file) {
            if first_unprobed.is_none() {
                first_unprobed = Some(file);
            }
            if plain_unprobed.is_none() && file.edition.is_empty() {
                plain_unprobed = Some(file);
            }
            continue;
        }
        if first.is_none() {
            first = Some(file);
        }
        if file.edition.is_empty() {
            return Ok(file.clone());
        }
    }
    if let Some(file) = first {
        return Ok(file.clone());
    }
    if !probeable {
        return Err(StartError::NotProbed(None));
    }
    if let Some(file) = plain_unprobed.or(first_unprobed) {
        return Ok(file.clone());
    }
    Err(StartError::NotProbed(None))
}

/// The source subtitles a selection offers: the selected text or PGS track of
/// a Matroska or WebM file. A burned-in track is part of the picture, so it
/// offers none. A transcoded stream with a selected text track still offers
/// it: the routes read the source file.
fn subtitle_document<'a>(
    info: &'a MediaInfo,
    selection: &selection::Selection,
) -> Option<SubtitleDocument<'a>> {
    let burned = selection
        .target
        .transcode
        .as_ref()
        .is_some_and(|t| t.burn_subtitle != 0);
    let number = selection.subtitle;
    if burned || number == 0 || !matches!(info.container.as_str(), "matroska" | "webm" | "mpegts") {
        return None;
    }
    let track = info
        .tracks
        .iter()
        .find(|t| t.track_type == moss_vodengine::TRACK_SUBTITLE && t.number == number)?;
    let format = if selection::is_served_pgs(&info.container, track) {
        "pgs"
    } else if track.subtitle_format == "srt" || track.subtitle_format == "webvtt" {
        "vtt"
    } else if track.subtitle_format == "ass" || track.subtitle_format == "ssa" {
        "ass"
    } else {
        return None;
    };
    Some(SubtitleDocument {
        attachments: info.extra.as_ref().map_or(&[], |extra| &extra.attachments),
        track,
        number,
        format,
    })
}

/// Whether an attachment is a font that vod serves. Files name font types in
/// many ways, or leave the type empty or general, so the file name counts too.
fn is_served_font(attachment: &moss_vodengine::Attachment) -> bool {
    let mime = attachment.mime_type.to_ascii_lowercase();
    let name = attachment.name.to_ascii_lowercase();
    let font = ["font", "truetype", "opentype"]
        .iter()
        .any(|part| mime.contains(part))
        || [".ttf", ".otf", ".ttc", ".otc", ".woff", ".woff2"]
            .iter()
            .any(|extension| name.ends_with(extension));
    font && (1..=moss_vodengine::MAX_ATTACHMENT_BYTES).contains(&attachment.size_bytes)
}

/// A subtitle track the start can offer.
struct SubtitleDocument<'a> {
    /// The files attached to the media file.
    attachments: &'a [moss_vodengine::Attachment],
    track: &'a moss_vodengine::Track,
    number: i64,
    format: &'static str,
}

impl SubtitleDocument<'_> {
    /// The fonts among the attachments, in the file's order; `url` names the
    /// route of the attachment with that index.
    fn fonts(&self, url: impl Fn(i64) -> String) -> Vec<SubtitleFont> {
        self.attachments
            .iter()
            .filter(|attachment| is_served_font(attachment))
            .map(|attachment| SubtitleFont {
                url: url(attachment.index),
                name: attachment.name.clone(),
                mime: moss_vodengine::attachment_mime(&attachment.mime_type).to_string(),
            })
            .collect()
    }

    /// The track's reference: vod's segmented routes, which
    /// [`moss_vodengine::subtitle_location`] names for the session's target. All
    /// share the session's token. `None` when vod refuses the target, which the
    /// start's own `location` call has already accepted.
    fn reference(
        &self,
        token: &str,
        file_id: &str,
        target: &moss_vodengine::Target,
    ) -> Option<SubtitleRef> {
        let video = |path: &str| format!("/video/{token}/{path}");
        let at = match moss_vodengine::subtitle_location(file_id, target, self.number) {
            Ok(at) => at,
            Err(error) => {
                tracing::warn!(file_id, track = self.number, %error, "subtitle routes not named");
                return None;
            }
        };
        let ass = self.format == "ass";
        let segments = SubtitleSegments {
            playlist_url: video(&at.playlist),
            segment_url: video(match self.format {
                "ass" => &at.ass_segment,
                "pgs" => &at.pgs_segment,
                _ => &at.vtt_segment,
            }),
            lookback_ms: moss_vodengine::SUBTITLE_LOOKBACK_MS,
            header_url: ass.then(|| video(&at.ass_head)),
            fonts: ass.then(|| self.fonts(|index| video(&at.attachment_path(index)))),
        };
        Some(SubtitleRef {
            number: self.number,
            format: self.format.to_string(),
            codec: self.track.subtitle_format.clone(),
            language: self.track.language.clone(),
            segments: Some(segments),
        })
    }
}

#[cfg(test)]
mod dolby_vision_tests;
#[cfg(test)]
mod engine_test_tests;
#[cfg(test)]
mod hand_off_tests;
#[cfg(test)]
mod service_tests;
#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod user_defaults_tests;

#[cfg(test)]
mod delivery_tests;
