//! What changed in the database, announced after the commit.
//!
//! A write records a [`Change`] (a kind, an id and who may hear of it) on its
//! transaction ([`crate::db::Tx::announce`]); the commit publishes
//! every change of the transaction as one batch on the [`Bus`]. A rolled back
//! or dropped transaction publishes nothing, so a listener only ever hears of
//! committed rows. A single statement outside a transaction publishes with
//! [`crate::db::Db::announce`] after it succeeded.
//!
//! A change carries ids only, never the row: a listener reads what it needs.
//! The client event stream (`GET /api/v1/events`) is one listener; it decides
//! per recipient what each one may hear ([`Audience::reaches`]).

use std::sync::Arc;

use serde::Serialize;
use tokio::sync::broadcast;

/// How many batches a listener may fall behind before it loses them. A
/// listener that falls further behind gets
/// [`broadcast::error::RecvError::Lagged`] and must assume that anything
/// changed (the event stream sends `reset`). The ring is shared by every
/// listener, so memory stays bounded however slow one of them is.
pub const BACKLOG: usize = 256;

/// What changed. The name is the `kind` of a `change` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A job: made, a state or progress change, deleted. Its tasks count
    /// as the job.
    Job,
    /// A grab (a download on its way, in the queue or in the history): made,
    /// a state change, a new target or request, a missed client poll.
    Grab,
    /// A request: made, a state, scope or search change.
    Request,
    /// Server only: a file may have moved in the export tree (a library
    /// made, renamed or deleted; a file saved, renamed, moved, removed or
    /// restored; a title deleted).
    Tree,
    /// Server only: which libraries a user may see may have changed (a user's
    /// or library's grants replaced, a user's admin or disabled flag). Empty id
    /// applies to every user; a non-empty id names the affected user.
    Access,
    /// Server only: an access key was revoked; the id is the key.
    KeyRevoked,
    /// Server only: a library scan finished; the id is the library.
    Scanned,
    /// A preference of the signed-in user was saved or cleared; the id is the
    /// preference key. Only that user hears of it (not administrators), so
    /// their other devices refetch.
    Preference,
    /// A series was added to or removed from the signed-in user's calendar;
    /// the id is the series. Only that user hears of it.
    Calendar,
    /// What the signed-in user watched of a movie or an episode changed; the
    /// id is the item. Only that user hears of it, so their other devices
    /// refetch. A position that only moves on during a play is not announced.
    Progress,
    /// The titles of a library changed: added, removed, or their metadata or
    /// artwork changed. The id is the library. Announced with every move of
    /// the library's stamp (`libraries.updated_at`).
    Library,
    /// A Watch Party room opened, changed what a list of rooms says of it, or
    /// ended; the id is the room. Announced inside the server only: the event
    /// stream sends it to the users whose list of rooms it changes, and never
    /// names a room to a user whose list hides it.
    WatchParty,
    /// What users have asked for in a library changed (a request came, went
    /// or covers other seasons). The id is the library. Every user who may
    /// see it hears of it, so their "already requested" is not stale. It says
    /// nothing of who asked or which request.
    Asked,
}

impl Kind {
    /// The wire name.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Job => "job",
            Kind::Grab => "grab",
            Kind::Request => "request",
            Kind::Tree => "tree",
            Kind::Access => "access",
            Kind::KeyRevoked => "key_revoked",
            Kind::Scanned => "scanned",
            Kind::Preference => "preference",
            Kind::Calendar => "calendar",
            Kind::Progress => "progress",
            Kind::Library => "library",
            Kind::WatchParty => "watch_party",
            Kind::Asked => "asked",
        }
    }
}

/// Who may hear of a change.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Audience {
    /// Administrators only.
    Admins,
    /// Administrators and the user who owns the row.
    Owner(String),
    /// Only this user, not administrators: what belongs to them alone.
    User(String),
    /// Every user who may see this library, administrators always.
    Library(String),
    /// No client: only listeners inside the server ([`listen`]).
    Server,
}

impl Audience {
    /// Whether a user (`user_id`, administrator or not, who may see the
    /// libraries `sees` accepts) may hear of it.
    pub fn reaches(&self, user_id: &str, is_admin: bool, sees: impl Fn(&str) -> bool) -> bool {
        match self {
            Audience::Admins => is_admin,
            Audience::Owner(owner) => is_admin || owner == user_id,
            Audience::User(owner) => owner == user_id,
            Audience::Library(id) => is_admin || sees(id),
            Audience::Server => false,
        }
    }
}

/// One changed row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Change {
    /// What it is.
    pub kind: Kind,
    /// Its id.
    pub id: String,
    /// Who may hear of it.
    pub audience: Audience,
}

impl Change {
    /// A job; administrators only.
    pub fn job(id: impl Into<String>) -> Change {
        Change {
            kind: Kind::Job,
            id: id.into(),
            audience: Audience::Admins,
        }
    }

    /// A grab; administrators only.
    pub fn grab(id: impl Into<String>) -> Change {
        Change {
            kind: Kind::Grab,
            id: id.into(),
            audience: Audience::Admins,
        }
    }

    /// A request of `user_id`; administrators and that user.
    pub fn request(id: impl Into<String>, user_id: impl Into<String>) -> Change {
        Change {
            kind: Kind::Request,
            id: id.into(),
            audience: Audience::Owner(user_id.into()),
        }
    }
}

impl Change {
    /// Preference `key` of `user_id`; that user only.
    pub fn preference(user_id: impl Into<String>, key: impl Into<String>) -> Change {
        Change {
            kind: Kind::Preference,
            id: key.into(),
            audience: Audience::User(user_id.into()),
        }
    }

    /// Series `series_id` in the calendar of `user_id`; that user only.
    pub fn calendar(user_id: impl Into<String>, series_id: impl Into<String>) -> Change {
        Change {
            kind: Kind::Calendar,
            id: series_id.into(),
            audience: Audience::User(user_id.into()),
        }
    }

    /// What `user_id` watched of movie or episode `item_id`; that user only.
    pub fn progress(user_id: impl Into<String>, item_id: impl Into<String>) -> Change {
        Change {
            kind: Kind::Progress,
            id: item_id.into(),
            audience: Audience::User(user_id.into()),
        }
    }

    /// The titles of library `id`; every user who may see it.
    pub fn library(id: impl Into<String>) -> Change {
        let id = id.into();
        Change {
            kind: Kind::Library,
            id: id.clone(),
            audience: Audience::Library(id),
        }
    }

    /// What is asked for in library `id`; every user who may see it.
    pub fn asked(id: impl Into<String>) -> Change {
        let id = id.into();
        Change {
            kind: Kind::Asked,
            id: id.clone(),
            audience: Audience::Library(id),
        }
    }

    fn server(kind: Kind, id: impl Into<String>) -> Change {
        Change {
            kind,
            id: id.into(),
            audience: Audience::Server,
        }
    }

    /// The export tree may have changed.
    pub fn tree() -> Change {
        Change::server(Kind::Tree, "")
    }

    /// Which libraries any user may see may have changed.
    pub fn access() -> Change {
        Change::server(Kind::Access, "")
    }

    /// Which libraries `user_id` may see may have changed.
    pub fn access_for(user_id: impl Into<String>) -> Change {
        Change::server(Kind::Access, user_id)
    }

    /// Access key `id` was revoked.
    pub fn key_revoked(id: impl Into<String>) -> Change {
        Change::server(Kind::KeyRevoked, id)
    }

    /// What a list of rooms says of Watch Party room `id` changed.
    pub fn watch_party(id: impl Into<String>) -> Change {
        Change::server(Kind::WatchParty, id)
    }

    /// The scan of library `id` finished.
    pub fn scanned(id: impl Into<String>) -> Change {
        Change::server(Kind::Scanned, id)
    }
}

/// What a listener runs. It must be cheap and must not block: a hook that
/// needs work wakes a task (`Notify::notify_one`) and returns.
pub type Hook = Arc<dyn Fn() + Send + Sync>;

/// Runs `hook` after each batch that holds a change of one of `kinds`, on a
/// task of `background` named `name`, until `background` is cancelled. A
/// listener that fell behind may have missed such a change, so it runs
/// `hook` then too. It hears every batch published after this call returns.
pub fn listen(
    bus: &Bus,
    kinds: &'static [Kind],
    background: &crate::background::Background,
    name: &'static str,
    hook: Hook,
) {
    let mut rx = bus.subscribe();
    let token = background.token();
    background.spawn(name, async move {
        loop {
            let batch = tokio::select! {
                _ = token.cancelled() => return,
                batch = rx.recv() => batch,
            };
            match batch {
                Ok(batch) if batch.iter().any(|c| kinds.contains(&c.kind)) => hook(),
                Ok(_) => {}
                Err(broadcast::error::RecvError::Lagged(_)) => hook(),
                Err(broadcast::error::RecvError::Closed) => return,
            }
        }
    });
}

/// The changes of one commit, each once, in the order first recorded.
pub type Batch = Arc<[Change]>;

/// Where commits publish their changes. Clones share one channel.
#[derive(Clone)]
pub struct Bus {
    tx: broadcast::Sender<Batch>,
}

impl Default for Bus {
    fn default() -> Bus {
        Bus::new()
    }
}

impl Bus {
    /// A bus with room for [`BACKLOG`] batches per listener.
    pub fn new() -> Bus {
        Bus::with_backlog(BACKLOG)
    }

    /// A bus with room for `backlog` batches per listener; tests use a small
    /// one to overflow a listener.
    pub fn with_backlog(backlog: usize) -> Bus {
        Bus {
            tx: broadcast::channel(backlog.max(1)).0,
        }
    }

    /// Hears every batch published from now on.
    pub fn subscribe(&self) -> broadcast::Receiver<Batch> {
        self.tx.subscribe()
    }

    /// Publishes `changes` as one batch, each change once. Nothing to
    /// publish, or no listener, is not an error.
    pub fn publish(&self, changes: Vec<Change>) {
        let batch = dedup(changes);
        if batch.is_empty() {
            return;
        }
        let _ = self.tx.send(batch.into());
    }
}

impl std::fmt::Debug for Bus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bus")
            .field("listeners", &self.tx.receiver_count())
            .finish()
    }
}

/// `changes` with every repeat dropped, first places kept.
fn dedup(changes: Vec<Change>) -> Vec<Change> {
    let mut seen = std::collections::HashSet::with_capacity(changes.len());
    changes
        .into_iter()
        .filter(|c| seen.insert(c.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
