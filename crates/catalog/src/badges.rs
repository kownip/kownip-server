//! The badges of a title: the short facts a client draws on its poster (4K,
//! Dolby Vision, Atmos, the rating, the unwatched episodes, new). One read
//! gives the badges of a whole page of titles, with four queries at most, so
//! a list never asks per title. The same read says what the user watched of
//! each title ([`UserState`]).
//!
//! What a title with several files says:
//!
//! - A film or an episode counts its best file: by picture size, then by the
//!   HDR format, then by sound. All its values come from that one file.
//! - A series says, for each value on its own, the best one that more than
//!   half of its episodes with a file reach. One 4K episode does not make a 4K
//!   series. An episode whose file is not read yet counts as an episode that
//!   reaches nothing. Specials (season 0) do not count, unless the server has
//!   nothing else.
//!
//! The unwatched count, `new_until` and the user state belong to one user: an answer that
//! holds them is never shared between users.

use std::collections::HashMap;

use super::progress_time::{files_of, Stored};
use super::reads::{decode_ratings, Rating};
use super::*;
use moss_platform::db::{self, DbRef};

/// How long a title is new after the server added it.
pub const NEW_FOR_MS: i64 = 14 * 24 * 60 * 60 * 1000;
/// The titles of the first scan of a library are not new: a title counts when
/// it came this long after the library or later.
const FIRST_SCAN_MS: i64 = 24 * 60 * 60 * 1000;

/// The most ids one query names.
const ID_BATCH: usize = 500;

/// What one user watched of a title.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserState {
    /// A film: the user watched it. A series: they watched every episode that
    /// has a file, and there is one.
    pub watched: bool,
    /// A film they watched and play again: `progress` is the place in that
    /// playback.
    pub replay: bool,
    /// How far the user is in a film they started: the position and the
    /// duration in milliseconds, as its progress says them.
    pub progress: Option<(i64, i64)>,
}

/// What a title's badges can say. A fact that is not known is left out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TitleBadges {
    /// The size class of the picture: `2160p`, `1080p`, `720p` or `sd`.
    pub resolution: Option<&'static str>,
    /// `dolby_vision`, `hdr10plus`, `hdr10` or `hlg`; `None` for SDR.
    pub hdr: Option<&'static str>,
    /// `atmos`, `7.1` or `5.1`.
    pub audio: Option<&'static str>,
    /// Whether there is audio in two or more languages.
    pub multi_audio: bool,
    /// The rating the title sorts by, with its source.
    pub rating: Option<Rating>,
    /// The age rating; empty when unknown.
    pub content_rating: String,
    /// Whether the series goes on: `returning`, `ended` or `canceled`.
    pub status: Option<&'static str>,
    /// Episodes with a file that the user has not watched. Series only.
    pub unwatched: Option<i64>,
    /// Until when the title is new to the user.
    pub new_until: Option<Timestamp>,
    /// What the user watched of it. Not a badge: a list says it beside them.
    pub user_state: Option<UserState>,
}

/// The values of one file as one number that sorts files from worse to
/// better: size, HDR, sound and languages, one decimal digit each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rank(i64);

impl Rank {
    /// The digits, in the order of [`Rank::PARTS`].
    fn parts(self) -> [i64; 4] {
        [
            self.0 / 1000,
            self.0 / 100 % 10,
            self.0 / 10 % 10,
            self.0 % 10,
        ]
    }

    fn resolution(part: i64) -> Option<&'static str> {
        [None, Some("sd"), Some("720p"), Some("1080p"), Some("2160p")][part as usize]
    }

    fn hdr(part: i64) -> Option<&'static str> {
        [
            None,
            Some("hlg"),
            Some("hdr10"),
            Some("hdr10plus"),
            Some("dolby_vision"),
        ][part as usize]
    }

    fn audio(part: i64) -> Option<&'static str> {
        [None, Some("5.1"), Some("7.1"), Some("atmos")][part as usize]
    }
}

/// The best rank of the live files of one owner (`owner_kind` and `owner_id`
/// are SQL), 0 when it has none that was read.
///
/// The size classes are those of the title page (`heightClass` in kow): a
/// cropped film counts by its width. The probe tells neither Dolby Atmos nor
/// HDR10+, so those two come from the name the file or its release has, and
/// only over a format that can carry them: Atmos is a layer on TrueHD and
/// E-AC-3, HDR10+ one on HDR10.
fn file_rank_sql(owner_kind: &str, owner_id: &str) -> String {
    let name = "LOWER(COALESCE(f.release_title, '') || ' ' || f.rel_path)";
    // The name with a space for every separator, so a word can be found whole.
    let words = ["/", ".", "_", "-", "[", "]", "(", ")"]
        .iter()
        .fold(format!("({name} || ' ')"), |sql, separator| {
            format!("REPLACE({sql}, '{separator}', ' ')")
        });
    format!(
        "(SELECT CAST(COALESCE(MAX(\
           COALESCE((SELECT MAX(\
             CASE WHEN t.width >= 3400 OR t.height >= 2160 THEN 4000 \
                  WHEN t.width >= 1800 OR t.height >= 1080 THEN 3000 \
                  WHEN t.width >= 1200 OR t.height >= 720 THEN 2000 \
                  WHEN t.height > 0 THEN 1000 ELSE 0 END \
             + CASE WHEN t.hdr_format LIKE 'dolby_vision%' THEN 400 \
                    WHEN t.hdr_format = 'hdr10' AND ({name} LIKE '%hdr10+%' OR {name} LIKE '%hdr10p%') THEN 300 \
                    WHEN t.hdr_format = 'hdr10' THEN 200 \
                    WHEN t.hdr_format = 'hlg' THEN 100 ELSE 0 END) \
             FROM tracks t WHERE t.video_file_id = f.id AND t.type = 'video'), 0) \
           + COALESCE((SELECT MAX(\
             CASE WHEN t.codec IN ('truehd', 'eac3') AND {name} LIKE '%atmos%' AND {words} LIKE '% atmos %' THEN 30 \
                  WHEN t.channels >= 8 THEN 20 \
                  WHEN t.channels >= 6 THEN 10 ELSE 0 END) \
             + CASE WHEN MIN(NULLIF(NULLIF(t.language, ''), 'und')) \
                      <> MAX(NULLIF(NULLIF(t.language, ''), 'und')) THEN 1 ELSE 0 END \
             FROM tracks t WHERE t.video_file_id = f.id AND t.type = 'audio'), 0)\
         ), 0) AS BIGINT) \
         FROM video_files f \
         WHERE f.owner_kind = {owner_kind} AND f.owner_id = {owner_id} AND f.removed_at IS NULL)"
    )
}

/// The episodes of one series that share a rank.
struct EpisodeRow {
    rank: Rank,
    special: bool,
    episodes: i64,
}

/// For each part of the rank on its own, the best value that more than half
/// of the episodes reach.
fn most_episodes(rows: &[EpisodeRow]) -> [i64; 4] {
    let specials_only = rows.iter().all(|row| row.special);
    let counted: Vec<&EpisodeRow> = rows
        .iter()
        .filter(|row| specials_only || !row.special)
        .collect();
    let total: i64 = counted.iter().map(|row| row.episodes).sum();
    std::array::from_fn(|part| {
        (1..=9)
            .rev()
            .find(|value| {
                let reach: i64 = counted
                    .iter()
                    .filter(|row| row.rank.parts()[part] >= *value)
                    .map(|row| row.episodes)
                    .sum();
                reach * 2 > total
            })
            .unwrap_or(0)
    })
}

/// A provider's word for the state of a series as one of ours; `None` for one
/// that says neither (`Planned`, `In Production`).
fn series_status(raw: &str) -> Option<&'static str> {
    match raw.to_lowercase().as_str() {
        "returning series" | "continuing" => Some("returning"),
        "ended" => Some("ended"),
        "canceled" | "cancelled" => Some("canceled"),
        _ => None,
    }
}

impl TitleBadges {
    fn with_files(mut self, [resolution, hdr, audio, multi]: [i64; 4]) -> TitleBadges {
        self.resolution = Rank::resolution(resolution);
        self.hdr = Rank::hdr(hdr);
        self.audio = Rank::audio(audio);
        self.multi_audio = multi > 0;
        self
    }
}

/// The rating a title shows: the one it sorts by (`rating_score` in the
/// store). One without votes says nothing.
fn shown_rating(raw: &str) -> Result<Option<Rating>> {
    let ratings = decode_ratings(raw)?;
    let place = ratings.iter().position(|r| r.source == "tmdb").unwrap_or(0);
    Ok(ratings
        .into_iter()
        .nth(place)
        .filter(|r| r.value > 0.0 && r.votes > 0 && !r.source.is_empty()))
}

impl Store {
    /// The badges of the movies and series named, by id. `user` is whose
    /// progress counts; without one there is no unwatched count and nothing is
    /// new. The ids are titles the caller already knows it may show.
    pub async fn title_badges(
        &self,
        user: Option<&str>,
        movies: &[&str],
        series: &[&str],
    ) -> Result<HashMap<String, TitleBadges>> {
        let mut conn = self.db.acquire().await?;
        self.title_badges_on(&mut DbRef::Conn(&mut conn), user, movies, series)
            .await
    }

    /// As [`Self::title_badges`], on one held connection.
    pub(crate) async fn title_badges_on(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&str>,
        movies: &[&str],
        series: &[&str],
    ) -> Result<HashMap<String, TitleBadges>> {
        let mut out = HashMap::with_capacity(movies.len() + series.len());
        for ids in movies.chunks(ID_BATCH) {
            self.movie_badges(db, user, ids, &mut out).await?;
        }
        for ids in series.chunks(ID_BATCH) {
            self.series_badges(db, user, ids, &mut out).await?;
        }
        Ok(out)
    }

    /// The count of `user`'s progress changes. It moves with every answer
    /// about what they watched, so it is part of the cache tag of a list that
    /// says so. 0 when they never watched anything.
    pub(crate) async fn progress_revision_on(&self, db: &mut DbRef<'_>, user: &str) -> Result<i64> {
        let row = db
            .query("SELECT revision FROM progress_revisions WHERE user_id = ?")
            .bind(user)
            .fetch_optional_on(db)
            .await?;
        Ok(match row {
            Some(row) => row.get("revision")?,
            None => 0,
        })
    }

    /// The badges of `ids` movies in one row each: the user, then the ids.
    pub(crate) fn movie_badges_sql(&self, ids: usize) -> String {
        format!(
            "SELECT m.id, m.ratings, m.content_rating, m.added_at, l.created_at AS library_at, \
             {rank} AS file_rank, \
             EXISTS (SELECT 1 FROM video_files f WHERE f.owner_kind = '{OWNER_MOVIE}' \
                 AND f.owner_id = m.id AND f.removed_at IS NULL) AS available, \
             p.watched, p.replay, p.position_ms, p.duration_ms, p.video_file_id \
             FROM movies m JOIN libraries l ON l.id = m.library_id \
             LEFT JOIN watch_progress p \
                 ON p.user_id = ? AND p.owner_kind = '{OWNER_MOVIE}' AND p.owner_id = m.id \
             WHERE m.id IN ({marks})",
            rank = file_rank_sql(&format!("'{OWNER_MOVIE}'"), "m.id"),
            marks = marks(ids),
        )
    }

    /// The episodes of `ids` series, one row for each rank a series holds: the
    /// user, then the ids.
    pub(crate) fn series_badges_sql(&self, ids: usize) -> String {
        format!(
            "SELECT series_id, special, file_rank, COUNT(*) AS episodes, \
             CAST(SUM(unwatched) AS BIGINT) AS unwatched, CAST(MAX(started) AS BIGINT) AS started \
             FROM (SELECT e.series_id, \
                 CASE WHEN n.number = 0 THEN 1 ELSE 0 END AS special, \
                 {rank} AS file_rank, \
                 CASE WHEN p.watched = TRUE THEN 0 ELSE 1 END AS unwatched, \
                 CASE WHEN p.watched = TRUE OR p.position_ms > 0 THEN 1 ELSE 0 END AS started \
                 FROM episodes e JOIN seasons n ON n.id = e.season_id \
                 LEFT JOIN watch_progress p \
                     ON p.user_id = ? AND p.owner_kind = '{OWNER_EPISODE}' AND p.owner_id = e.id \
                 WHERE e.has_file = TRUE AND e.series_id IN ({marks})) q \
             GROUP BY series_id, special, file_rank",
            rank = file_rank_sql(&format!("'{OWNER_EPISODE}'"), "e.id"),
            marks = marks(ids),
        )
    }

    async fn movie_badges(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&str>,
        ids: &[&str],
        out: &mut HashMap<String, TitleBadges>,
    ) -> Result<()> {
        let sql = self.movie_badges_sql(ids.len());
        let mut query = db.query(&sql).bind(user.unwrap_or_default());
        for id in ids {
            query = query.bind(*id);
        }
        let rows = query.fetch_all_on(db).await?;
        let mut started = HashMap::new();
        for row in &rows {
            let watched = row.get::<Option<bool>>("watched")?.unwrap_or_default();
            let position_ms = row.get::<Option<i64>>("position_ms")?.unwrap_or_default();
            if watched || position_ms > 0 {
                let id: String = row.get("id")?;
                let duration_ms = row.get::<Option<i64>>("duration_ms")?.unwrap_or_default();
                let file_id = nullable(row, "video_file_id")?;
                let replay = row.get::<Option<bool>>("replay")?.unwrap_or_default();
                started.insert(id, (file_id, position_ms, duration_ms, watched, replay));
            }
        }
        let ids: Vec<String> = started.keys().cloned().collect();
        let files = files_of(db, OWNER_MOVIE, &ids).await?;
        for row in &rows {
            let id: String = row.get("id")?;
            let progress = started.get(&id);
            let state = match progress {
                Some((file_id, position_ms, duration_ms, watched, replay)) => {
                    let stored = Stored {
                        file_id,
                        position_ms: *position_ms,
                        duration_ms: *duration_ms,
                        finished: *watched && !*replay,
                    };
                    UserState {
                        watched: *watched,
                        replay: *replay,
                        progress: Some(stored.on_files(files.get(&id))),
                    }
                }
                None => UserState::default(),
            };
            let new = self.new_until(user, row, row.get("available")?, progress.is_some())?;
            let badges = TitleBadges {
                rating: shown_rating(&nullable(row, "ratings")?)?,
                content_rating: nullable(row, "content_rating")?,
                new_until: new,
                user_state: user.map(|_| state),
                ..TitleBadges::default()
            };
            let rank = Rank(row.get("file_rank")?);
            out.insert(id, badges.with_files(rank.parts()));
        }
        Ok(())
    }

    async fn series_badges(
        &self,
        db: &mut DbRef<'_>,
        user: Option<&str>,
        ids: &[&str],
        out: &mut HashMap<String, TitleBadges>,
    ) -> Result<()> {
        // The episodes first: few rows, one for each rank a series holds.
        let sql = self.series_badges_sql(ids.len());
        let mut query = db.query(&sql).bind(user.unwrap_or_default());
        for id in ids {
            query = query.bind(*id);
        }
        #[derive(Default)]
        struct Held {
            rows: Vec<EpisodeRow>,
            unwatched: i64,
            started: bool,
        }
        let mut held: HashMap<String, Held> = HashMap::new();
        for row in &query.fetch_all_on(db).await? {
            let one = held.entry(row.get("series_id")?).or_default();
            one.unwatched += row.get::<i64>("unwatched")?;
            one.started |= row.get::<i64>("started")? > 0;
            one.rows.push(EpisodeRow {
                rank: Rank(row.get("file_rank")?),
                special: row.get::<i32>("special")? > 0,
                episodes: row.get("episodes")?,
            });
        }
        let sql = format!(
            "SELECT s.id, s.ratings, s.content_rating, s.status, s.added_at, l.created_at AS library_at \
             FROM series s JOIN libraries l ON l.id = s.library_id WHERE s.id IN ({})",
            marks(ids.len()),
        );
        let mut query = db.query(&sql);
        for id in ids {
            query = query.bind(*id);
        }
        for row in &query.fetch_all_on(db).await? {
            let id: String = row.get("id")?;
            let one = held.remove(&id).unwrap_or_default();
            let badges = TitleBadges {
                rating: shown_rating(&nullable(row, "ratings")?)?,
                content_rating: nullable(row, "content_rating")?,
                status: series_status(&nullable(row, "status")?),
                unwatched: user.map(|_| one.unwatched),
                user_state: user.map(|_| UserState {
                    watched: !one.rows.is_empty() && one.unwatched == 0,
                    replay: false,
                    progress: None,
                }),
                new_until: self.new_until(user, row, !one.rows.is_empty(), one.started)?,
                ..TitleBadges::default()
            };
            out.insert(id, badges.with_files(most_episodes(&one.rows)));
        }
        Ok(())
    }

    /// Until when a title is new to `user`: the server added it in the last
    /// two weeks, after the first scan of its library, it has a file, and the
    /// user did not start it.
    fn new_until(
        &self,
        user: Option<&str>,
        row: &db::Row,
        available: bool,
        started: bool,
    ) -> Result<Option<Timestamp>> {
        let added: i64 = row.get("added_at")?;
        let library: i64 = row.get("library_at")?;
        let until = added + NEW_FOR_MS;
        let new = user.is_some()
            && available
            && !started
            && added >= library + FIRST_SCAN_MS
            && until > self.now();
        Ok(new.then_some(Timestamp(until)))
    }
}

fn marks(count: usize) -> String {
    vec!["?"; count].join(", ")
}
