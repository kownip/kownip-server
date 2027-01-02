//! A release search: one query sent to every enabled indexer at once, every
//! item judged by the decision engine, the accepted ones ranked.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures_util::future::join_all;
use thiserror::Error;

use super::delays::DelayStore;
use super::health::{cache_key, HitKind, PauseReason};
use super::live_rules::LiveRules;
use crate::clients::store::{Store as IndexerStore, StoredIndexer};
use crate::quality::{scoring, BuiltFormats, Error as QualityError, Store as QualityStore};
use moss_download::indexer::{self, Caps, FetchError, IndexerRelease, Query};
use moss_platform::timestamp::{Duration, Timestamp, MINUTE};
use moss_release::{
    decide, rank, Blocked, Context, Decided, Decision, DelayProfile, Held, Propers, Protocol,
    Protocols, Quality, Release, ReleaseLimits, SizeLimits, TermSet,
};

/// The code of the refusal this module adds to the engine's.
pub const NOT_ENOUGH_SEEDERS: &str = "not_enough_seeders";

/// What to search for, and how to judge it.
#[derive(Debug, Clone)]
pub struct SearchInput {
    /// The query sent to the indexers.
    pub query: Query,
    /// The quality profile that judges the releases.
    pub profile_id: String,
    /// The runtime of the film or of one episode, for the size limits.
    pub runtime_minutes: Option<f64>,
    /// How many episodes of each season aired, for the size limits of a
    /// pack. A season that is not in it is not known.
    pub season_episodes: BTreeMap<u32, u32>,
    /// The original language of the title, by its English name, when it is
    /// known ([`crate::quality::original_language`]).
    pub original_language: Option<String>,
    /// The title is anime (ranks batches first).
    pub anime: bool,
    /// An administrator started it: indexers enabled for interactive search
    /// are asked; otherwise those enabled for automatic search.
    pub interactive: bool,
    /// Releases that failed before, beyond the stored blocklist (which is
    /// always applied).
    pub blocklist: Vec<Blocked>,
    /// Ask every indexer even when it has cached results for the query (the
    /// fresh answer is cached).
    pub refresh: bool,
    /// The file the item has, when a grab must be an upgrade over it (the
    /// upgrade rules of `crates/release` refuse the rest). `None` for an item
    /// with no file, and for an administrator's search.
    pub held: Option<Held>,
    /// The tags of the title searched for: only indexers with no tags or a
    /// shared tag are asked (`super::tags::applies`; a title with no tags
    /// asks only untagged indexers). `None` for a search made for no title
    /// (`POST /admin/release-searches`), which asks every indexer.
    pub tags: Option<Vec<String>>,
}

/// One refusal, from the engine or from this module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The stable code.
    pub code: &'static str,
    /// What happened, in a sentence.
    pub text: String,
}

/// One release an indexer listed, with the verdict.
#[derive(Debug, Clone)]
pub struct Found {
    /// The indexer's id.
    pub indexer_id: String,
    /// The indexer's name.
    pub indexer_name: String,
    /// How it is fetched.
    pub protocol: Protocol,
    /// The item as the indexer listed it.
    pub item: IndexerRelease,
    /// The release as the engine saw it.
    pub release: Release,
    /// The engine's verdict.
    pub decision: Decision,
    /// Every refusal; empty when accepted.
    pub refusals: Vec<Refusal>,
    /// The place among the accepted releases, 1 first; `None` when refused.
    pub rank: Option<usize>,
    /// The custom formats the decision matched (`decision.matched`), by
    /// name, each with its score under the profile.
    pub custom_formats: Vec<MatchedFormat>,
    /// It has the best quality the profile allows.
    pub highest_quality: bool,
}

/// One custom format a release matches.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MatchedFormat {
    /// The format's name.
    pub name: String,
    /// Its score under the search's profile; 0 when the profile gives none.
    pub score: i32,
}

impl Found {
    /// Whether the release may be grabbed.
    pub fn accepted(&self) -> bool {
        self.refusals.is_empty()
    }
}

/// An indexer that could not be searched.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexerFailure {
    /// The indexer's id.
    pub indexer_id: String,
    /// The indexer's name.
    pub indexer_name: String,
    /// What went wrong.
    pub error: FetchError,
}

/// Why an indexer was not asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// It failed recently and the back-off runs (automatic searches only).
    Failing,
    /// It said its request limit is used up.
    IndexerLimit,
    /// Its `query_limit` for the window is used up.
    QueryLimit,
    /// Its stored API key does not open: it must be entered again.
    SecretUnreadable,
}

impl SkipReason {
    /// The API key.
    pub fn key(self) -> &'static str {
        match self {
            SkipReason::Failing => "failing",
            SkipReason::IndexerLimit => "indexer_limit",
            SkipReason::QueryLimit => "query_limit",
            SkipReason::SecretUnreadable => "secret_unreadable",
        }
    }

    /// What happened, in a sentence.
    pub fn text(self) -> &'static str {
        match self {
            SkipReason::Failing => "the indexer failed recently and is paused",
            SkipReason::IndexerLimit => "the indexer said its request limit is reached",
            SkipReason::QueryLimit => "the request limit set for the indexer is used up",
            SkipReason::SecretUnreadable => {
                "the indexer's stored API key could not be read; enter it again"
            }
        }
    }
}

/// An indexer that was not asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Skipped {
    /// The indexer's id.
    pub indexer_id: String,
    /// The indexer's name.
    pub indexer_name: String,
    /// Why.
    pub reason: SkipReason,
    /// When it may be asked again, if known.
    pub until: Option<Timestamp>,
}

/// An indexer whose results came from the cache.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedAnswer {
    /// The indexer's id.
    pub indexer_id: String,
    /// The indexer's name.
    pub indexer_name: String,
    /// When the indexer gave the results.
    pub fetched_at: Timestamp,
}

/// The result of a search.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// The accepted releases, best first, then the refused ones in indexer
    /// order.
    pub found: Vec<Found>,
    /// The indexers that failed.
    pub failures: Vec<IndexerFailure>,
    /// The indexers that were not asked.
    pub skipped: Vec<Skipped>,
    /// The indexers whose results came from the cache.
    pub cached: Vec<CachedAnswer>,
    /// How many indexers were enabled for the search (asked, cached or
    /// skipped).
    pub asked: usize,
    /// The delay profile of the title: how long an accepted release waits.
    pub delay: DelayProfile,
    /// How old a Usenet post must be, in minutes. An interactive search
    /// refuses a newer one; any other search holds it until it is old enough
    /// (`super::holds`), so it is not lost.
    pub minimum_age_minutes: u32,
}

/// A search that could not run.
#[derive(Debug, Error)]
pub enum Error {
    /// No profile has the id.
    #[error("search: no such quality profile")]
    ProfileNotFound,
    /// A store failed.
    #[error("search: {0}")]
    Store(String),
}

/// Runs searches.
#[derive(Clone)]
pub struct Searcher {
    indexers: IndexerStore,
    quality: QualityStore,
    blocklist: super::blocklist::Blocklist,
    health: super::health::Health,
    delays: DelayStore,
    live: LiveRules,
    http: indexer::Outbound,
}

/// The releases read for a search, before they are judged.
pub(super) struct Answers(Vec<Answer>);

impl Answers {
    /// No release: only the held ones are judged.
    pub(super) fn none() -> Answers {
        Answers(Vec::new())
    }

    /// Releases already read (the RSS sync's).
    pub(super) fn read(read: Vec<(StoredIndexer, Vec<IndexerRelease>)>) -> Answers {
        Answers(
            read.into_iter()
                .map(|(indexer, items)| Answer {
                    indexer,
                    reply: Reply::Fresh(Ok(items)),
                })
                .collect(),
        )
    }

    /// Whether `indexer_id` listed the item `guid`.
    fn lists(&self, indexer_id: &str, guid: &str) -> bool {
        self.0.iter().any(|a| {
            a.indexer.row.id == indexer_id
                && match &a.reply {
                    Reply::Fresh(Ok(items)) | Reply::Cached(items, _) => {
                        items.iter().any(|i| i.guid == guid)
                    }
                    _ => false,
                }
        })
    }
}

/// What came of one indexer.
enum Reply {
    /// It answered, or failed.
    Fresh(Result<Vec<IndexerRelease>, FetchError>),
    /// Its cached results were used.
    Cached(Vec<IndexerRelease>, Timestamp),
    /// It was not asked.
    Skipped(SkipReason, Option<Timestamp>),
}

struct Answer {
    indexer: StoredIndexer,
    reply: Reply,
}

impl Searcher {
    /// A searcher over the stores, fetching with `http`.
    pub fn new(indexers: IndexerStore, quality: QualityStore, http: indexer::Outbound) -> Searcher {
        Searcher {
            blocklist: super::blocklist::Blocklist::new(indexers.db()),
            health: super::health::Health::new(indexers.db()),
            delays: DelayStore::new(indexers.db()),
            live: LiveRules::default(),
            indexers,
            quality,
            http,
        }
    }

    /// Judges releases by the limits in `live` (none by default).
    pub fn with_rules(mut self, live: LiveRules) -> Searcher {
        self.live = live;
        self
    }

    /// The limits every release must pass.
    pub fn live_rules(&self) -> &LiveRules {
        &self.live
    }

    /// Asks one indexer, unless its cache answers or a pause or limit stops
    /// it. Caps are fetched and kept when missing. Every request is counted;
    /// a failure pauses the indexer and a good answer clears the pause.
    async fn ask(&self, indexer: StoredIndexer, input: &SearchInput, now: Timestamp) -> Answer {
        let reply = self
            .reply(
                &indexer,
                &input.query,
                input.refresh,
                input.interactive,
                now,
            )
            .await;
        Answer { indexer, reply }
    }

    async fn reply(
        &self,
        indexer: &StoredIndexer,
        query: &Query,
        refresh: bool,
        interactive: bool,
        now: Timestamp,
    ) -> Reply {
        let id = indexer.row.id.as_str();
        let settings = &indexer.row.settings;
        // The feed check reads the newest page only.
        let pages = match query {
            Query::Recent => 1,
            _ => u32::from(settings.search_pages.max(1)),
        };
        let key = cache_key(settings, query, pages);
        let max_age = Duration(i64::from(settings.cache_minutes) * MINUTE.0);
        if !refresh && settings.cache_minutes > 0 {
            if let Ok(Some((items, at))) = self.health.cached(id, &key, max_age, now).await {
                return Reply::Cached(items, at);
            }
        }
        // A store that cannot be read counts as a healthy indexer with no
        // hits: searching goes on.
        let status = self.health.status(id).await.unwrap_or_default();
        match status.paused(now) {
            Some((PauseReason::Limit, until)) => {
                return Reply::Skipped(SkipReason::IndexerLimit, Some(until))
            }
            // An administrator's search asks a failing indexer anyway.
            Some((PauseReason::Failing, until)) if !interactive => {
                return Reply::Skipped(SkipReason::Failing, Some(until))
            }
            _ => {}
        }
        let window = settings.limit_period.duration();
        let usage = match settings.query_limit {
            Some(_) => self
                .health
                .usage(id, HitKind::Query, window, now)
                .await
                .unwrap_or_default(),
            None => super::health::Usage::default(),
        };
        let mut left = usage.left(settings.query_limit);
        let limited = Reply::Skipped(SkipReason::QueryLimit, usage.frees_at);
        if left == Some(0) {
            return limited;
        }
        if indexer.row.secret_unreadable {
            return Reply::Skipped(SkipReason::SecretUnreadable, None);
        }
        let feed = settings.feed(&indexer.row.secret, indexer.base_local == Some(true));
        let caps: Caps = match &indexer.caps {
            Some(caps) => caps.clone(),
            None => {
                let fetched = indexer::fetch_caps(&self.http, &feed).await;
                let _ = self.health.record(id, HitKind::Query, 1, now).await;
                left = left.map(|l| l - 1);
                match fetched {
                    Ok(caps) => {
                        // A failed write only means the caps are fetched again.
                        let _ = self.indexers.set_caps(id, &caps).await;
                        caps
                    }
                    Err(e) => {
                        let _ = self.health.failed(id, &e, now).await;
                        return Reply::Fresh(Err(e));
                    }
                }
            }
        };
        let pages = left.map_or(pages, |l| pages.min(l));
        if pages == 0 {
            return limited;
        }
        let mut calls = 0;
        let result =
            indexer::fetch_results(&self.http, &feed, &caps, query, pages, &mut calls).await;
        let _ = self.health.record(id, HitKind::Query, calls, now).await;
        match &result {
            Ok(items) => {
                let _ = self.health.succeeded(id).await;
                if settings.cache_minutes > 0 {
                    let _ = self.health.store(id, &key, items, now).await;
                }
            }
            Err(e) => {
                let _ = self.health.failed(id, e, now).await;
            }
        }
        Reply::Fresh(result)
    }

    /// Reads one indexer's newest releases (`Query::Recent`, one page) for
    /// the RSS sync. The cache is not used; the back-off, the indexer's own
    /// limit and its `query_limit` are honoured as for an automatic search.
    pub async fn recent(&self, indexer: &StoredIndexer) -> Recent {
        match self
            .reply(indexer, &Query::Recent, true, false, Timestamp::now())
            .await
        {
            Reply::Fresh(Ok(items)) | Reply::Cached(items, _) => Recent::Items(items),
            Reply::Fresh(Err(error)) => Recent::Failed(error),
            Reply::Skipped(reason, until) => Recent::Skipped(reason, until),
        }
    }

    /// Loads what judging needs: the profile, the formats, the size limits
    /// and the blocklist.
    async fn rules(&self, input: &SearchInput) -> Result<Rules, Error> {
        let stored = match self.quality.get_profile(&input.profile_id).await {
            Ok(p) => p,
            Err(QualityError::NotFound) => return Err(Error::ProfileNotFound),
            Err(e) => return Err(Error::Store(e.to_string())),
        };
        let formats = self
            .quality
            .formats()
            .await
            .map_err(|e| Error::Store(e.to_string()))?;
        let overrides = self
            .quality
            .size_overrides()
            .await
            .map_err(|e| Error::Store(e.to_string()))?;
        let limits: Vec<(Quality, SizeLimits)> = Quality::all()
            .map(|q| {
                (
                    q,
                    overrides
                        .get(&q)
                        .copied()
                        .unwrap_or_else(|| q.default_limits()),
                )
            })
            .collect();
        let mut blocked = input.blocklist.clone();
        blocked.extend(
            self.blocklist
                .blocked()
                .await
                .map_err(|e| Error::Store(e.to_string()))?,
        );
        let delay = self
            .delays
            .for_tags(input.tags.as_deref().unwrap_or_default())
            .await
            .map_err(|e| Error::Store(e.to_string()))?;
        Ok(Rules {
            stored,
            formats,
            limits,
            blocked,
            delay,
            release_limits: self.live.limits(),
        })
    }

    /// Runs `input` against every enabled indexer the title's tags allow
    /// and judges what they list.
    pub async fn search(&self, input: &SearchInput) -> Result<Outcome, Error> {
        let answers = self.ask_all(input).await?;
        self.judge(input, answers, Vec::new()).await
    }

    /// Asks every enabled indexer the title's tags allow.
    pub(super) async fn ask_all(&self, input: &SearchInput) -> Result<Answers, Error> {
        let indexers: Vec<StoredIndexer> = self
            .allowed(input)
            .await?
            .into_iter()
            .filter(|i| {
                let s = &i.row.settings;
                if input.interactive {
                    s.enable_interactive_search
                } else {
                    s.enable_automatic_search
                }
            })
            .collect();
        let now = Timestamp::now();
        Ok(Answers(
            join_all(indexers.into_iter().map(|i| self.ask(i, input, now))).await,
        ))
    }

    /// The indexers the title's tags allow.
    async fn allowed(&self, input: &SearchInput) -> Result<Vec<StoredIndexer>, Error> {
        Ok(self
            .indexers
            .list_indexers()
            .await
            .map_err(|e| Error::Store(e.to_string()))?
            .into_iter()
            .filter(|i| {
                input
                    .tags
                    .as_ref()
                    .is_none_or(|t| super::tags::applies(t, &i.row.settings.tags))
            })
            .collect())
    }

    /// Judges the releases in `answers` for `input`, together with `held`:
    /// releases found earlier, each with its indexer's id. A held release
    /// whose indexer is gone, or no longer allowed by the title's tags, is
    /// left out; one that `answers` lists again counts once.
    pub(super) async fn judge(
        &self,
        input: &SearchInput,
        answers: Answers,
        held: Vec<(String, IndexerRelease)>,
    ) -> Result<Outcome, Error> {
        let rules = self.rules(input).await?;
        let asked = answers.0.len();
        let mut all = answers;
        if !held.is_empty() {
            let mut earlier: Vec<(String, Vec<IndexerRelease>)> = Vec::new();
            for (indexer, item) in held {
                if all.lists(&indexer, &item.guid) {
                    continue;
                }
                match earlier.iter_mut().find(|(id, _)| *id == indexer) {
                    Some((_, items)) => items.push(item),
                    None => earlier.push((indexer, vec![item])),
                }
            }
            for indexer in self.allowed(input).await? {
                if let Some(n) = earlier.iter().position(|(id, _)| *id == indexer.row.id) {
                    all.0.push(Answer {
                        reply: Reply::Fresh(Ok(earlier.swap_remove(n).1)),
                        indexer,
                    });
                }
            }
        }
        let input = input.clone();
        let mut outcome = scoring(move || judge(&rules, &input, all.0, Timestamp::now())).await;
        outcome.asked = asked;
        Ok(outcome)
    }
}

/// What came of reading one indexer's newest releases.
#[derive(Debug)]
pub enum Recent {
    /// The items it listed.
    Items(Vec<IndexerRelease>),
    /// It failed (and is now in back-off).
    Failed(FetchError),
    /// It was not asked.
    Skipped(SkipReason, Option<Timestamp>),
}

/// What judging needs, loaded once per search.
struct Rules {
    stored: crate::quality::StoredProfile,
    formats: Arc<BuiltFormats>,
    limits: Vec<(Quality, SizeLimits)>,
    blocked: Vec<Blocked>,
    delay: DelayProfile,
    release_limits: ReleaseLimits,
}

/// How many episodes a pack of `seasons` holds; `None` when one is not known.
fn pack_episodes(seasons: &[u32], aired: &BTreeMap<u32, u32>) -> Option<u32> {
    if seasons.is_empty() {
        return None;
    }
    seasons.iter().map(|s| aired.get(s).copied()).sum()
}

/// Judges every answer and ranks the accepted releases.
fn judge(rules: &Rules, input: &SearchInput, answers: Vec<Answer>, now: Timestamp) -> Outcome {
    let Rules {
        stored,
        formats,
        limits,
        blocked,
        delay,
        release_limits,
    } = rules;
    // Only a search a person looks at refuses a post that is too new; any
    // other holds it (`Outcome::minimum_age_minutes`).
    let release_limits = ReleaseLimits {
        minimum_age_minutes: if input.interactive {
            release_limits.minimum_age_minutes
        } else {
            0
        },
        ..*release_limits
    };
    let highest = stored.profile.items.iter().rposition(|i| i.allowed);
    let format_set = formats
        .compiled
        .for_title(input.original_language.as_deref());
    let terms = TermSet::default();
    let ctx = Context {
        profile: &stored.profile,
        formats: &format_set,
        terms: &terms,
        limits,
        release_limits,
        protocols: Protocols {
            usenet: delay.enable_usenet,
            torrent: delay.enable_torrent,
        },
        runtime_minutes: input.runtime_minutes,
        blocklist: blocked,
        held: input.held,
        propers: Propers::default(),
        preferred_protocol: delay.preferred_protocol,
        prefer_indexer_flags: false,
        anime: input.anime,
    };

    let mut outcome = Outcome {
        asked: answers.len(),
        delay: *delay,
        minimum_age_minutes: rules.release_limits.minimum_age_minutes,
        ..Outcome::default()
    };
    for answer in answers {
        let settings = &answer.indexer.row.settings;
        let items = match answer.reply {
            Reply::Fresh(Ok(items)) => items,
            Reply::Cached(items, fetched_at) => {
                outcome.cached.push(CachedAnswer {
                    indexer_id: answer.indexer.row.id.clone(),
                    indexer_name: settings.name.clone(),
                    fetched_at,
                });
                items
            }
            Reply::Fresh(Err(error)) => {
                outcome.failures.push(IndexerFailure {
                    indexer_id: answer.indexer.row.id.clone(),
                    indexer_name: settings.name.clone(),
                    error,
                });
                continue;
            }
            Reply::Skipped(reason, until) => {
                outcome.skipped.push(Skipped {
                    indexer_id: answer.indexer.row.id.clone(),
                    indexer_name: settings.name.clone(),
                    reason,
                    until,
                });
                continue;
            }
        };
        let protocol = settings.indexer_kind().protocol();
        for item in items {
            let mut release = item.to_release(protocol, settings.priority, now);
            release.multi_languages = settings.multi_languages.clone();
            if release.episode_count.is_none() {
                release.episode_count =
                    pack_episodes(&release.parsed.episodes.seasons, &input.season_episodes);
            }
            let decision = decide(&ctx, &release);
            let mut refusals: Vec<Refusal> = decision
                .rejections
                .iter()
                .map(|r| Refusal {
                    code: r.code.code(),
                    text: r.text.clone(),
                })
                .collect();
            if protocol == Protocol::Torrent {
                if let Some(seeders) = release.seeders {
                    if seeders < settings.minimum_seeders {
                        refusals.push(Refusal {
                            code: NOT_ENOUGH_SEEDERS,
                            text: format!(
                                "{seeders} seeders, the indexer asks for at least {}",
                                settings.minimum_seeders
                            ),
                        });
                    }
                }
            }
            let custom_formats = decision
                .matched
                .iter()
                .filter_map(|id| {
                    Some(MatchedFormat {
                        name: formats.name_of(id)?.to_string(),
                        score: stored.profile.format_score(&[id.as_str()]),
                    })
                })
                .collect();
            let highest_quality =
                highest.is_some() && stored.profile.rank(decision.quality) == highest;
            outcome.found.push(Found {
                indexer_id: answer.indexer.row.id.clone(),
                indexer_name: settings.name.clone(),
                protocol,
                item,
                release,
                decision,
                refusals,
                rank: None,
                custom_formats,
                highest_quality,
            });
        }
    }

    // Rank the accepted ones; the engine ranks only what it accepted, so
    // releases this module refused are left out first.
    let accepted: Vec<usize> = (0..outcome.found.len())
        .filter(|&n| outcome.found[n].accepted())
        .collect();
    let decided: Vec<Decided> = accepted
        .iter()
        .map(|&n| Decided {
            release: &outcome.found[n].release,
            decision: &outcome.found[n].decision,
        })
        .collect();
    let order: Vec<usize> = rank(&ctx, &decided)
        .into_iter()
        .map(|k| accepted[k])
        .collect();
    for (place, &n) in order.iter().enumerate() {
        outcome.found[n].rank = Some(place + 1);
    }
    outcome.found.sort_by_key(|f| f.rank.unwrap_or(usize::MAX));
    outcome
}
