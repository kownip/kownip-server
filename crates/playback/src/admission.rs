//! Limits how many videos the server converts at once.
//!
//! One conversion is one stream that re-encodes the video: a file at one output
//! with one audio track. People who watch the same stream share its ffmpeg, so
//! it counts once and one more viewer of it is never refused. A direct play, a
//! remux and an audio-only conversion never come here.
//!
//! A start that is admitted holds a [`Slot`], and the slot belongs to the
//! playback session the start opens. The session registry says whether the slot
//! still counts ([`Registry::watching`]): a stop, a closed tab, another title, an
//! expired link and a reported playback error all end it there, so the limiter
//! has no end path of its own that could be missed. A session without a request
//! for the registry's drop gap (a long pause, a crashed player) does not count
//! either, until it asks for something again. A stream that was admitted once is
//! never refused later.
//!
//! The viewer's own earlier stream does not count against them: a player asks
//! for the new quality, audio or subtitles before it stops the old stream.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::sessions::{Registry, Watching};
use moss_platform::machine::Machine;
use moss_platform::timestamp::{Duration, Timestamp, SECOND};
use moss_vodengine::{TranscodeEvent, TranscodeSpec};

/// The busy hint for a refused request: an estimate, not a promise.
pub const RETRY_AFTER: Duration = Duration(5 * SECOND.nanos());

/// The setting's value for "the server decides" ([`automatic`]).
pub const AUTOMATIC: i64 = 0;
/// The setting's value for "no limit".
pub const NO_LIMIT: i64 = -1;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// How many videos a machine converts at once without running out of memory or
/// falling far behind the players. At least 1.
///
/// Measured on 2026-12-22 with kownip's own ffmpeg arguments (a 4K HDR10 HEVC
/// film to H.264 with tone mapping, libx264 veryfast), the most memory one
/// ffmpeg used:
///
/// | cores | to 1080p | to 4K | cost here |
/// | --- | --- | --- | --- |
/// | 4 | 875 MiB | 1533 MiB | 1600 MiB |
/// | 8 | 1112 MiB | 2132 MiB | 2176 MiB |
/// | 16 | 1548 MiB | 3135 MiB | 3328 MiB |
/// | 32 | 1966 MiB | 4704 MiB | 5632 MiB |
///
/// ffmpeg starts threads for each core, and each holds pictures, so the cost
/// grows with the cores. A quarter of the memory, and at least 1 GiB, stays for
/// kownip and the system. Each conversion also gets two cores.
///
/// A hardware encoder does not change the number: the decoder and the tone
/// mapping stay in software, so the same film still took 60 to 80% of this memory
/// and as much CPU time.
pub fn automatic(machine: Machine) -> i64 {
    let Some(memory) = machine.memory else {
        return 1;
    };
    let cost = GIB + 144 * MIB * machine.cores;
    let spare = memory.saturating_sub((memory / 4).max(GIB));
    (spare / cost).min(machine.cores / 2).max(1) as i64
}

/// The limit a setting value means on a machine whose automatic number is
/// `automatic`; `None` is no limit.
pub fn limit_of(setting: i64, automatic: i64) -> Option<i64> {
    match setting {
        AUTOMATIC => Some(automatic),
        n if n < 0 => None,
        n => Some(n),
    }
}

/// Who asks for a conversion: enough to know the same player again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Player {
    /// The account.
    pub user_id: String,
    /// The id the player made up for itself; empty when it sent none.
    pub player_id: String,
    /// The movie or episode.
    pub item_id: String,
    /// The app's name.
    pub client_name: String,
    /// The app's address.
    pub client_ip: String,
}

impl Player {
    /// Whether `other` is this player with another stream. The player's id says
    /// so. A page that was loaded again, and an app that sends no id, is known
    /// by the same user with the same app at the same address and title.
    fn is(&self, other: &Player) -> bool {
        self.user_id == other.user_id
            && ((!self.player_id.is_empty() && self.player_id == other.player_id)
                || (self.item_id == other.item_id
                    && self.client_name == other.client_name
                    && self.client_ip == other.client_ip))
    }
}

/// The stream a start wants to convert.
#[derive(Debug, Clone, Default)]
pub struct Conversion {
    /// The source file.
    pub file_id: String,
    /// The picture it becomes.
    pub spec: TranscodeSpec,
    /// The audio track in it.
    pub audio_track: i64,
    /// The segment format: "mpegts" or "fmp4".
    pub packager: String,
    /// Who asks.
    pub player: Player,
}

/// Counts the running conversions. It is safe for concurrent use.
pub struct Limiter {
    sessions: Arc<Registry>,
    on_reject: Option<Arc<dyn Fn() + Send + Sync>>,
    on_idle: Option<Arc<dyn Fn() + Send + Sync>>,
    now: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    inner: Mutex<Inner>,
}

struct Inner {
    /// `None` is no limit.
    limit: Option<i64>,
    next: u64,
    held: Vec<Held>,
    /// The live ffmpeg processes per picture ([`picture`]). People at far-apart
    /// places of one stream each have their own.
    runs: HashMap<String, usize>,
    /// Whether a conversion counted since `on_idle` last ran.
    busy: bool,
}

/// One admitted start.
struct Held {
    id: u64,
    /// The ffmpeg output it watches, without the audio.
    picture: String,
    /// The whole stream: the picture with its audio track and format.
    stream: String,
    player: Player,
    /// The session it opened; `None` until then.
    session: Option<String>,
}

/// The right to convert one stream. It counts from the admission on. Give it to
/// the session with [`Slot::belongs_to`]; dropped before that, the start failed
/// and the slot is free again.
#[must_use = "a slot that is dropped is free again"]
pub struct Slot {
    limiter: Arc<Limiter>,
    id: u64,
}

impl Slot {
    /// The start opened the session `session_id`: the slot ends with it.
    pub fn belongs_to(self, session_id: &str) {
        let mut inner = self.limiter.lock();
        if let Some(held) = inner.held.iter_mut().find(|held| held.id == self.id) {
            held.session = Some(session_id.to_string());
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut inner = self.limiter.lock();
        inner
            .held
            .retain(|held| held.id != self.id || held.session.is_some());
    }
}

impl std::fmt::Debug for Limiter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Limiter").finish_non_exhaustive()
    }
}

impl Limiter {
    /// Builds a limiter over the playback sessions. `limit` is the most
    /// conversions at once; `None` is no limit.
    pub fn new(limit: Option<i64>, sessions: Arc<Registry>) -> Limiter {
        Limiter {
            sessions,
            on_reject: None,
            on_idle: None,
            now: Arc::new(Timestamp::now),
            inner: Mutex::new(Inner {
                limit,
                next: 0,
                held: Vec::new(),
                runs: HashMap::new(),
                busy: false,
            }),
        }
    }

    /// Installs a callback that runs whenever [`Limiter::admit`] refuses a
    /// request. The application uses it to count rejections in its metrics.
    pub fn with_on_reject(mut self, callback: Arc<dyn Fn() + Send + Sync>) -> Limiter {
        self.on_reject = Some(callback);
        self
    }

    /// Installs a callback that runs when an ffmpeg ends and no conversion is
    /// left, before [`Limiter::busy_until`] says so by itself.
    pub fn with_on_idle(mut self, callback: Arc<dyn Fn() + Send + Sync>) -> Limiter {
        self.on_idle = Some(callback);
        self
    }

    /// Replaces the clock; the tests pin it.
    pub fn with_clock(mut self, now: Arc<dyn Fn() -> Timestamp + Send + Sync>) -> Limiter {
        self.now = now;
        self
    }

    /// Changes the limit. It applies to the next start; streams that run keep
    /// running.
    pub fn set_limit(&self, limit: Option<i64>) {
        self.lock().limit = limit;
    }

    /// Admits the start of `wanted`, or says when to ask again.
    pub fn admit(self: &Arc<Self>, wanted: Conversion) -> Result<Slot, Duration> {
        let now = (self.now)();
        let mut inner = self.lock();
        let picture = picture(&wanted.file_id, &wanted.spec);
        let stream = format!(
            "{picture}\u{0}{}\u{0}{}",
            wanted.audio_track, wanted.packager
        );
        let live = self.live(&mut inner, now);
        // One more viewer of a stream that runs starts no conversion.
        let shared = live.iter().any(|(i, _)| inner.held[*i].stream == stream);
        let others = live
            .iter()
            .map(|(i, _)| &inner.held[*i])
            .filter(|held| !held.player.is(&wanted.player));
        let full = inner
            .limit
            .is_some_and(|limit| conversions(others, &inner.runs) as i64 >= limit);
        if full && !shared {
            drop(inner);
            if let Some(on_reject) = &self.on_reject {
                on_reject();
            }
            return Err(RETRY_AFTER);
        }
        inner.next += 1;
        let id = inner.next;
        inner.busy = true;
        inner.held.push(Held {
            id,
            picture,
            stream,
            player: wanted.player,
            session: None,
        });
        drop(inner);
        Ok(Slot {
            limiter: Arc::clone(self),
            id,
        })
    }

    /// How many conversions run now.
    pub fn running(&self) -> usize {
        let now = (self.now)();
        let mut inner = self.lock();
        let live = self.live(&mut inner, now);
        conversions(live.iter().map(|(i, _)| &inner.held[*i]), &inner.runs)
    }

    /// Until when a conversion counts at the latest, if its viewer asks for
    /// nothing more; `None` when none runs.
    pub fn busy_until(&self) -> Option<Timestamp> {
        let now = (self.now)();
        let mut inner = self.lock();
        let live = self.live(&mut inner, now);
        live.into_iter().map(|(_, until)| until).max_by_key(|t| t.0)
    }

    /// Follows vod's ffmpeg processes.
    pub fn observe(&self, event: &TranscodeEvent) {
        // An audio-only conversion has no picture.
        if event.spec.video_codec.is_empty() {
            return;
        }
        let picture = picture(&moss_vodengine::id_text(&event.id), &event.spec);
        let now = (self.now)();
        let mut inner = self.lock();
        match event.kind.as_str() {
            "start" => *inner.runs.entry(picture).or_default() += 1,
            "end" => {
                if let Some(runs) = inner.runs.get_mut(&picture) {
                    *runs -= 1;
                    if *runs == 0 {
                        inner.runs.remove(&picture);
                    }
                }
                if inner.busy && self.live(&mut inner, now).is_empty() {
                    inner.busy = false;
                    drop(inner);
                    if let Some(on_idle) = &self.on_idle {
                        on_idle();
                    }
                }
            }
            _ => {}
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().expect("admission: lock")
    }

    /// The slots that count at `now`, each with the time it counts until. The
    /// slots of ended sessions are removed.
    fn live(&self, inner: &mut Inner, now: Timestamp) -> Vec<(usize, Timestamp)> {
        let mut live = Vec::new();
        let mut kept = 0;
        inner.held.retain(|held| {
            let watching = match &held.session {
                // The start opens its session within moments.
                None => Watching::Until(now.add(RETRY_AFTER)),
                Some(id) => self.sessions.watching(id, now),
            };
            if let Watching::Until(until) = watching {
                live.push((kept, until));
            }
            let keep = watching != Watching::Ended;
            kept += usize::from(keep);
            keep
        });
        live
    }
}

/// How many conversions the slots are: the streams they watch, or the ffmpeg
/// processes when there are more, because viewers of one stream are at
/// far-apart places. A viewer is at one place, so there are never more than
/// viewers.
fn conversions<'a>(
    held: impl Iterator<Item = &'a Held>,
    processes: &HashMap<String, usize>,
) -> usize {
    let mut pictures: HashMap<&str, (HashSet<&str>, usize)> = HashMap::new();
    for held in held {
        let (streams, viewers) = pictures.entry(&held.picture).or_default();
        streams.insert(&held.stream);
        *viewers += 1;
    }
    pictures
        .into_iter()
        .map(|(picture, (streams, viewers))| {
            let running = processes.get(picture).copied().unwrap_or(0);
            running.clamp(streams.len(), viewers)
        })
        .sum()
}

/// Names what ffmpeg makes of a file's video, as an event of vod names it.
fn picture(file_id: &str, spec: &TranscodeSpec) -> String {
    format!(
        "{file_id}\u{0}{}\u{0}{}\u{0}{}\u{0}{}",
        spec.video_codec, spec.max_height, spec.max_bitrate_bps, spec.burn_subtitle
    )
}

#[cfg(test)]
mod tests;
