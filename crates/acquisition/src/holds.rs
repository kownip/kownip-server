//! Held releases: what a search found but may not download yet, because the
//! delay profile waits for a better release or a Usenet post is too new.
//!
//! One row of `held_releases` is one wanted thing (a film, episodes, a season
//! pack) with the releases found for it, best first. Every automatic grab
//! goes through [`TitleSearch::take`]: it judges what was just found together
//! with what is held, and then downloads one, holds them, or lets go.
//!
//! - **A better release** found meanwhile is ranked with the held ones, and
//!   does not start the wait again ([`moss_release::delay`]).
//! - **The rules are read each time.** A shorter delay, a switched off
//!   protocol, a blocklist entry or a new profile counts at the next look, and
//!   [`LiveRules::recheck`](super::live_rules::LiveRules::recheck) looks at once.
//! - **A hold ends** when its request is closed, its title is gone or no
//!   longer wanted, or a download for it is open.
//! - **A download that does not start** moves on to the next release, then
//!   tries again after [`RETRY_BACKOFF`], and then lets go: the timed searches
//!   find the title again.
//! - **Two searches at once** for the same film or episode take turns
//!   ([`ITEM_LOCKS`]), and the second sees what the first did.
//!
//! The rows survive a restart. [`HELD`] is the job that looks at them: at the
//! start, every [`CHECK_EVERY`] and after a change of the rules.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::blocklist::Blocklist;
use super::grab::{json_column, protocol_key, protocol_of, GrabError, GrabRecord, KeyLocks};
use super::requests::{Requests, RETRY_BACKOFF};
use super::search::{Answers, Error as SearchError, Found, MatchedFormat, SearchInput};
use super::titles::{
    apply_fit, grab_best, reasons, worse, Error, Fit, Item, ItemOutcome, OutcomeKind, Reason,
    RequestScope, TargetItem, Title, TitleKind, TitleSearch, SEASON_PACK_MIN,
};
use super::wanted::InFlight;
use crate::clients::store::StoredIndexer;
use moss_download::indexer::IndexerRelease;
use moss_jobs::schedules::OneTaskJob;
use moss_jobs::tasks::{self, Kind, Level, Priority, Scheduler, TaskFailure};
use moss_jobs::timer::{First, Timer, When};
use moss_platform::changes::Change;
use moss_platform::db::{self, Db, Row};
use moss_platform::timestamp::{Duration, Timestamp};
use moss_release::delay::{keep, verdict, Candidate, Patience, Verdict, Why};
use moss_release::{Held, Protocol};

/// The most releases one hold keeps (and the oldest of each protocol).
pub const MAX_RELEASES: usize = 20;

/// How often the held releases are looked at.
pub const CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// The code of the outcome when a download for the wanted thing is open.
pub const ALREADY_DOWNLOADING: &str = "already_downloading";

/// The job that looks at the held releases.
pub const HELD: OneTaskJob = OneTaskJob {
    job: "downloads.held",
    key: "downloads.held",
    task: "downloads.held",
    level: Priority::Background,
};

/// The films and episodes a search decides about now.
static ITEM_LOCKS: KeyLocks = KeyLocks::new();

/// Why a hold waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldReason {
    /// The delay profile waits for a better release.
    Delay,
    /// The Usenet post is newer than the minimum age.
    MinimumAge,
    /// The download did not start; it is tried again.
    Retry,
}

impl HoldReason {
    fn key(self) -> &'static str {
        match self {
            HoldReason::Delay => "delay",
            HoldReason::MinimumAge => "minimum_age",
            HoldReason::Retry => "retry",
        }
    }

    fn from_key(key: &str) -> HoldReason {
        match key {
            "minimum_age" => HoldReason::MinimumAge,
            "retry" => HoldReason::Retry,
            _ => HoldReason::Delay,
        }
    }
}

/// One held release.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldRelease {
    /// The indexer that listed it.
    pub indexer_id: String,
    /// The indexer's name then.
    pub indexer_name: String,
    /// `usenet` or `torrent`.
    pub protocol: String,
    /// When kownip found it, in Unix milliseconds.
    pub found_at: i64,
    /// The quality key.
    pub quality: String,
    /// The custom formats it matches, with their scores.
    pub custom_formats: Vec<MatchedFormat>,
    /// The audio languages its name names.
    pub languages: Vec<String>,
    /// The release as the indexer listed it. Its links may carry the
    /// indexer's API key: never show them.
    pub release: IndexerRelease,
}

/// The releases held for one wanted thing.
#[derive(Debug, Clone, PartialEq)]
pub struct Hold {
    /// The id.
    pub id: String,
    /// What names the wanted thing.
    key: String,
    /// A film or a series.
    pub kind: TitleKind,
    /// The film's or the series' id.
    pub title_id: String,
    /// The season of a season pack.
    pub season: Option<u32>,
    /// The film's or the episodes' ids.
    pub item_ids: Vec<String>,
    /// The request it is for.
    pub request_id: Option<String>,
    scope: Option<RequestScope>,
    /// A person started the search: only the minimum age holds.
    pub by_hand: bool,
    monitored: bool,
    /// What the download is for, as a grab's target.
    pub target: serde_json::Value,
    /// The releases, best first.
    pub releases: Vec<HeldRelease>,
    /// When one may be downloaded, or is tried again.
    pub due_at: Timestamp,
    /// What it waits for.
    pub reason: HoldReason,
    /// Downloads that did not start.
    pub attempts: u32,
    /// Why the last one did not start.
    pub message: Option<String>,
    /// When the first release was found.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
}

impl Hold {
    /// Whether its download did not start and is tried again later.
    fn retries_later(&self) -> bool {
        self.reason == HoldReason::Retry && self.due_at > Timestamp::now()
    }
}

/// Keeps holds.
#[derive(Clone)]
pub struct HoldStore {
    db: Db,
}

const COLUMNS: &str = "id, wanted_key, title_kind, title_id, season, item_ids, request_id, scope, \
     by_hand, monitored, target, releases, due_at, reason, attempts, message, created_at, \
     updated_at";

fn scan(row: &Row) -> Result<Hold, db::Error> {
    let text = |column: &str| -> Result<String, db::Error> { row.get(column) };
    let season: Option<i64> = row.get("season")?;
    let scope: Option<String> = row.get("scope")?;
    let attempts: i64 = row.get("attempts")?;
    Ok(Hold {
        id: text("id")?,
        key: text("wanted_key")?,
        kind: if text("title_kind")? == TitleKind::Movie.key() {
            TitleKind::Movie
        } else {
            TitleKind::Series
        },
        title_id: text("title_id")?,
        season: season.and_then(|s| u32::try_from(s).ok()),
        item_ids: json_column("held_releases.item_ids", &text("item_ids")?)?,
        request_id: row.get("request_id")?,
        scope: scope
            .map(|s| json_column("held_releases.scope", &s))
            .transpose()?,
        by_hand: row.get("by_hand")?,
        monitored: row.get("monitored")?,
        target: json_column("held_releases.target", &text("target")?)?,
        releases: json_column("held_releases.releases", &text("releases")?)?,
        due_at: Timestamp(row.get("due_at")?),
        reason: HoldReason::from_key(&text("reason")?),
        attempts: u32::try_from(attempts).unwrap_or_default(),
        message: row.get("message")?,
        created_at: Timestamp(row.get("created_at")?),
        updated_at: Timestamp(row.get("updated_at")?),
    })
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("a hold is JSON")
}

impl HoldStore {
    /// A store over `db`.
    pub fn new(db: Db) -> HoldStore {
        HoldStore { db }
    }

    /// Every hold: season packs first (one takes the place of its episodes),
    /// then the one due first.
    pub async fn list(&self) -> Result<Vec<Hold>, db::Error> {
        let sql = format!(
            "SELECT {COLUMNS} FROM held_releases \
             ORDER BY CASE WHEN season IS NULL THEN 1 ELSE 0 END, due_at, id"
        );
        self.db
            .query(&sql)
            .fetch_all(&self.db)
            .await?
            .iter()
            .map(scan)
            .collect()
    }

    /// Whether anything is held.
    pub async fn any(&self) -> Result<bool, db::Error> {
        Ok(self
            .db
            .query("SELECT 1 FROM held_releases LIMIT 1")
            .fetch_optional(&self.db)
            .await?
            .is_some())
    }

    /// One hold.
    pub async fn get(&self, id: &str) -> Result<Option<Hold>, db::Error> {
        self.by("id", id).await
    }

    async fn by(&self, column: &'static str, value: &str) -> Result<Option<Hold>, db::Error> {
        let sql = format!("SELECT {COLUMNS} FROM held_releases WHERE {column} = ?");
        self.db
            .query(&sql)
            .bind(value)
            .fetch_optional(&self.db)
            .await?
            .as_ref()
            .map(scan)
            .transpose()
    }

    /// Lets go of hold `id`; whether it was there.
    pub async fn delete(&self, id: &str) -> Result<bool, db::Error> {
        let gone = self
            .db
            .query("DELETE FROM held_releases WHERE id = ?")
            .bind(id)
            .execute(&self.db)
            .await?
            > 0;
        if gone {
            self.db.announce(vec![Change::grab(id)]);
        }
        Ok(gone)
    }

    /// Lets go of everything held for request `request_id` (it is over).
    pub async fn delete_of_request(&self, request_id: &str) -> Result<(), db::Error> {
        let rows = self
            .db
            .query("DELETE FROM held_releases WHERE request_id = ? RETURNING id")
            .bind(request_id)
            .fetch_all(&self.db)
            .await?;
        let mut changes = Vec::with_capacity(rows.len());
        for row in &rows {
            changes.push(Change::grab(row.get::<String>("id")?));
        }
        self.db.announce(changes);
        Ok(())
    }

    /// Writes `hold`. With `old`, the row it replaces: nothing is written when
    /// nothing changed, and a row that was removed meanwhile stays removed.
    async fn save(&self, hold: &Hold, old: Option<&Hold>) -> Result<(), db::Error> {
        if let Some(old) = old {
            let mut same = old.clone();
            same.updated_at = hold.updated_at;
            if same == *hold {
                return Ok(());
            }
        }
        let query = match old {
            None => self.db.query(
                "INSERT INTO held_releases (wanted_key, title_kind, title_id, season, item_ids, \
                 request_id, scope, by_hand, monitored, target, releases, due_at, reason, attempts, \
                 message, created_at, updated_at, id) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            ),
            Some(_) => self.db.query(
                "UPDATE held_releases SET wanted_key = ?, title_kind = ?, title_id = ?, season = ?, \
                 item_ids = ?, request_id = ?, scope = ?, by_hand = ?, monitored = ?, target = ?, \
                 releases = ?, due_at = ?, reason = ?, attempts = ?, message = ?, created_at = ?, \
                 updated_at = ? WHERE id = ?",
            ),
        };
        let written = query
            .bind(hold.key.as_str())
            .bind(hold.kind.key())
            .bind(hold.title_id.as_str())
            .bind(hold.season.map(i64::from))
            .bind(json(&hold.item_ids))
            .bind(hold.request_id.clone())
            .bind(hold.scope.as_ref().map(json))
            .bind(hold.by_hand)
            .bind(hold.monitored)
            .bind(json(&hold.target))
            .bind(json(&hold.releases))
            .bind(hold.due_at.0)
            .bind(hold.reason.key())
            .bind(i64::from(hold.attempts))
            .bind(hold.message.clone())
            .bind(hold.created_at.0)
            .bind(hold.updated_at.0)
            .bind(hold.id.as_str())
            .execute(&self.db)
            .await?;
        if written > 0 {
            self.db.announce(vec![Change::grab(hold.id.as_str())]);
        }
        Ok(())
    }
}

// --- one wanted thing --------------------------------------------------------

/// Where the releases come from.
pub(super) enum Source {
    /// Ask the indexers.
    Ask,
    /// The RSS sync read them.
    Read(Vec<(StoredIndexer, Vec<IndexerRelease>)>),
    /// Only those held already.
    Held,
}

/// Who wants the release, and so how long it waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// kownip on its own: the delay and the minimum age hold.
    Automatic,
    /// A person started the search: only the minimum age holds.
    ByHand,
    /// A person asked to download what is held: nothing holds.
    Now,
}

/// What a release is for: a film, one or more episodes, or a season pack.
#[derive(Clone, Copy)]
pub(super) struct Want<'a> {
    pub(super) title: &'a Title,
    /// The film, or the episodes in order; never empty.
    pub(super) items: &'a [Item],
    /// The season releases name, for a season pack.
    pub(super) pack: Option<u32>,
}

impl Want<'_> {
    /// What names it. Episodes are named by their ids, a pack by its season:
    /// its episodes change as they come in one by one.
    fn key(&self) -> String {
        let title = format!("{}:{}", self.title.kind.key(), self.title.id);
        match (self.title.kind, self.pack) {
            (TitleKind::Movie, _) => title,
            (TitleKind::Series, Some(season)) => format!("{title}:pack:{season}"),
            (TitleKind::Series, None) => format!("{title}:episodes:{}", self.ids().join(",")),
        }
    }

    /// The ids of its items, sorted.
    fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.items.iter().map(|i| i.id.clone()).collect();
        ids.sort();
        ids
    }

    /// The file a release must beat: for a pack the worst one, and none when
    /// an episode has no file.
    fn held(&self) -> Option<Held> {
        if self.pack.is_none() {
            return self.items[0].held;
        }
        self.items
            .iter()
            .map(|e| e.held)
            .collect::<Option<Vec<Held>>>()
            .and_then(|all| {
                all.into_iter()
                    .reduce(|a, b| worse(&self.title.profile, a, b))
            })
    }

    fn input(&self) -> SearchInput {
        TitleSearch::input(
            self.title,
            &self.items[0],
            false,
            self.held(),
            self.pack.is_some(),
        )
    }

    fn fit(&self) -> Fit {
        match (self.title.kind, self.pack) {
            (TitleKind::Movie, _) => Fit::Movie,
            (TitleKind::Series, Some(season)) => Fit::Pack(season),
            (TitleKind::Series, None) => self.items[0].fit(),
        }
    }

    /// The grab target. It names the episodes' own season.
    fn target(&self) -> serde_json::Value {
        let numbers: Vec<TargetItem> = self.items.iter().filter_map(Item::target_episode).collect();
        match self.title.kind {
            TitleKind::Movie => TitleSearch::target(self.title, None, &[]),
            TitleKind::Series => TitleSearch::target(self.title, self.items[0].season, &numbers),
        }
    }
}

fn held_release(found: &Found, found_at: i64) -> HeldRelease {
    HeldRelease {
        indexer_id: found.indexer_id.clone(),
        indexer_name: found.indexer_name.clone(),
        protocol: protocol_key(found.protocol).to_string(),
        found_at,
        quality: found.decision.quality.key().to_string(),
        custom_formats: found.custom_formats.clone(),
        languages: found
            .release
            .parsed
            .languages
            .iter()
            .map(|l| l.to_string())
            .collect(),
        release: found.item.clone(),
    }
}

/// The delay rule's view of `found`.
pub(super) fn candidate(found: &Found, found_at: i64) -> Candidate {
    Candidate {
        protocol: found.protocol,
        posted: found.item.published.map(|t| t.0),
        found: found_at,
        highest_quality: found.highest_quality,
        score: found.decision.score,
    }
}

fn search_error(e: SearchError) -> Error {
    match e {
        SearchError::ProfileNotFound => Error::NoProfile,
        e => Error::Store(e.to_string()),
    }
}

/// What came of looking at a hold.
#[derive(Debug)]
pub(super) enum Settled {
    /// It still waits.
    Waiting,
    /// A release was sent to a client.
    Grabbed(Box<GrabRecord>),
    /// The download did not start. The hold tries again, unless it did so
    /// often enough.
    Failed(GrabError, Protocol),
    /// It was let go: nothing held may be downloaded, or nothing wants it.
    Dropped,
}

impl TitleSearch {
    /// Finds a release for `want` and downloads it, or holds it (see the
    /// module). [`GrabError::RequestClosed`] when the request that wants it
    /// was closed meanwhile.
    pub(super) async fn take(
        &self,
        want: Want<'_>,
        source: Source,
        how: How,
    ) -> Result<ItemOutcome, Error> {
        let store = HoldStore::new(self.db().clone());
        let key = want.key();
        let before = store.by("wanted_key", &key).await?.is_some();
        // The indexers are asked before the lock: they may take long.
        let answers = match source {
            Source::Ask => Some(
                self.searcher()
                    .ask_all(&want.input())
                    .await
                    .map_err(search_error)?,
            ),
            Source::Read(read) => Some(Answers::read(read)),
            Source::Held => None,
        };
        let _turn = ITEM_LOCKS.lock(want.ids()).await;
        let old = store.by("wanted_key", &key).await?;
        // Something was held for it, and may have been downloaded or let go
        // while the indexers answered.
        let was_held = before || old.is_some();
        let mut result = ItemOutcome {
            kind: OutcomeKind::NoResults,
            grab: None,
            reasons: Vec::new(),
            releases: 0,
            indexers_asked: 0,
            grab_error: None,
            held_until: None,
        };
        if answers.is_none() && old.is_none() {
            // Removed while this waited for its turn.
            return Ok(result);
        }
        if let Some(old) = old.as_ref().filter(|_| answers.is_none()) {
            if how != How::Now && old.retries_later() {
                // A check beside this one tried it just now.
                result.kind = OutcomeKind::Held;
                result.held_until = Some(old.due_at);
                return Ok(result);
            }
        }
        // A release found for a title while a request's hold waits for the
        // same thing is the request's: its profile, folder, tags and client.
        let own = want;
        let request = match &old {
            Some(old) if own.title.request.is_none() => self.request_want(old).await?,
            _ => None,
        };
        let want = match &request {
            Some((title, items)) => Want {
                title,
                items,
                pack: own.pack,
            },
            None => own,
        };

        let held = old.as_ref().map_or_else(Vec::new, |h| {
            h.releases
                .iter()
                .map(|r| (r.indexer_id.clone(), r.release.clone()))
                .collect()
        });
        let mut outcome = self
            .searcher()
            .judge(&want.input(), answers.unwrap_or_else(Answers::none), held)
            .await
            .map_err(search_error)?;
        apply_fit(&mut outcome, want.fit());
        result.releases = outcome.found.len();
        result.indexers_asked = outcome.asked;
        let accepted: Vec<&Found> = outcome.found.iter().filter(|f| f.accepted()).collect();
        if accepted.is_empty() {
            if let Some(old) = &old {
                store.delete(&old.id).await?;
            }
            if !outcome.found.is_empty() {
                result.kind = OutcomeKind::NothingAccepted;
                result.reasons = reasons(&outcome);
            }
            return Ok(result);
        }

        let now = Timestamp::now();
        let found_at = |f: &Found| {
            old.iter()
                .flat_map(|h| &h.releases)
                .find(|r| r.indexer_id == f.indexer_id && r.release.guid == f.item.guid)
                .map_or(now.0, |r| r.found_at)
        };
        let ranked: Vec<Candidate> = accepted.iter().map(|f| candidate(f, found_at(f))).collect();
        let by_hand = how == How::ByHand || old.as_ref().is_some_and(|h| h.by_hand);
        let decided = match how {
            How::Now => Verdict::Take((0..ranked.len()).collect()),
            _ => verdict(
                &outcome.delay,
                outcome.minimum_age_minutes,
                if by_hand {
                    Patience::ByHand
                } else {
                    Patience::Automatic
                },
                &ranked,
                now.0,
            ),
        };
        // A release that waits, or waited, must not come beside a download that
        // was started meanwhile. Without a wait the callers have left out what
        // is downloading, and the grabber knows a release that is on its way.
        let waits = was_held || matches!(decided, Verdict::Wait { .. });
        if how == How::Automatic && waits && self.downloading(want.title, want.items).await? {
            if let Some(old) = &old {
                store.delete(&old.id).await?;
            }
            result.kind = OutcomeKind::NothingAccepted;
            result.reasons = vec![Reason {
                code: ALREADY_DOWNLOADING.into(),
                text: "A download for it is already open.".into(),
                count: accepted.len(),
            }];
            return Ok(result);
        }

        let target = want.target();
        let hold = |due_at: Timestamp, reason: HoldReason| Hold {
            id: old
                .as_ref()
                .map_or_else(moss_catalog::new_id, |h| h.id.clone()),
            key: key.clone(),
            kind: want.title.kind,
            title_id: want.title.id.clone(),
            season: want.pack,
            item_ids: want.ids(),
            request_id: want.title.request.as_ref().map(|r| r.request_id.clone()),
            scope: want.title.request.as_ref().map(|request| RequestScope {
                kind: want.title.kind,
                title_id: want.title.id.clone(),
                profile_id: want.title.profile_id.clone(),
                anime: Some(want.title.anime),
                // The items say what is wanted.
                season: None,
                episodes: Vec::new(),
                target: request.clone(),
            }),
            by_hand,
            monitored: want.items.iter().all(|i| i.monitored)
                && old.as_ref().is_none_or(|h| h.monitored),
            target: target.clone(),
            releases: keep(&ranked, MAX_RELEASES)
                .into_iter()
                .map(|n| held_release(accepted[n], ranked[n].found))
                .collect(),
            due_at,
            reason,
            attempts: old.as_ref().map_or(0, |h| h.attempts),
            message: None,
            created_at: old.as_ref().map_or(now, |h| h.created_at),
            updated_at: now,
        };
        let take = match decided {
            Verdict::Wait { until, why } => {
                let until = Timestamp(until);
                let reason = match why {
                    Why::Delay => HoldReason::Delay,
                    Why::MinimumAge => HoldReason::MinimumAge,
                };
                store.save(&hold(until, reason), old.as_ref()).await?;
                result.kind = OutcomeKind::Held;
                result.held_until = Some(until);
                return Ok(result);
            }
            Verdict::Take(take) => take,
        };
        let best = take.iter().map(|&n| accepted[n]);
        match grab_best(self.grabber(), best, &target, how == How::Now).await {
            Ok(record) => {
                if let Some(old) = &old {
                    store.delete(&old.id).await?;
                }
                if record.is_some() {
                    result.kind = OutcomeKind::Grabbed;
                }
                result.grab = record;
            }
            Err((e @ GrabError::RequestClosed, protocol)) => {
                let waiting = hold(now, HoldReason::Delay);
                if let Some(old) = &old {
                    store.delete(&old.id).await?;
                }
                if own.title.request.is_some() {
                    return Err(Error::Grab(e, protocol));
                }
                // This search was not the request's, so its title still wants
                // the release: the next check judges it for the title alone.
                let waiting = Hold {
                    id: moss_catalog::new_id(),
                    request_id: None,
                    scope: None,
                    target: own.target(),
                    ..waiting
                };
                store.save(&waiting, None).await?;
                result.kind = OutcomeKind::Held;
                result.held_until = Some(now);
            }
            Err((e, protocol)) => {
                result.kind = OutcomeKind::GrabFailed;
                let known = matches!(e, GrabError::AlreadyGrabbed { .. });
                // A hold tries again; so do releases that were not due yet.
                let again = old.is_some() || take.len() < accepted.len();
                let attempts = old.as_ref().map_or(0, |h| h.attempts) as usize;
                match RETRY_BACKOFF.get(attempts) {
                    // A person asked, and is told: the hold stays as it was.
                    _ if how == How::Now => {}
                    Some(step) if again && !known => {
                        let due = now.add(Duration::from_std(*step));
                        let retry = Hold {
                            attempts: attempts as u32 + 1,
                            message: Some(e.to_string()),
                            ..hold(due, HoldReason::Retry)
                        };
                        store.save(&retry, old.as_ref()).await?;
                    }
                    _ => {
                        if let Some(old) = &old {
                            store.delete(&old.id).await?;
                        }
                    }
                }
                result.grab_error = Some((e, protocol));
            }
        }
        Ok(result)
    }

    /// Whether an open download is for one of `items`: one for another episode
    /// of the title does not count. A request counts only
    /// downloads that are not over, as its own search does.
    async fn downloading(&self, title: &Title, items: &[Item]) -> Result<bool, Error> {
        if title.request.is_some() {
            let covered = self.covered(title, items).await?;
            return Ok(items.iter().any(|i| covered.contains(&i.id)));
        }
        let open = InFlight::load(self.db()).await?;
        Ok(items.iter().any(|i| open.holds(title, i)))
    }

    /// The quality profile of request `id` now, while it still waits for
    /// downloads; `None` when it is over.
    async fn request_profile(&self, id: &str) -> Result<Option<String>, Error> {
        use super::requests::state;
        let row = self
            .db()
            .query("SELECT profile_id FROM requests WHERE id = ? AND state IN (?, ?)")
            .bind(id)
            .bind(state::WANTED)
            .bind(state::GRABBED)
            .fetch_optional(self.db())
            .await?;
        Ok(row.map(|r| r.get("profile_id")).transpose()?)
    }

    /// The items `ids` of `title`, in episode order; those that are gone are
    /// left out.
    async fn items_of(&self, title: &Title, ids: &[String]) -> Result<Vec<Item>, Error> {
        match title.kind {
            TitleKind::Movie => Ok(vec![self.movie_item(title).await?]),
            TitleKind::Series => Ok(self
                .episode_items(title, None)
                .await?
                .into_iter()
                .filter(|i| ids.contains(&i.id))
                .collect()),
        }
    }

    /// The title and items of `hold` as its request wants them; `None` when no
    /// open request holds it.
    async fn request_want(&self, hold: &Hold) -> Result<Option<(Title, Vec<Item>)>, Error> {
        let Some(scope) = &hold.scope else {
            return Ok(None);
        };
        let Some(profile_id) = self.request_profile(&scope.target.request_id).await? else {
            return Ok(None);
        };
        // The profile may have been replaced since the release was found.
        let scope = RequestScope {
            profile_id,
            ..scope.clone()
        };
        let title = self.scoped_title(&scope).await?;
        let items = self.items_of(&title, &hold.item_ids).await?;
        Ok((!items.is_empty()).then_some((title, items)))
    }

    /// The title and items of a `hold` no request made.
    async fn plain_want(&self, hold: &Hold) -> Result<(Title, Vec<Item>), Error> {
        let title = self.title(hold.kind, &hold.title_id).await?;
        let items = self.items_of(&title, &hold.item_ids).await?;
        Ok((title, items))
    }

    /// Looks at `hold`: downloads a release when one may be, and lets go when
    /// nothing wants it any more. `now`: a person asked to download it.
    pub(super) async fn settle(&self, hold: &Hold, now: bool) -> Result<Settled, Error> {
        if !now && hold.retries_later() {
            return Ok(Settled::Waiting);
        }
        let store = HoldStore::new(self.db().clone());
        let Some((title, items, pack)) = self.still_wanted(hold, now).await? else {
            store.delete(&hold.id).await?;
            return Ok(Settled::Dropped);
        };
        let want = Want {
            title: &title,
            items: &items,
            pack,
        };
        let how = if now { How::Now } else { How::Automatic };
        let outcome = match self.take(want, Source::Held, how).await {
            Err(Error::Grab(GrabError::RequestClosed, _)) => return Ok(Settled::Dropped),
            outcome => outcome?,
        };
        Ok(match (outcome.grab, outcome.grab_error) {
            (Some(grab), _) => Settled::Grabbed(Box::new(grab)),
            (None, Some((e, protocol))) => Settled::Failed(e, protocol),
            (None, None) if outcome.kind == OutcomeKind::Held => Settled::Waiting,
            (None, None) => Settled::Dropped,
        })
    }

    /// What `hold` is for as it is now, or `None` when nothing wants it. A
    /// season pack stays wanted while enough of its episodes are; the others
    /// need every item. `any`: whatever is there, wanted or not.
    async fn still_wanted(
        &self,
        hold: &Hold,
        any: bool,
    ) -> Result<Option<(Title, Vec<Item>, Option<u32>)>, Error> {
        let loaded = match &hold.scope {
            Some(_) => self.request_want(hold).await,
            None => self.plain_want(hold).await.map(Some),
        };
        let (title, mut items) = match loaded {
            Ok(Some(found)) => found,
            Ok(None) | Err(Error::NotFound | Error::NoProfile) => return Ok(None),
            Err(e) => return Err(e),
        };
        if !any {
            let of_request = title.request.is_some();
            let covered = if of_request {
                self.covered(&title, &items).await?
            } else {
                Default::default()
            };
            let open = InFlight::load(self.db()).await?;
            items.retain(|i| {
                if covered.contains(&i.id) || (!of_request && open.holds(&title, i)) {
                    return false;
                }
                let monitored = of_request || !hold.monitored || i.monitored;
                // After a search by hand only the upgrade rules stand between
                // a file and a better release. What was out when the release
                // was found still is.
                let missing = Item {
                    monitored: true,
                    aired: true,
                    ..i.clone()
                };
                monitored && ((hold.by_hand && !of_request) || missing.wanted(&title.profile))
            });
        }
        let needed = match hold.season {
            Some(_) => hold.item_ids.len().min(SEASON_PACK_MIN),
            None => hold.item_ids.len(),
        };
        Ok((!items.is_empty() && items.len() >= needed).then_some((title, items, hold.season)))
    }
}

// --- the job and the routes --------------------------------------------------

/// What one look at every hold did: the result of a [`HELD`] job.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Checked {
    /// Holds that still wait.
    pub waiting: usize,
    /// Releases sent to a client.
    pub grabbed: usize,
    /// Downloads that did not start.
    pub failed: usize,
    /// Holds let go.
    pub dropped: usize,
}

/// Why a held release was not downloaded or removed by hand.
#[derive(Debug, thiserror::Error)]
pub enum HoldError {
    /// No hold has the id.
    #[error("held releases: not found")]
    NotFound,
    /// Nothing held may be downloaded any more; the hold is gone.
    #[error("held releases: no held release can be downloaded any more")]
    Gone,
    /// The download did not start, and the protocol of that release.
    #[error("{0}")]
    Grab(GrabError, Protocol),
    /// A store failed.
    #[error("held releases: {0}")]
    Store(String),
}

impl From<db::Error> for HoldError {
    fn from(e: db::Error) -> HoldError {
        HoldError::Store(e.to_string())
    }
}

/// Looks after the holds, and tells the requests what came of theirs.
#[derive(Clone)]
pub struct Holds {
    search: Arc<TitleSearch>,
    requests: Arc<Requests>,
}

impl Holds {
    /// The holds of `search`'s database; `requests` follow theirs.
    pub fn new(search: Arc<TitleSearch>, requests: Arc<Requests>) -> Holds {
        Holds { search, requests }
    }

    fn store(&self) -> HoldStore {
        HoldStore::new(self.search.db().clone())
    }

    /// Every hold, as [`HoldStore::list`] orders them.
    pub async fn list(&self) -> Result<Vec<Hold>, db::Error> {
        self.store().list().await
    }

    /// Looks at every hold once, until `stop` is cancelled.
    pub async fn check(&self, stop: &CancellationToken) -> Result<Checked, db::Error> {
        let mut out = Checked::default();
        for hold in self.store().list().await? {
            if stop.is_cancelled() {
                break;
            }
            match self.search.settle(&hold, false).await {
                Ok(settled) => {
                    match &settled {
                        Settled::Waiting => out.waiting += 1,
                        Settled::Grabbed(_) => out.grabbed += 1,
                        Settled::Failed(..) => out.failed += 1,
                        Settled::Dropped => out.dropped += 1,
                    }
                    self.tell(&hold, &settled).await;
                }
                Err(e) => {
                    out.waiting += 1;
                    tracing::warn!(hold = %hold.id, error = %e, "held releases: cannot check one");
                }
            }
        }
        Ok(out)
    }

    /// Tells the request of `hold` what came of it.
    async fn tell(&self, hold: &Hold, settled: &Settled) {
        let Some(request) = &hold.request_id else {
            return;
        };
        let note = match settled {
            Settled::Waiting => return,
            Settled::Grabbed(_) => None,
            Settled::Failed(e, _) => Some(e.to_string()),
            Settled::Dropped => Some("the waiting release can no longer be downloaded".into()),
        };
        self.requests.hold_settled(request, note).await;
    }

    async fn get(&self, id: &str) -> Result<Hold, HoldError> {
        self.store().get(id).await?.ok_or(HoldError::NotFound)
    }

    /// Downloads the best release of hold `id` now, whatever it waits for. The
    /// hold stays as it was when the download does not start.
    pub async fn grab_now(&self, id: &str) -> Result<GrabRecord, HoldError> {
        let hold = self.get(id).await?;
        let settled = self
            .search
            .settle(&hold, true)
            .await
            .map_err(|e| HoldError::Store(e.to_string()))?;
        match settled {
            Settled::Failed(e, protocol) => Err(HoldError::Grab(e, protocol)),
            settled => {
                self.tell(&hold, &settled).await;
                match settled {
                    Settled::Grabbed(grab) => Ok(*grab),
                    _ => Err(HoldError::Gone),
                }
            }
        }
    }

    /// Lets go of hold `id`. With `block`, its best release goes on the
    /// blocklist instead, and the hold goes on with the next one, if any.
    pub async fn remove(&self, id: &str, block: bool) -> Result<(), HoldError> {
        let hold = self.get(id).await?;
        let best = hold.releases.first().filter(|_| block);
        let Some(best) = best else {
            self.store().delete(id).await?;
            if let Some(request) = &hold.request_id {
                let note = "an administrator removed the waiting release";
                self.requests.hold_settled(request, Some(note.into())).await;
            }
            return Ok(());
        };
        Blocklist::new(self.search.db().clone())
            .add(
                &best.release.title,
                best.release.info_hash.as_deref(),
                protocol_of(&best.protocol),
                Some(&best.indexer_id),
                best.release.info_url.as_deref(),
                None,
                "removed by an administrator",
                Timestamp::now(),
            )
            .await?;
        let settled = self
            .search
            .settle(&hold, false)
            .await
            .map_err(|e| HoldError::Store(e.to_string()))?;
        self.tell(&hold, &settled).await;
        Ok(())
    }

    /// Registers the [`HELD`] kind. Call it before the scheduler runs.
    pub fn register(&self, scheduler: &Scheduler) -> tasks::Result<()> {
        let holds = self.clone();
        let store = self.store();
        scheduler.register(
            Kind::new(HELD.task, move |_, rt| {
                let holds = holds.clone();
                Box::pin(async move {
                    let done = holds
                        .check(&rt.cancel_token())
                        .await
                        .map_err(|e| TaskFailure::plain(format!("held releases: {e}")))?;
                    rt.set_result(|_| tasks::to_raw(&done)).await;
                    if done.grabbed + done.failed + done.dropped > 0 {
                        rt.log(
                            Level::Info,
                            "checked the held releases",
                            vec![
                                ("grabbed", done.grabbed.into()),
                                ("failed", done.failed.into()),
                                ("dropped", done.dropped.into()),
                                ("waiting", done.waiting.into()),
                            ],
                        );
                    }
                    Ok(())
                })
            })
            .upkeep()
            .with_work_check(move |_| {
                let store = store.clone();
                Box::pin(async move { store.any().await.map_err(|e| e.to_string()) })
            }),
        )
    }

    /// Starts the [`HELD`] job at once, then every [`CHECK_EVERY`], and after
    /// a change of the limits or the delay profile, on `background` until it
    /// is cancelled.
    pub fn start(
        &self,
        scheduler: Arc<Scheduler>,
        schedules: Arc<moss_jobs::schedules::Registry>,
        background: &moss_platform::background::Background,
    ) -> tokio::task::JoinHandle<()> {
        schedules.register(
            HELD.job,
            "Held Release Check",
            &moss_platform::schedule::Schedule::Every(Duration::from_std(CHECK_EVERY)),
            true,
        );
        let timer = Timer::new(HELD.job, When::Every(CHECK_EVERY))
            .first(First::Now)
            .wake(self.search.searcher().live_rules().changed());
        HELD.every(timer, scheduler, schedules, background)
    }
}
