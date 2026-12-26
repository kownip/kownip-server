//! The Watch Party HTTP API (plan 3.5, 3.9 and 3.10): create, list, current,
//! lookup by code and the admin list. The socket lives in [`super::socket`].

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};

use super::actor::RoomHandle;
use super::registry::{CreateError, Registry};
use super::room::{Access, ListJoin, MemberView};
use super::wire;
use crate::start::Items;
use moss_accounts::{access, users};
use moss_platform::api::{self, Failure, Level};
use moss_platform::identity::CurrentUser;
use moss_platform::ratelimit::SlidingWindow;

/// Wrong codes a user may try per [`CODE_WINDOW`] (plan 3.5).
pub const CODE_ATTEMPTS: usize = 5;
/// The window of the wrong-code limit.
pub const CODE_WINDOW: Duration = Duration::from_secs(60);
/// The most users the wrong-code limit tracks at once.
const CODE_MAX_USERS: usize = 10_000;

/// What the Watch Party routes read from the rest of moss.
pub struct Handler {
    pub(crate) registry: Registry,
    store: Arc<moss_catalog::Store>,
    pub(super) users: Arc<users::Service>,
    access: Arc<access::Service>,
    misses: SlidingWindow<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateBody {
    /// Absent: the room starts without a title.
    #[serde(default)]
    item_id: Option<String>,
    #[serde(default)]
    file_id: Option<String>,
    /// Where the title starts, in ms; at 0 when absent.
    #[serde(default)]
    position_ms: Option<i64>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Serialize)]
struct Created {
    id: String,
    code: String,
    name: String,
}

#[derive(Serialize)]
struct UserRef {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct ItemRef {
    id: String,
    title: String,
    kind: &'static str,
}

#[derive(Serialize)]
struct ListEntryOut {
    id: String,
    name: String,
    host: UserRef,
    member_count: usize,
    /// Up to `LIST_MEMBERS` other users in the room, in join order; the host is not in it.
    members: Vec<UserRef>,
    join: &'static str,
    full: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    item: Option<ItemRef>,
}

#[derive(Serialize)]
struct Preview {
    id: String,
    name: String,
    host: UserRef,
    member_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    item: Option<ItemRef>,
}

#[derive(Serialize)]
struct Current {
    id: String,
    code: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    item: Option<ItemRef>,
}

#[derive(Serialize)]
struct AdminMember {
    user_id: String,
    name: String,
    connected: bool,
}

#[derive(Serialize)]
struct AdminEntry {
    id: String,
    name: String,
    code: String,
    host: UserRef,
    item_id: Option<String>,
    access: &'static str,
    phase: &'static str,
    members: Vec<AdminMember>,
}

fn items<T: Serialize>(items: Vec<T>) -> Response {
    #[derive(Serialize)]
    struct Body<T> {
        items: Vec<T>,
    }
    api::write_json(StatusCode::OK, &Body { items })
}

fn room_not_found() -> Failure {
    Failure::Api(api::not_found(
        "watch_party_room",
        "",
        "no such Watch Party room",
    ))
}

/// How many members besides the host a list entry names (the room card shows a few faces).
const LIST_MEMBERS: usize = 3;

/// The first `LIST_MEMBERS` members other than `host`, in member order.
fn others(members: &[MemberView], host: &str) -> Vec<UserRef> {
    members
        .iter()
        .filter(|m| m.user_id != host)
        .take(LIST_MEMBERS)
        .map(|m| UserRef {
            id: m.user_id.clone(),
            name: m.name.clone(),
        })
        .collect()
}

impl Handler {
    /// The routes over `registry`.
    pub fn new(
        registry: Registry,
        store: Arc<moss_catalog::Store>,
        users: Arc<users::Service>,
        access: Arc<access::Service>,
    ) -> Handler {
        Handler {
            registry,
            store,
            users,
            access,
            misses: SlidingWindow::new(CODE_WINDOW, CODE_MAX_USERS),
        }
    }

    /// Registers the HTTP routes.
    pub fn routes(self: &Arc<Self>, mux: &mut api::Mux) {
        api::routes(mux, Arc::clone(self))
            .add("POST /api/v1/watch-party/rooms", Level::User, create)
            .add("GET /api/v1/watch-party/rooms", Level::User, list)
            .add(
                "GET /api/v1/watch-party/rooms/current",
                Level::User,
                current,
            )
            .add(
                "GET /api/v1/watch-party/rooms/by-code/{code}",
                Level::User,
                by_code,
            )
            .add(
                "GET /api/v1/watch-party/rooms/{id}/invitable",
                Level::User,
                invitable,
            )
            .add(
                "GET /api/v1/admin/watch-party/rooms",
                Level::Admin,
                admin_list,
            );
        self.socket_route(mux);
    }

    /// The item as a room shows it: its title and kind.
    async fn item_ref(&self, item_id: &str) -> ItemRef {
        match self.store.item_files(item_id).await {
            Ok(item) => {
                let episode = item.owner_kind == moss_catalog::OWNER_EPISODE;
                let info = item.info;
                let title = if episode {
                    let code = format!("S{:02}E{:02}", info.season, info.episode);
                    if info.title.is_empty() {
                        format!("{} {code}", info.series_title)
                    } else {
                        format!("{} {code} - {}", info.series_title, info.title)
                    }
                } else {
                    info.title
                };
                ItemRef {
                    id: item_id.to_string(),
                    title,
                    kind: if episode { "episode" } else { "movie" },
                }
            }
            Err(_) => ItemRef {
                id: item_id.to_string(),
                title: String::new(),
                kind: "movie",
            },
        }
    }

    async fn user_ref(&self, cache: &mut BTreeMap<String, String>, id: &str) -> UserRef {
        if !cache.contains_key(id) {
            let name = match self.users.by_id(id).await {
                Ok(user) if !user.display_name.is_empty() => user.display_name,
                Ok(user) => user.username,
                Err(_) => String::new(),
            };
            cache.insert(id.to_string(), name);
        }
        UserRef {
            id: id.to_string(),
            name: cache[id].clone(),
        }
    }

    /// Whether `user` may see the item (the same rule `/playback` uses).
    async fn item_visible(
        &self,
        user_id: &str,
        is_admin: bool,
        item_id: &str,
    ) -> Result<bool, Failure> {
        let item = match self.store.item_files(item_id).await {
            Ok(item) => item,
            Err(moss_catalog::Error::NotFound) => return Ok(false),
            Err(e) => return Err(Failure::internal(e)),
        };
        if is_admin {
            return Ok(true);
        }
        let library = match self.store.owner_library_id(&item.owner_kind, item_id).await {
            Ok(library) => library,
            Err(moss_catalog::Error::NotFound) => return Ok(false),
            Err(e) => return Err(Failure::internal(e)),
        };
        self.access
            .allowed(user_id, &library)
            .await
            .map_err(Failure::internal)
    }

    /// Whether `user` used up their wrong codes for the window.
    pub(crate) fn code_limited(&self, user_id: &str) -> bool {
        self.misses
            .check(&user_id.to_string(), CODE_ATTEMPTS)
            .is_err()
    }

    /// Counts a wrong code against `user`.
    pub(crate) fn code_missed(&self, user_id: &str) {
        self.misses.record(&user_id.to_string());
    }

    pub(crate) fn rate_limited() -> Failure {
        Failure::Api(
            api::error(
                api::codes::RATE_LIMITED,
                "too many wrong codes, try again later",
            )
            .with_retry_after(CODE_WINDOW.as_secs() as i64),
        )
    }
}

async fn create(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let body: CreateBody = api::decode_json(request).await?;
    if let Some(item_id) = &body.item_id {
        if !h.item_visible(&user.id, user.is_admin, item_id).await? {
            return Err(Failure::Api(api::not_found(
                "item",
                item_id,
                "no such item",
            )));
        }
    }
    let host_name = if user.display_name.is_empty() {
        user.username.clone()
    } else {
        user.display_name.clone()
    };
    let handle = h
        .registry
        .create(
            user.id,
            host_name,
            body.item_id,
            body.file_id,
            body.position_ms.unwrap_or(0),
            body.name,
        )
        .await
        .map_err(|e| match e {
            CreateError::UserInRoom => Failure::Api(api::conflict(
                crate::codes::USER_IN_ROOM,
                "you are already in a Watch Party room",
            )),
            CreateError::NoFile => Failure::Api(api::error(
                crate::codes::NO_FILE,
                "the item has no playable file",
            )),
            CreateError::BadName(why) => Failure::Api(api::error(
                crate::codes::BAD_NAME,
                format!("bad room name: {why}"),
            )),
            CreateError::Store(e) => Failure::internal(e),
        })?;
    Ok(api::write_json(
        StatusCode::CREATED,
        &Created {
            id: handle.id().to_string(),
            code: handle.code().to_string(),
            name: handle.snapshot_now().name,
        },
    ))
}

async fn list(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
) -> Result<Response, Failure> {
    let mut names = BTreeMap::new();
    let mut out: Vec<(u8, ListEntryOut)> = Vec::new();
    for (handle, entry) in h.registry.list(&user.id).await {
        let snap = handle.snapshot_now();
        let members = handle.members().await;
        let (rank, join) = match entry.join {
            ListJoin::Invited => (0, "invited"),
            ListJoin::Open => (1, "open"),
            ListJoin::Locked => (2, "locked"),
        };
        let item = match &snap.item_id {
            Some(id) if entry.show_title => Some(h.item_ref(id).await),
            _ => None,
        };
        out.push((
            rank,
            ListEntryOut {
                id: handle.id().to_string(),
                name: snap.name,
                host: h.user_ref(&mut names, &snap.host).await,
                member_count: members.len(),
                members: others(&members, &snap.host),
                join,
                full: entry.full,
                item,
            },
        ));
    }
    out.sort_by(|a, b| (a.0, &a.1.name, &a.1.id).cmp(&(b.0, &b.1.name, &b.1.id)));
    Ok(items(out.into_iter().map(|(_, e)| e).collect()))
}

async fn current(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
) -> Result<Response, Failure> {
    let handle = h
        .registry
        .current(&user.id)
        .await
        .ok_or_else(|| api::error(crate::codes::NOT_IN_ROOM, "not in a watch party room"))?;
    let snap = handle.snapshot_now();
    Ok(api::write_json(
        StatusCode::OK,
        &Current {
            id: handle.id().to_string(),
            code: handle.code().to_string(),
            name: snap.name,
            item: match &snap.item_id {
                Some(id) => Some(h.item_ref(id).await),
                None => None,
            },
        },
    ))
}

async fn by_code(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(code): Path<String>,
) -> Result<Response, Failure> {
    if h.code_limited(&user.id) {
        return Err(Handler::rate_limited());
    }
    let handle: RoomHandle = match h.registry.by_code(&code) {
        Some(h) if !h.is_closed() => h,
        _ => {
            h.code_missed(&user.id);
            return Err(room_not_found());
        }
    };
    if handle.pass_info(&user.id).await.is_some_and(|i| i.removed) {
        return Err(Failure::Api(api::error(
            crate::codes::REMOVED,
            "the host removed you from this Watch Party room",
        )));
    }
    let snap = handle.snapshot_now();
    let members = handle.members().await;
    let mut names = BTreeMap::new();
    Ok(api::write_json(
        StatusCode::OK,
        &Preview {
            id: handle.id().to_string(),
            name: snap.name,
            host: h.user_ref(&mut names, &snap.host).await,
            member_count: members.len(),
            item: match &snap.item_id {
                Some(id) => Some(h.item_ref(id).await),
                None => None,
            },
        },
    ))
}

/// The users a host of the room can invite.
async fn invitable(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    #[derive(Serialize)]
    struct Invitable {
        id: String,
        name: String,
        own_access: bool,
    }
    let handle = match h.registry.by_id(&id) {
        Some(h) if !h.is_closed() => h,
        _ => return Err(room_not_found()),
    };
    let snap = handle.snapshot_now();
    let members = handle.members().await;
    let host_like = members.iter().any(|m| {
        m.user_id == user.id
            && (user.id == snap.host || snap.acting_host.as_ref() == Some(&user.id))
    });
    if !host_like {
        return Err(room_not_found());
    }
    let everyone = h.users.list().await.map_err(Failure::internal)?;
    let mut out: Vec<Invitable> = Vec::new();
    for u in everyone {
        if u.disabled || u.id == user.id || members.iter().any(|m| m.user_id == u.id) {
            continue;
        }
        let own_access = match &snap.item_id {
            Some(item_id) => h.item_visible(&u.id, u.is_admin, item_id).await?,
            None => true,
        };
        let name = if u.display_name.is_empty() {
            u.username.clone()
        } else {
            u.display_name.clone()
        };
        out.push(Invitable {
            id: u.id,
            name,
            own_access,
        });
    }
    out.sort_by_cached_key(|i| (i.name.to_lowercase(), i.id.clone()));
    Ok(items(out))
}

async fn admin_list(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let mut names = BTreeMap::new();
    let mut out = Vec::new();
    for handle in h.registry.all() {
        let snap = handle.snapshot_now();
        let members = handle
            .members()
            .await
            .into_iter()
            .map(|m| AdminMember {
                user_id: m.user_id,
                name: m.name,
                connected: m.connected,
            })
            .collect();
        out.push(AdminEntry {
            id: handle.id().to_string(),
            name: snap.name.clone(),
            code: handle.code().to_string(),
            host: h.user_ref(&mut names, &snap.host).await,
            item_id: snap.item_id.clone(),
            access: match snap.settings.access {
                Access::Open => "open",
                Access::Closed => "closed",
                Access::Hidden => "hidden",
            },
            phase: wire::phase_name(&snap.phase),
            members,
        });
    }
    Ok(items(out))
}
