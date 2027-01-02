//! The Discover page of a user: a row for each of their tastes, made from what
//! they watched, and a row of what is popular on each streaming service.
//!
//! A page is made by a task of the scheduler, from the watch history, the libraries the
//! user sees and TMDB's lists, and stored as `titles_metadata` ids. A request
//! answers the stored page and turns its ids into hits, so what a library holds
//! and what the user may see are always current. A page that is old, or older
//! than the last thing the user played, is made again: [`timer`] looks at the
//! pages of all users, so that one is there before its user opens it. A request
//! that finds none (a user of the last hour) or an old one has it made too.
//!
//! Not `moss-discovery`, which finds servers on the network.

mod build;
mod http;
mod lists;
mod order;
mod similar;
mod studio;
mod taste;
mod topic;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use moss_jobs::tasks::{self, JobSpec, Kind, NewTask, Priority, Scheduler, Task, TaskFailure};
use moss_jobs::timer::{First, Timer, When};
use moss_metadata::tmdb::{self, Showcase};
use moss_platform::db::Db;
use moss_platform::identity;
use moss_platform::timestamp::{Duration, Timestamp, DAY, HOUR, MINUTE};
use serde::{Deserialize, Serialize};
use tokio::sync::OnceCell;

use self::topic::Topic;
use super::online::OnlineStore;
use super::{Result, Scope};

pub(crate) use http::discover;
pub(crate) use similar::similar;

/// The scheduler job that makes a page; its key is the user id, and the topic of
/// a page that has one.
pub const JOB: &str = "discover";
/// The one task of that job, with the same key.
pub const KIND: &str = "discover.page";

/// A page this old is made again.
const MAX_AGE: Duration = Duration(24 * HOUR.0);
/// A page is made again after the user plays something, but not more often.
const AFTER_PLAY: Duration = Duration(30 * MINUTE.0);
/// A page that misses some of TMDB's lists is tried again after this, and so is
/// one that could not be made at all.
const RETRY: Duration = Duration(5 * MINUTE.0);
/// How often the pages of all users are looked at.
const LOOK_EVERY: Duration = HOUR;
/// A page that takes longer than this has failed.
const TIMEOUT: Duration = Duration(10 * MINUTE.0);
/// A list nothing has asked for in this time is deleted.
const LIST_KEPT: Duration = Duration(30 * DAY.0);

/// When [`crate::Handler::make_old_pages`] runs: soon after the start of the
/// server, then every hour. The Schedules page does not list it: each page it
/// has made is a job of its own.
pub fn timer() -> Timer {
    Timer::new("", When::Every(LOOK_EVERY.std()))
        .named("discover.pages")
        .first(First::After(MINUTE.std()))
}

/// Why a row is on the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RowKind {
    /// The user watches titles like it.
    Taste,
    /// It is popular on a streaming service.
    Service,
    /// It is a genre of the page's topic.
    Genre,
    /// It is a part of the one genre the page is of.
    Group,
    /// One studio made it, of the genre the page is of.
    Studio,
}

/// One row of a stored page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Row {
    id: String,
    kind: RowKind,
    title: String,
    /// The page that has more of it.
    topic: Option<Topic>,
    /// The watched titles behind a taste, those that count most first.
    because: Vec<Reason>,
    /// `titles_metadata` ids: mostly well rated ones first (`order.rs`), except
    /// in a row of a service, where the most popular are.
    titles: Vec<String>,
}

/// How close a title is to what the user watches, by the taste it fits best.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Match {
    percent: i64,
    /// The watched titles that lead to it, those that count most first.
    because: Vec<Reason>,
}

/// A watched title that a row or a match names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Reason {
    title: String,
    /// The libraries that have it: a user who sees none of them any more is not
    /// shown its name.
    libraries: Vec<String>,
}

impl Reason {
    /// The names of `reasons` that `scope` may see.
    fn names(reasons: Vec<Reason>, scope: &Scope) -> Vec<String> {
        let seen = |id: &String| scope.all || scope.libraries.contains(id);
        let seen = reasons.into_iter().filter(|r| r.libraries.iter().any(seen));
        seen.map(|reason| reason.title).collect()
    }
}

/// A page as `discover_pages` stores it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Page {
    /// [`PAGE_VERSION`] when it was made. The first pages had none.
    #[serde(default)]
    version: u32,
    rows: Vec<Row>,
    /// By `titles_metadata` id. A title that fits no taste has none.
    matches: BTreeMap<String, Match>,
    /// What the tiles show, by `titles_metadata` id. A title without a TMDB id
    /// has none.
    showcases: BTreeMap<String, Showcase>,
    /// Whether it may hold titles that no library has.
    beyond_libraries: bool,
    /// Whether every list it needed was there.
    complete: bool,
}

/// Goes up when a stored page must be made again, such as when the rows get
/// other titles.
const PAGE_VERSION: u32 = 4;

/// Who a page is for.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Reader {
    user_id: String,
    /// What the page is of. None: of everything.
    #[serde(default)]
    topic: Option<Topic>,
    /// The libraries they see.
    scope: Scope,
    /// Whether they may see titles that no library holds.
    beyond_libraries: bool,
}

impl Reader {
    /// The topic as the database has it.
    fn topic_id(&self) -> String {
        self.topic.as_ref().map_or_else(String::new, Topic::id)
    }

    /// The key of the job that makes the page.
    fn key(&self) -> String {
        match &self.topic {
            None => self.user_id.clone(),
            Some(topic) => format!("{}/{}", self.user_id, topic.id()),
        }
    }
}

/// How making a user's page goes, when it is not done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Running,
    Failed,
}

/// Makes and stores the Discover pages.
pub struct Discover {
    db: Db,
    store: Arc<dyn OnlineStore>,
    tmdb: Arc<tmdb::Client>,
    scheduler: Arc<Scheduler>,
    /// When making a page last failed, by [`Reader::key`].
    failed: Mutex<HashMap<String, Timestamp>>,
    /// TMDB's genre ids by name, when the metadata is not in English.
    genre_ids: OnceCell<HashMap<String, i64>>,
}

impl std::fmt::Debug for Discover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("search::Discover").finish_non_exhaustive()
    }
}

impl Discover {
    /// Pages over `db`, stored titles in `store`, lists from `tmdb`, made by
    /// tasks of `scheduler` (see [`Discover::register`]).
    pub fn new(
        db: Db,
        store: Arc<dyn OnlineStore>,
        tmdb: Arc<tmdb::Client>,
        scheduler: Arc<Scheduler>,
    ) -> Discover {
        Discover {
            db,
            store,
            tmdb,
            scheduler,
            failed: Mutex::new(HashMap::new()),
            genre_ids: OnceCell::new(),
        }
    }

    fn failed(&self) -> std::sync::MutexGuard<'_, HashMap<String, Timestamp>> {
        self.failed.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The users who can sign in.
    async fn users(&self) -> Result<Vec<identity::User>> {
        let rows = self
            .db
            .query(
                "SELECT id, username, display_name, is_admin FROM users \
                 WHERE disabled = ? ORDER BY username",
            )
            .bind(false)
            .fetch_all(&self.db)
            .await?;
        rows.iter()
            .map(|row| {
                Ok(identity::User {
                    id: row.get("id")?,
                    username: row.get("username")?,
                    display_name: row.get("display_name")?,
                    is_admin: row.get("is_admin")?,
                })
            })
            .collect()
    }

    /// The stored page of a reader, and when it was made.
    async fn stored(&self, reader: &Reader) -> Result<Option<(Page, Timestamp)>> {
        let row = self
            .db
            .query("SELECT built_at, page FROM discover_pages WHERE user_id = ? AND topic = ?")
            .bind(reader.user_id.as_str())
            .bind(reader.topic_id())
            .fetch_optional(&self.db)
            .await?;
        let Some(row) = row else { return Ok(None) };
        let (at, page): (i64, String) = (row.get("built_at")?, row.get("page")?);
        // A page of another version of kownip is made again.
        Ok(serde_json::from_str::<Page>(&page)
            .ok()
            .filter(|page| page.version == PAGE_VERSION)
            .map(|page| (page, Timestamp(at))))
    }

    async fn save(&self, reader: &Reader, page: &Page, now: Timestamp) -> Result<()> {
        let text = serde_json::to_string(page).map_err(|e| super::context("store a page", e))?;
        self.db
            .query(
                "INSERT INTO discover_pages (user_id, topic, built_at, page) VALUES (?, ?, ?, ?) \
                 ON CONFLICT (user_id, topic) DO UPDATE SET \
                 built_at = excluded.built_at, page = excluded.page",
            )
            .bind(reader.user_id.as_str())
            .bind(reader.topic_id())
            .bind(now.0)
            .bind(text)
            .execute(&self.db)
            .await?;
        Ok(())
    }

    /// Whether the page made at `at` should be made again.
    async fn is_old(&self, reader: &Reader, page: &Page, at: Timestamp) -> Result<bool> {
        let now = Timestamp::now();
        let older_than = |age: Duration| at <= now.sub(age);
        if page.beyond_libraries != reader.beyond_libraries
            || older_than(MAX_AGE)
            || (!page.complete && older_than(RETRY))
        {
            return Ok(true);
        }
        // A topic has the same genres whatever the user plays next, so its page
        // waits for the day.
        if reader.topic.is_some() || !older_than(AFTER_PLAY) {
            return Ok(false);
        }
        let played = self
            .db
            .query(
                "SELECT 1 AS played FROM playback_history \
                 WHERE user_id = ? AND last_seen_at > ? LIMIT 1",
            )
            .bind(reader.user_id.as_str())
            .bind(at.0)
            .fetch_optional(&self.db)
            .await?;
        Ok(played.is_some())
    }

    /// Adds the [`KIND`] of task to the scheduler. Call it before that runs.
    /// It is upkeep, so a person never waits for a page behind a scan, and it
    /// has no lane: TMDB's limit on background work is what bounds it.
    pub fn register(self: &Arc<Self>) -> tasks::Result<()> {
        let discover = Arc::clone(self);
        self.scheduler.register(
            Kind {
                timeout: TIMEOUT,
                ..Kind::new(KIND, move |task, rt| {
                    let discover = Arc::clone(&discover);
                    Box::pin(async move { discover.run(task, rt).await })
                })
            }
            .upkeep(),
        )
    }

    /// Has the page of `reader` made, unless that is so already or failed a
    /// moment ago. Answers how it goes. `name` is the user's, for the jobs
    /// page; a user who `waits` has no page to look at meanwhile.
    async fn start(&self, reader: &Reader, name: &str, waits: bool) -> Result<Work> {
        let key = reader.key();
        let failed = self.failed().get(&key).copied();
        if failed.is_some_and(|at| at > Timestamp::now().sub(RETRY)) {
            return Ok(Work::Failed);
        }
        let failure = |e: tasks::Error| super::context("start a page", e);
        let active = self.scheduler.store().active_job(JOB, &key).await;
        if active.map_err(failure)?.is_some() {
            return Ok(Work::Running);
        }
        let payload =
            serde_json::to_value(reader).map_err(|e| super::context("start a page", e))?;
        // As a timed job: a page that is made leaves no line in the history
        // of jobs, and one that cannot be made does.
        self.scheduler
            .start_timed(
                &JobSpec {
                    kind: JOB.to_string(),
                    subject: Some(match &reader.topic {
                        None => name.to_string(),
                        Some(topic) => format!("{name}, {}", topic.name()),
                    }),
                    key: key.clone(),
                    priority: if waits {
                        Priority::Requested
                    } else {
                        Priority::Normal
                    },
                    created_by: String::new(),
                    params: None,
                },
                vec![NewTask {
                    payload: Some(payload),
                    ..NewTask::new(KIND, &key)
                }],
            )
            .await
            .map_err(failure)?;
        Ok(Work::Running)
    }

    /// Has the page of `reader` made when there is none or it is old.
    async fn refresh(&self, reader: &Reader, name: &str) -> Result<()> {
        let old = match self.stored(reader).await? {
            Some((page, at)) => self.is_old(reader, &page, at).await?,
            None => true,
        };
        if old {
            self.start(reader, name, false).await?;
        }
        Ok(())
    }

    async fn run(&self, task: Task, rt: tasks::Runtime) -> std::result::Result<(), TaskFailure> {
        let reader: Reader = task
            .payload
            .and_then(|payload| serde_json::from_value(payload).ok())
            .ok_or_else(|| TaskFailure::plain("discover: the task names no user"))?;
        let stop = rt.cancel_token();
        // The lists take the share of the TMDB limit that background work has,
        // so a search or a match never waits for a page.
        let made = moss_metadata::task_traffic(moss_metadata::with_cancel(
            stop.clone(),
            self.make(&reader),
        ));
        // One that is stopped (it took too long, or an admin cancelled it) is
        // as failed as another, or the next look at the page starts it again.
        let made = tokio::select! {
            _ = stop.cancelled() => Err(super::Error::Message("it was stopped".to_string())),
            made = made => made,
        };
        let mut failed = self.failed();
        match made {
            Ok(()) => {
                failed.remove(&reader.key());
                Ok(())
            }
            Err(e) => {
                failed.insert(reader.key(), Timestamp::now());
                Err(TaskFailure::plain(format!("cannot make the page: {e}")))
            }
        }
    }

    async fn make(&self, reader: &Reader) -> Result<()> {
        // From before the history is read: what is played meanwhile counts for
        // the next page.
        let now = Timestamp::now();
        let page = self.build(reader, now).await?;
        self.save(reader, &page, now).await?;
        self.drop_old_lists(now).await
    }
}
