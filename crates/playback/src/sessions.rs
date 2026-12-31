//! The in-memory registry of open playback sessions: who is watching what, and
//! whether the stream is still being fetched. A player that closes stops its
//! session ([`Registry::stop`]); otherwise it is idle after a gap with no request, not
//! listed after a longer gap (dropped), and its signed link expires. An expired
//! session is kept for [`GRACE_MS`] (see [`Liveness::Over`]) so the playback
//! history reads its last requests, then removed. The delivered bitrate is the bytes
//! served over the last rate window.
//!
//! Every method takes the current time, so the rules can be tested without a
//! clock. The registry is lost on restart, like the activity ring. Port of
//! `internal/playback/sessions`.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use moss_platform::changes::{Bus, Change};
use moss_platform::timestamp::{Duration, Timestamp, MILLISECOND};

/// How far back the delivered bitrate looks.
const RATE_WINDOW_MS: i64 = 10_000;

/// How often the registry drops expired sessions. Every reader treats an
/// expired session as absent itself, so the pass is only housekeeping: doing it
/// on every start cost O(open sessions) per playback (profile P5).
const SWEEP_INTERVAL_MS: i64 = 1_000;

/// How long after its link expired a session may still receive the end of a
/// request that began before the expiry (a response body being sent). Only
/// then does [`Liveness::Over`] say the counts are final. A body that streams
/// longer than this after the expiry is not counted.
pub const GRACE_MS: i64 = 5 * 60 * 1000;

/// The media a session plays. Season, episode and year are 0 when they do not
/// apply or are unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    /// The item id.
    pub id: String,
    /// "movie" or "episode".
    pub kind: String,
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

/// The account a session belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct User {
    /// The user id.
    pub id: String,
    /// The display name.
    pub name: String,
}

/// One open playback session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    /// The session id, 16 random bytes as hex. [`Registry::start`] makes it the
    /// registry's key, and a listed copy carries it; it is empty on a session a
    /// caller is still filling in.
    pub id: String,
    /// The account.
    pub user: User,
    /// The item being played.
    pub item: Item,
    /// The file being served.
    pub file_id: String,
    /// Whether only a Watch Party room pass covers the file.
    pub via_pass: bool,
    /// "direct", "remux" or "transcode": how the engine makes the stream. An
    /// audio-only conversion is a "transcode" here.
    pub mode: String,
    /// How the stream reaches the player, as the playback history names it
    /// (`start::delivery`): only a re-encoded video is a transcode.
    pub play_method: String,
    /// Why the stream transcodes; set for transcodes.
    pub transcode_reason: String,
    /// "hls" or "dash".
    pub protocol: String,
    /// "mpegts", "fmp4" or "webm".
    pub packager: String,
    /// The item's duration, 0 when unknown.
    pub duration_ms: i64,
    /// The saved position that the player got, where it most likely begins; 0
    /// for the beginning.
    pub start_ms: i64,
    /// The source video stream; `None` when unknown.
    pub video: Option<Video>,
    /// The chosen audio stream; `None` when unknown.
    pub audio: Option<Audio>,
    /// What a transcode produces; `None` when unknown or a remux.
    pub output: Option<Output>,
    /// The client's name; empty when it sent none.
    pub client_name: String,
    /// Whether the player stopped the session ([`Registry::stop`]).
    pub stopped: bool,
    /// Whether the player said that playback failed ([`Registry::failed`]), and
    /// asked for nothing since.
    failed: bool,
    /// Whether a history pass read the session after its grace ended, the one
    /// read after which the sweep may remove it.
    final_read: bool,
    /// When the session opened.
    pub started_at: Timestamp,
    /// The expiry of the signed link the session was issued with.
    pub expires_at: Timestamp,
    /// The last request that touched the session.
    pub last_seen_at: Timestamp,
    /// The media bytes served to the session so far.
    pub bytes: u64,
    /// The bytes served per second, newest last, for the bitrate.
    window: Vec<ByteSample>,
}

/// The source video stream. Zero fields are unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Video {
    /// The codec name.
    pub codec: String,
    /// The picture width.
    pub width: i64,
    /// The picture height.
    pub height: i64,
}

/// The chosen audio stream. Zero fields are unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Audio {
    /// The codec name.
    pub codec: String,
    /// The channel count.
    pub channels: i64,
    /// The language.
    pub language: String,
}

/// What a transcode produces. Zero fields are unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// The output video codec.
    pub video_codec: String,
    /// The height cap in effect.
    pub max_height: i64,
    /// The bitrate cap in effect.
    pub bitrate_bps: i64,
}

/// The bytes served during one second, which starts at `at`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ByteSample {
    at: Timestamp,
    bytes: u64,
}

/// A listed session at one instant. `idle` is true once no request has arrived
/// for the idle gap. `bitrate_bps` is the delivered rate over the last rate
/// window; it is `None` while the session is idle.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    /// The session's fields at that instant.
    pub session: Session,
    /// Whether no request arrived for the idle gap.
    pub idle: bool,
    /// The delivered bits per second, or `None` while idle.
    pub bitrate_bps: Option<i64>,
}

/// Where a session stands at one instant, as [`Registry::states`] reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    /// Listed: a request arrived within the drop gap and the link is valid.
    Live,
    /// Not listed for lack of requests; the next request lists it again.
    Dropped,
    /// The link expired, or the player stopped the session: no new request
    /// reaches it. A request that began before may still be sending its body.
    Expired,
    /// Expired for [`GRACE_MS`]: every request has ended, so the counts are
    /// final. The pass that reads this is the last to see the session.
    Over,
}

/// Whether somebody watches a session at one instant ([`Registry::watching`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Watching {
    /// Yes, and without another request until this time.
    Until(Timestamp),
    /// Not now: no request for the drop gap, or the player failed. The next
    /// request changes that.
    Quiet,
    /// Never again: the session was stopped, its link expired, or the registry
    /// does not know it.
    Ended,
}

/// One session's progress for the playback history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// The session id.
    pub id: String,
    /// The last request that touched the session.
    pub last_seen_at: Timestamp,
    /// The media bytes served so far.
    pub bytes: u64,
    /// Whether it is listed, dropped, expired or over.
    pub liveness: Liveness,
    /// Whether the player stopped it.
    pub stopped: bool,
}

/// A session [`Registry::stop`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    /// The session as it was, with its id.
    pub session: Session,
}

/// What a media request needs of its session ([`Registry::viewer`]): the user
/// and the file, for the check that the user may still have the file, and the
/// place where the stream begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    /// The user.
    pub user_id: String,
    /// The file.
    pub file_id: String,
    /// Whether only a Watch Party room pass covers the file.
    pub via_pass: bool,
    /// [`Session::start_ms`].
    pub start_ms: i64,
}

/// The newest play of one item by one user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Play {
    /// When its session opened.
    pub started_at: Timestamp,
    /// Whether the player stopped it ([`Registry::stop`]).
    pub stopped: bool,
}

/// Holds the sessions. It is safe for concurrent use.
pub struct Registry {
    idle: i64,
    drop: i64,
    /// Whether a history recorder reads [`Registry::states`]: an expired
    /// session then stays until a read after its grace (see [`GRACE_MS`]).
    followed: std::sync::atomic::AtomicBool,
    /// Where a stop is announced; `None` announces nothing.
    changes: Option<Bus>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Session>,
    /// The sessions whose link serves nothing any more
    /// ([`Registry::end_link`]). They stay until the server stops: a link can
    /// live longer than its session does here.
    ended_links: HashSet<String>,
    /// When the sessions whose link has expired were last dropped.
    last_sweep: Option<Timestamp>,
}

impl Registry {
    /// Builds a registry. A session is idle after `idle` without a request and
    /// is not listed after `drop` without one. Both must be positive.
    pub fn new(idle: Duration, drop: Duration) -> Registry {
        Registry {
            idle: idle.nanos() / MILLISECOND.nanos(),
            drop: drop.nanos() / MILLISECOND.nanos(),
            followed: std::sync::atomic::AtomicBool::new(false),
            changes: None,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Announces each stop on `bus` ([`Change::progress`]), so the user's other
    /// devices show where it ended.
    pub fn with_changes(mut self, bus: Bus) -> Registry {
        self.changes = Some(bus);
        self
    }

    /// Says that a history recorder reads [`Registry::states`], so an expired
    /// session is kept until that read (see [`GRACE_MS`]).
    pub fn follow(&self) {
        self.followed
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Stops the session `id` of the user `user_id` at `now`: its link no
    /// longer counts as valid, so it leaves the listings and a later request
    /// is not credited. The session stays in the registry, expired, so the
    /// playback history reads its last requests (see [`GRACE_MS`]).
    ///
    /// Returns the session as it was. `None` when the session is unknown,
    /// already stopped or expired, or another user's: a caller cannot learn
    /// other users' session ids by trying them.
    pub fn stop(&self, id: &str, user_id: &str, now: Timestamp) -> Option<Stopped> {
        let mut inner = self.inner.lock().expect("sessions: lock");
        let session = inner.sessions.get_mut(id)?;
        if session.user.id != user_id || session.stopped || expired(session, now) {
            return None;
        }
        session.stopped = true;
        session.expires_at = now;
        let mut session = session.clone();
        drop(inner);
        session.id = id.to_string();
        if let Some(bus) = &self.changes {
            bus.publish(vec![Change::progress(&session.user.id, &session.item.id)]);
        }
        Some(Stopped { session })
    }

    /// From now on the link of session `id` serves nothing. A plain
    /// [`Registry::stop`] does not do that: players still read the subtitles
    /// of a session that they stopped. The caller checked whose it is.
    pub fn end_link(&self, id: &str) {
        let mut inner = self.inner.lock().expect("sessions: lock");
        inner.ended_links.insert(id.to_string());
    }

    /// Whether [`Registry::end_link`] ended the link of session `id`.
    pub fn is_link_ended(&self, id: &str) -> bool {
        let inner = self.inner.lock().expect("sessions: lock");
        inner.ended_links.contains(id)
    }

    /// The newest play of item `item_id` by the user `user_id` that the
    /// registry still holds, a stopped one too.
    pub fn play(&self, user_id: &str, item_id: &str) -> Option<Play> {
        let inner = self.inner.lock().expect("sessions: lock");
        inner
            .sessions
            .values()
            .filter(|session| session.user.id == user_id && session.item.id == item_id)
            .max_by_key(|session| session.started_at)
            .map(|session| Play {
                started_at: session.started_at,
                stopped: session.stopped,
            })
    }

    /// The user a session belongs to, `None` when the registry does not hold
    /// it.
    pub fn owner(&self, id: &str) -> Option<String> {
        let inner = self.inner.lock().expect("sessions: lock");
        inner.sessions.get(id).map(|s| s.user.id.clone())
    }

    /// Opens a session at `now` and returns its id. The caller sets every field
    /// but the id and the times; `last_seen_at` and `started_at` are set here.
    pub fn start(&self, mut session: Session, now: Timestamp) -> String {
        // The registry's key is the id: it is built once, and `snapshot` fills
        // the listed copy from it (profile P5).
        let id = moss_platform::random::hex(16);
        session.started_at = now;
        session.last_seen_at = now;

        let mut inner = self.inner.lock().expect("sessions: lock");
        sweep(&mut inner, now, self.is_followed());
        inner.sessions.insert(id.clone(), session);
        id
    }

    /// Who watches what in session `id`: the user, the file and whether only
    /// a Watch Party room pass covers it. `None` for an unknown session.
    pub fn viewer(&self, id: &str) -> Option<Viewer> {
        let inner = self.inner.lock().expect("sessions: lock");
        inner.sessions.get(id).map(|session| Viewer {
            user_id: session.user.id.clone(),
            file_id: session.file_id.clone(),
            via_pass: session.via_pass,
            start_ms: session.start_ms,
        })
    }

    /// Whether `id` is a listed session of the user `user_id` at `now`. A
    /// stopped session is not: [`Registry::stop`] expires it.
    pub fn is_listed_for(&self, id: &str, user_id: &str, now: Timestamp) -> bool {
        let inner = self.inner.lock().expect("sessions: lock");
        inner
            .sessions
            .get(id)
            .is_some_and(|session| session.user.id == user_id && !gone(session, now, self.drop))
    }

    /// The player of session `id` reported that playback failed. Nobody watches
    /// the session until its next request.
    pub fn failed(&self, id: &str) {
        let mut inner = self.inner.lock().expect("sessions: lock");
        if let Some(session) = inner.sessions.get_mut(id) {
            session.failed = true;
        }
    }

    /// Whether somebody watches session `id` at `now`.
    pub fn watching(&self, id: &str, now: Timestamp) -> Watching {
        let inner = self.inner.lock().expect("sessions: lock");
        match inner.sessions.get(id) {
            None => Watching::Ended,
            Some(session) if expired(session, now) => Watching::Ended,
            Some(session) if dropped(session, now, self.drop) || session.failed => Watching::Quiet,
            Some(session) => Watching::Until(Timestamp(
                session
                    .last_seen_at
                    .0
                    .saturating_add(self.drop)
                    .min(session.expires_at.0),
            )),
        }
    }

    /// Records a request for the session at `now`. It reports false when the
    /// session is unknown or its link has expired. A session that was dropped
    /// for lack of requests is listed again by its next request, as long as the
    /// link is still valid.
    pub fn touch(&self, id: &str, now: Timestamp) -> bool {
        let mut inner = self.inner.lock().expect("sessions: lock");
        let Some(session) = inner.sessions.get_mut(id) else {
            return false;
        };
        if now.0 >= session.expires_at.0 {
            return false;
        }
        session.last_seen_at = now;
        session.failed = false;
        true
    }

    /// Adds `n` bytes served at `now` to the session. An unknown id is ignored,
    /// and so is a session the history recorder read as [`Liveness::Over`]:
    /// its counts are final from that read on.
    /// Bytes are kept per second and the samples outside the rate window are
    /// dropped, so the memory per session stays bounded.
    pub fn add_bytes(&self, id: &str, n: u64, now: Timestamp) {
        let mut inner = self.inner.lock().expect("sessions: lock");
        let Some(session) = inner.sessions.get_mut(id) else {
            return;
        };
        if session.final_read {
            return;
        }
        session.bytes += n;
        let second = Timestamp(now.0.div_euclid(1000) * 1000);
        match session.window.last_mut() {
            Some(last) if last.at == second => last.bytes += n,
            _ => session.window.push(ByteSample {
                at: second,
                bytes: n,
            }),
        }
        while let Some(first) = session.window.first() {
            if now.0 - first.at.0 >= RATE_WINDOW_MS {
                session.window.remove(0);
            } else {
                break;
            }
        }
    }

    /// Returns the listed sessions at `now`, newest first.
    pub fn snapshot(&self, now: Timestamp) -> Vec<View> {
        let mut inner = self.inner.lock().expect("sessions: lock");
        sweep(&mut inner, now, self.is_followed());
        let mut out = Vec::new();
        for (id, session) in &inner.sessions {
            if gone(session, now, self.drop) {
                continue;
            }
            let idle = now.0 - session.last_seen_at.0 >= self.idle;
            // The window is internal; a listed copy must not share it.
            let bitrate_bps = if idle {
                None
            } else {
                Some(rate(&session.window, now))
            };
            let mut listed = session.clone();
            listed.id = id.clone();
            listed.window = Vec::new();
            out.push(View {
                session: listed,
                idle,
                bitrate_bps,
            });
        }
        out.sort_by(|a, b| {
            b.session
                .started_at
                .0
                .cmp(&a.session.started_at.0)
                .then_with(|| a.session.id.cmp(&b.session.id))
        });
        out
    }

    /// Returns every session the registry still holds at `now`, listed or not,
    /// with how far along it is: what the playback history recorder reads.
    /// A session that expired [`GRACE_MS`] ago is reported [`Liveness::Over`]
    /// and marked read, and the sweep removes it afterwards; a caller treats a
    /// missing id the same as [`Liveness::Over`]. Call it only from the
    /// recorder.
    pub fn states(&self, now: Timestamp) -> Vec<State> {
        let mut inner = self.inner.lock().expect("sessions: lock");
        // The sessions the last read marked final go now.
        sweep(&mut inner, now, self.is_followed());
        inner
            .sessions
            .iter_mut()
            .map(|(id, session)| {
                let liveness = if over(session, now) {
                    session.final_read = true;
                    Liveness::Over
                } else if expired(session, now) {
                    Liveness::Expired
                } else if dropped(session, now, self.drop) {
                    Liveness::Dropped
                } else {
                    Liveness::Live
                };
                State {
                    id: id.clone(),
                    last_seen_at: session.last_seen_at,
                    bytes: session.bytes,
                    liveness,
                    stopped: session.stopped,
                }
            })
            .collect()
    }

    fn is_followed(&self) -> bool {
        self.followed.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Returns how many sessions are listed at `now` and how many of them
    /// re-encode the video.
    pub fn counts(&self, now: Timestamp) -> (usize, usize) {
        let mut inner = self.inner.lock().expect("sessions: lock");
        sweep(&mut inner, now, self.is_followed());
        let mut active = 0;
        let mut transcodes = 0;
        for session in inner.sessions.values() {
            if gone(session, now, self.drop) {
                continue;
            }
            active += 1;
            if session.play_method == crate::start::delivery::PLAY_TRANSCODE {
                transcodes += 1;
            }
        }
        (active, transcodes)
    }
}

/// The bits per second delivered over the rate window ending at `now`.
fn rate(window: &[ByteSample], now: Timestamp) -> i64 {
    let mut bytes: u64 = 0;
    for sample in window {
        if now.0 - sample.at.0 < RATE_WINDOW_MS {
            bytes += sample.bytes;
        }
    }
    (bytes as f64 * 8.0 / 10.0) as i64
}

/// Whether the session has gone quiet for the drop gap, or its link has
/// expired. Both are answered from the session's own times, so every reader
/// hides a session that [`sweep`] has not dropped yet (profile P5).
fn gone(session: &Session, now: Timestamp, drop: i64) -> bool {
    expired(session, now) || dropped(session, now, drop)
}

/// Whether the session's signed link has expired.
fn expired(session: &Session, now: Timestamp) -> bool {
    now.0 >= session.expires_at.0
}

/// Whether the session has gone quiet for the drop gap.
fn dropped(session: &Session, now: Timestamp, drop: i64) -> bool {
    now.0 - session.last_seen_at.0 >= drop
}

/// Whether the session expired at least [`GRACE_MS`] ago.
fn over(session: &Session, now: Timestamp) -> bool {
    now.0 >= session.expires_at.0.saturating_add(GRACE_MS)
}

/// Removes the sessions whose link has expired, at most once per
/// [`SWEEP_INTERVAL_MS`]. With a history recorder (`followed`) it removes only
/// a session that the recorder read after its grace ended
/// ([`Registry::states`]), so the recorder sees every session's final counts.
///
/// Go swept on every start, snapshot and count, which is O(open sessions) on
/// every playback. Every reader hides an expired session itself
/// ([`expired`]), so when the pass runs changes no answer, only the map's size
/// between passes.
fn sweep(inner: &mut Inner, now: Timestamp, followed: bool) {
    let due = match inner.last_sweep {
        None => true,
        Some(last) => now.0 - last.0 >= SWEEP_INTERVAL_MS,
    };
    if !due {
        return;
    }
    inner.last_sweep = Some(now);
    inner
        .sessions
        .retain(|_, session| !expired(session, now) || (followed && !session.final_read));
}

/// Ends playback sessions for every client layer: the session leaves the
/// streams list at once, and vod stops the transcode runs that only this
/// session used, instead of waiting for its idle reaper.
pub struct Stopper {
    registry: std::sync::Arc<Registry>,
    engine: std::sync::Arc<dyn moss_vodengine::Engine>,
    now: std::sync::Arc<dyn Fn() -> Timestamp + Send + Sync>,
}

impl Stopper {
    /// Stops sessions of `registry`, releasing runs through `engine`.
    pub fn new(
        registry: std::sync::Arc<Registry>,
        engine: std::sync::Arc<dyn moss_vodengine::Engine>,
    ) -> Stopper {
        Stopper {
            registry,
            engine,
            now: std::sync::Arc::new(Timestamp::now),
        }
    }

    /// Overrides the time source.
    pub fn with_clock(
        mut self,
        now: std::sync::Arc<dyn Fn() -> Timestamp + Send + Sync>,
    ) -> Stopper {
        self.now = now;
        self
    }

    /// Ends the session `id` of `user`. `false` when it is unknown, already
    /// stopped or expired, or another user's (see [`Registry::stop`]).
    pub async fn stop(&self, user: &moss_platform::identity::User, id: &str) -> bool {
        let Some(stopped) = self.registry.stop(id, &user.id, (self.now)()) else {
            return false;
        };
        after_stop(self.engine.as_ref(), &user.username, &stopped).await;
        true
    }
}

/// What follows every stop, whichever client layer asked for it: a log line,
/// and vod stops the transcode runs that only this session used. Its media
/// requests carried the session id as their viewer (the `/video/` mount).
pub async fn after_stop(engine: &dyn moss_vodengine::Engine, username: &str, stopped: &Stopped) {
    let session = &stopped.session;
    tracing::info!(
        user = %username,
        item = %session.item.id,
        file = %session.file_id,
        mode = %session.mode,
        "playback: {} stopped watching {}",
        username,
        watched_title(&session.item)
    );
    engine.release(&session.id).await;
}

/// The title a log line names: "Alien (1979)" or "Lost S1E1".
fn watched_title(item: &Item) -> String {
    if !item.series_title.is_empty() {
        return format!("{} S{}E{}", item.series_title, item.season, item.episode);
    }
    if item.year > 0 {
        return format!("{} ({})", item.title, item.year);
    }
    item.title.clone()
}

#[cfg(test)]
mod tests;
