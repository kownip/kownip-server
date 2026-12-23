//! The server-level adapters between the playback packages: the playback
//! start built from the app's services, and the playback session registry
//! as the start endpoint's sessions. Port of the non-HTTP half of
//! `internal/server/sessions.go`.

use std::sync::Arc;

use async_trait::async_trait;

use moss_platform::timestamp::Timestamp;
use moss_playback::sessions::{self, Audio, Output, Registry, Video};
use moss_playback::start;

/// The services a playback start is built from.
pub(crate) struct StartParts {
    pub store: Arc<moss_catalog::Store>,
    pub engine: Arc<dyn moss_vodengine::Engine>,
    pub signer: Arc<moss_playback::signedlink::Signer>,
    /// The link lifetime, read at every start.
    pub ttl: Arc<dyn Fn() -> moss_platform::timestamp::Duration + Send + Sync>,
    pub progress: Arc<moss_playback::progress::Store>,
    pub thresholds: Arc<moss_playback::progress::Thresholds>,
    pub defaults: Arc<moss_playback::selection::DefaultsHolder>,
    pub preferences: Arc<moss_accounts::preferences::Store>,
    pub db: moss_platform::db::Db,
    pub access: Arc<dyn moss_platform::identity::Access>,
    pub prober: Arc<dyn moss_catalog::probe::Prober>,
    pub opener: Arc<dyn moss_vodengine::storage::stream::Opener>,
    pub admission: Arc<moss_playback::admission::Limiter>,
    pub sessions: Arc<Registry>,
    /// Records each opened session in the playback history.
    pub history: Arc<moss_playback::history::Recorder>,
}

/// The playback start with every collaborator the app holds but the Watch
/// Party room passes, which only `/api/v1` adds. Every client layer starts
/// playback through one built here.
pub(crate) fn start_service(parts: StartParts) -> start::Service {
    let ttl = (parts.ttl)();
    start::Service::new(
        Arc::clone(&parts.store) as Arc<dyn start::Items>,
        Arc::new(StartEngine {
            inner: parts.engine,
        }) as Arc<dyn start::Engine>,
        parts.signer as Arc<dyn start::Signer>,
        ttl,
    )
    .with_progress(Arc::new(
        moss_playback::progress::resume::ResumeLookup::new(parts.progress)
            .with_thresholds(Some(parts.thresholds)),
    ))
    .with_defaults(parts.defaults)
    .with_user_preferences(Arc::new(start::StoredPreferences::new(parts.preferences)))
    .with_db(parts.db.clone())
    .with_segments()
    .with_access(
        parts.access,
        Arc::clone(&parts.store) as Arc<dyn start::OwnerLibraries>,
    )
    .with_prober(parts.prober, start::DEFAULT_PROBE_TIMEOUT)
    .with_sources(Arc::new(
        moss_playback::sources::StreamSources::new(Arc::clone(&parts.store))
            .with_opener(parts.opener),
    ))
    .with_admission(parts.admission as Arc<dyn start::Admission>)
    .with_ttl_provider(parts.ttl)
    .with_sessions(Arc::new(
        StartSessions::new(parts.sessions).with_history(parts.history),
    ))
    .with_refusals(Arc::new(moss_playback::history::refusals::Store::new(
        parts.db.clone(),
    )))
}

/// The playback start's view of the engine: the one conversation it has with
/// it (O31).
struct StartEngine {
    inner: Arc<dyn moss_vodengine::Engine>,
}

#[async_trait]
impl start::Engine for StartEngine {
    async fn plan(&self, plan: start::EnginePlan) -> moss_vodengine::Result<start::EngineAnswers> {
        moss_vodengine::run_on_engine(&*self.inner, move |sync| start::plan_on(sync, plan)).await
    }
}

/// Opens a playback session for each answer of the start endpoint, and its
/// playback history row when a recorder is set.
pub struct StartSessions {
    registry: Arc<Registry>,
    history: Option<Arc<moss_playback::history::Recorder>>,
}

impl StartSessions {
    /// Wraps the registry.
    pub fn new(registry: Arc<Registry>) -> StartSessions {
        StartSessions {
            registry,
            history: None,
        }
    }

    /// Records each opened session in the playback history.
    pub fn with_history(mut self, history: Arc<moss_playback::history::Recorder>) -> StartSessions {
        self.history = Some(history);
        self
    }
}

#[async_trait]
impl start::Sessions for StartSessions {
    async fn open(&self, opened: start::OpenedSession, now: Timestamp) -> Result<String, String> {
        let mut session = sessions::Session::default();
        // The registry keeps the id; the streams view looks the name up when
        // listing.
        session.user = sessions::User {
            id: opened.user_id.clone(),
            name: String::new(),
        };
        session.item = sessions::Item {
            id: opened.item_id.clone(),
            kind: opened.kind.clone(),
            title: opened.item.title.clone(),
            series_id: opened.item.series_id.clone(),
            series_title: opened.item.series_title.clone(),
            season: opened.item.season,
            episode: opened.item.episode,
            year: opened.item.year,
        };
        let row = self.history.as_ref().map(|_| history_row(&opened, now));
        session.file_id = opened.file_id;
        session.via_pass = opened.via_pass;
        session.mode = opened.mode;
        session.play_method = opened.delivery.play_method;
        session.transcode_reason = opened.transcode_reason;
        session.expires_at = opened.expires_at;
        session.protocol = opened.protocol;
        session.packager = opened.packager;
        session.duration_ms = opened.duration_ms;
        session.client_name = opened.client_name;
        session.video = opened.video.as_ref().map(session_video);
        session.audio = opened.audio.as_ref().map(session_audio);
        session.output = opened.output.as_ref().map(session_output);
        let id = self.registry.start(session, now);
        if let (Some(history), Some(mut row)) = (&self.history, row) {
            row.session_id = id.clone();
            history.opened(row).await;
        }
        Ok(id)
    }
}

/// The history row of a session that opens at `now`, without its id and
/// positions (the recorder sets them).
fn history_row(opened: &start::OpenedSession, now: Timestamp) -> moss_playback::history::Row {
    let video = opened.video.as_ref();
    moss_playback::history::Row {
        user_id: opened.user_id.clone(),
        owner_kind: opened.kind.clone(),
        owner_id: opened.item_id.clone(),
        series_id: opened.series_id.clone(),
        library_id: opened.library_id.clone(),
        file_id: opened.file_id.clone(),
        client_name: opened.client_name.clone(),
        mode: opened.mode.clone(),
        transcode_reason: opened.transcode_reason.clone(),
        video_codec: video.map(|v| v.codec.clone()).unwrap_or_default(),
        video_width: video.map_or(0, |v| v.width),
        video_height: video.map_or(0, |v| v.height),
        duration_ms: opened.duration_ms,
        started_at: now,
        last_seen_at: now,
        play_method: opened.delivery.play_method.clone(),
        client_version: opened.client_version.clone(),
        client_ip: opened.client_ip.clone(),
        remote: opened.remote,
        encoder_kind: opened.delivery.encoder_kind.clone(),
        encoder: opened.delivery.encoder.clone(),
        tone_mapped: opened.delivery.tone_mapped,
        subtitle_delivery: opened.delivery.subtitle_delivery.clone(),
        burned_subtitle_format: opened.delivery.burned_subtitle_format.clone(),
        out_video_codec: opened.delivery.video_codec.clone(),
        out_width: opened.delivery.width,
        out_height: opened.delivery.height,
        audio_language: opened
            .audio
            .as_ref()
            .map(|a| a.language.clone())
            .unwrap_or_default(),
        audio_action: opened.delivery.audio_action.clone(),
        audio_channels: opened.delivery.audio_channels,
        ..Default::default()
    }
}

fn session_video(facts: &start::VideoFacts) -> Video {
    Video {
        codec: facts.codec.clone(),
        width: facts.width,
        height: facts.height,
    }
}

fn session_audio(facts: &start::AudioFacts) -> Audio {
    Audio {
        codec: facts.codec.clone(),
        channels: facts.channels,
        language: facts.language.clone(),
    }
}

fn session_output(facts: &start::OutputFacts) -> Output {
    Output {
        video_codec: facts.video_codec.clone(),
        max_height: facts.max_height,
        bitrate_bps: facts.bitrate_bps,
    }
}

// --- stopping a session ------------------------------------------------

/// What happens after a player stops its session
/// (`DELETE /api/v1/playback/sessions/{id}`, served by
/// [`moss_playback::session_http::Handler`]): a log line, and when no other
/// listed session plays the same file, vod stops the file's transcode runs
/// that no request is reading from, instead of waiting for its idle reaper.
pub struct PlaybackStop {
    engine: Arc<dyn moss_vodengine::Engine>,
}

impl PlaybackStop {
    /// Releases runs through `engine`.
    pub fn new(engine: Arc<dyn moss_vodengine::Engine>) -> PlaybackStop {
        PlaybackStop { engine }
    }

    /// The hook the session handler runs after each stop.
    pub fn hook(self: Arc<Self>) -> moss_playback::session_http::OnStop {
        Arc::new(move |user, stopped| {
            let h = Arc::clone(&self);
            Box::pin(async move { h.stopped(&user.username, &stopped).await })
        })
    }

    /// Logs the stop and releases the file's runs when nobody else plays it
    /// (see [`sessions::after_stop`]).
    pub async fn stopped(&self, username: &str, stopped: &sessions::Stopped) {
        sessions::after_stop(self.engine.as_ref(), username, stopped).await;
    }
}

// --- the streams section's source --------------------------------------

/// Looks a user's display name up. `None` when the account no longer exists,
/// in which case the streams section shows the id.
pub type NameLookup = std::sync::Arc<
    dyn Fn(String) -> moss_admin::streams::BoxFuture<'static, Option<String>> + Send + Sync,
>;

/// Lists the registry's sessions for the streams section. A user that no
/// longer exists shows its id as the name.
pub struct SessionViews {
    registry: Arc<Registry>,
    names: NameLookup,
}

impl SessionViews {
    /// Wraps the registry and the name lookup.
    pub fn new(registry: Arc<Registry>, names: NameLookup) -> SessionViews {
        SessionViews { registry, names }
    }
}

impl moss_admin::streams::Source for SessionViews {
    fn sessions(
        &self,
        now: Timestamp,
    ) -> moss_admin::streams::BoxFuture<'_, Vec<moss_admin::streams::Session>> {
        let views = self.registry.snapshot(now);
        let names = std::sync::Arc::clone(&self.names);
        Box::pin(async move {
            let mut out = Vec::with_capacity(views.len());
            for view in &views {
                let id = view.session.user.id.clone();
                let name = names(id.clone()).await.unwrap_or(id);
                out.push(stream_session(view, name));
            }
            out
        })
    }
}

/// Converts one registry view to its wire shape. Season and episode numbers
/// are sent for episodes even when zero, since season 0 is specials; year is
/// sent only when known.
pub fn stream_session(view: &sessions::View, user_name: String) -> moss_admin::streams::Session {
    use moss_admin::streams;
    let mut item = streams::Item {
        id: view.session.item.id.clone(),
        kind: view.session.item.kind.clone(),
        title: view.session.item.title.clone(),
        series_id: view.session.item.series_id.clone(),
        series_title: view.session.item.series_title.clone(),
        ..streams::Item::default()
    };
    if view.session.item.kind == "episode" {
        item.season = Some(view.session.item.season);
        item.episode = Some(view.session.item.episode);
    }
    if view.session.item.year > 0 {
        item.year = Some(view.session.item.year);
    }
    let client = if view.session.client_name.is_empty() {
        None
    } else {
        Some(streams::Client {
            name: view.session.client_name.clone(),
        })
    };
    streams::Session {
        id: view.session.id.clone(),
        user: streams::User {
            id: view.session.user.id.clone(),
            name: user_name,
        },
        client,
        item,
        started_at: view.session.started_at,
        last_seen_at: view.session.last_seen_at,
        idle: view.idle,
        mode: view.session.mode.clone(),
        play_method: view.session.play_method.clone(),
        transcode_reason: view.session.transcode_reason.clone(),
        protocol: view.session.protocol.clone(),
        packager: view.session.packager.clone(),
        duration_ms: view.session.duration_ms,
        video: view.session.video.as_ref().map(stream_video),
        audio: view.session.audio.as_ref().map(stream_audio),
        output: view.session.output.as_ref().map(stream_output),
        position_ms: None,
        bitrate_bps: view.bitrate_bps,
    }
}

fn stream_video(video: &Video) -> moss_admin::streams::Video {
    moss_admin::streams::Video {
        codec: video.codec.clone(),
        width: video.width,
        height: video.height,
    }
}

fn stream_audio(audio: &Audio) -> moss_admin::streams::Audio {
    moss_admin::streams::Audio {
        codec: audio.codec.clone(),
        channels: audio.channels,
        language: audio.language.clone(),
    }
}

fn stream_output(output: &Output) -> moss_admin::streams::Output {
    moss_admin::streams::Output {
        video_codec: output.video_codec.clone(),
        max_height: output.max_height,
        bitrate_bps: output.bitrate_bps,
    }
}

// --- the streams section's saved positions -----------------------------

/// Answers the streams' saved-position lookup from the progress store. A
/// failed read is logged and reported as no saved position. Port of
/// `progressPositions` in `internal/server/sessions.go`.
pub struct ProgressPositions {
    store: Arc<moss_playback::progress::Store>,
}

impl ProgressPositions {
    /// Wraps the progress store.
    pub fn new(store: Arc<moss_playback::progress::Store>) -> ProgressPositions {
        ProgressPositions { store }
    }
}

impl moss_admin::streams::Positions for ProgressPositions {
    fn position(
        &self,
        user_id: &str,
        kind: &str,
        item_id: &str,
    ) -> moss_admin::streams::BoxFuture<'_, Option<(i64, Timestamp)>> {
        let store = Arc::clone(&self.store);
        let user_id = user_id.to_string();
        let kind = kind.to_string();
        let item_id = item_id.to_string();
        Box::pin(async move {
            match store.get(&user_id, &kind, &item_id).await {
                Ok(entry) => Some((entry.position_ms, entry.updated_at)),
                Err(e) => {
                    if !matches!(e, moss_playback::progress::Error::NotFound) {
                        tracing::warn!(
                            error = %e,
                            item_id = %item_id,
                            owner_kind = %kind,
                            "progress: position for streams"
                        );
                    }
                    None
                }
            }
        })
    }
}

/// The dashboard's recently watched section: the newest saved positions, each
/// with its user's display name and its item as the streams section names it.
/// An entry whose user or item no longer exists is left out.
pub struct RecentWatching {
    progress: Arc<moss_playback::progress::Store>,
    catalog: Arc<moss_catalog::Store>,
    users: Arc<moss_accounts::users::Service>,
}

impl RecentWatching {
    /// Wraps the progress store, the catalog and the users.
    pub fn new(
        progress: Arc<moss_playback::progress::Store>,
        catalog: Arc<moss_catalog::Store>,
        users: Arc<moss_accounts::users::Service>,
    ) -> RecentWatching {
        RecentWatching {
            progress,
            catalog,
            users,
        }
    }

    /// The item an entry names, or `None` when it is gone. Season and episode
    /// are set for episodes (season 0 is specials); year only when known.
    async fn item(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<Option<moss_admin::streams::Item>, String> {
        use moss_catalog::Error::NotFound;
        let gone = |e: moss_catalog::Error| match e {
            NotFound => Ok(None),
            e => Err(e.to_string()),
        };
        let mut item = moss_admin::streams::Item {
            id: id.to_string(),
            kind: kind.to_string(),
            ..Default::default()
        };
        if kind == moss_catalog::OWNER_MOVIE {
            let movie = match self.catalog.get_movie(id).await {
                Ok(movie) => movie,
                Err(e) => return gone(e),
            };
            item.title = movie.title;
            item.year = (movie.year > 0).then_some(movie.year);
            return Ok(Some(item));
        }
        let episode = match self.catalog.get_episode(id).await {
            Ok(episode) => episode,
            Err(e) => return gone(e),
        };
        let season = match self.catalog.get_season(&episode.season_id).await {
            Ok(season) => season,
            Err(e) => return gone(e),
        };
        let series = match self.catalog.get_series(&episode.series_id).await {
            Ok(series) => series,
            Err(e) => return gone(e),
        };
        item.title = episode.title;
        item.series_id = episode.series_id;
        item.series_title = series.title;
        item.season = Some(season.number);
        item.episode = Some(episode.number);
        item.year = (series.year > 0).then_some(series.year);
        Ok(Some(item))
    }
}

impl moss_admin::dashboard::watching::Source for RecentWatching {
    fn recent(
        &self,
        limit: usize,
    ) -> moss_admin::dashboard::http::BoxFuture<
        '_,
        Result<Vec<moss_admin::dashboard::watching::Watch>, String>,
    > {
        Box::pin(async move {
            let entries = self
                .progress
                .list_recent(limit as i64)
                .await
                .map_err(|e| e.to_string())?;
            // A user or an item often comes back several times: read each once.
            let mut names: std::collections::HashMap<String, Option<String>> = Default::default();
            let mut items: std::collections::HashMap<
                (String, String),
                Option<moss_admin::streams::Item>,
            > = Default::default();
            let mut out = Vec::with_capacity(entries.len());
            for entry in entries {
                if !names.contains_key(&entry.user_id) {
                    let name = match self.users.by_id(&entry.user_id).await {
                        Ok(user) => Some(user.display_name),
                        Err(moss_accounts::users::Error::NotFound) => None,
                        Err(e) => return Err(e.to_string()),
                    };
                    names.insert(entry.user_id.clone(), name);
                }
                let key = (entry.owner_kind.clone(), entry.owner_id.clone());
                if !items.contains_key(&key) {
                    let item = self.item(&entry.owner_kind, &entry.owner_id).await?;
                    items.insert(key.clone(), item);
                }
                let (Some(Some(name)), Some(Some(item))) =
                    (names.get(&entry.user_id), items.get(&key))
                else {
                    continue;
                };
                out.push(moss_admin::dashboard::watching::Watch {
                    user: moss_admin::streams::User {
                        id: entry.user_id.clone(),
                        name: name.clone(),
                    },
                    item: item.clone(),
                    position_ms: entry.position_ms,
                    duration_ms: entry.duration_ms,
                    watched: entry.watched,
                    updated_at: entry.updated_at,
                });
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod stop_tests;
