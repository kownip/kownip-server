//! The routes of the bug reports, for admins, under
//! `/api/v1/admin/bug-reports`. They are not in `api/openapi.yaml`, which ships
//! with every release: kow keeps its types in
//! `kow/apps/app/src/bug-reports/wire.ts`, and `tests.rs` checks the shapes.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::{header, HeaderValue, StatusCode};
use serde::{Deserialize, Serialize};

use moss_platform::api::{self, Expected, Failure, Got, Invalid, Level, Query};
use moss_platform::identity::{CurrentUser, User};

use super::{Context, Draft, DraftText, ImageType, Person, Status, Store, Summary, Ticket};
use super::{MAX_IMAGE_BYTES, MAX_TITLE_CHARS};

/// Serves the bug report routes.
pub struct Handler {
    store: Store,
}

type Shared = State<Arc<Handler>>;

impl Handler {
    /// A handler over the reports in `data_dir`.
    pub fn new(data_dir: &str) -> Handler {
        Handler::with_store(Store::open(data_dir))
    }

    pub(super) fn with_store(store: Store) -> Handler {
        Handler { store }
    }

    /// Registers the routes.
    pub fn routes(self, mux: &mut api::Mux) {
        const BASE: &str = "/api/v1/admin/bug-reports";
        let at = |method: &str, path: &str| format!("{method} {BASE}{path}");
        api::routes(mux, Arc::new(self))
            .add(&at("GET", ""), Level::Admin, list)
            .add(&at("POST", ""), Level::Admin, create)
            .add(&at("GET", "/{id}"), Level::Admin, get)
            .add(&at("PATCH", "/{id}"), Level::Admin, patch)
            .add(&at("DELETE", "/{id}"), Level::Admin, delete)
            .add(&at("POST", "/{id}/messages"), Level::Admin, reply)
            .add(&at("GET", "/{id}/images/{name}"), Level::Admin, image)
            .add(&at("GET", "/drafts/{slot}"), Level::Admin, draft)
            .add(&at("PUT", "/drafts/{slot}"), Level::Admin, save_draft)
            .add(&at("DELETE", "/drafts/{slot}"), Level::Admin, delete_draft)
            .add(
                &at("POST", "/drafts/{slot}/images"),
                Level::Admin,
                add_image,
            )
            .add(
                &at("GET", "/drafts/{slot}/images/{name}"),
                Level::Admin,
                draft_image,
            )
            .add(
                &at("DELETE", "/drafts/{slot}/images/{name}"),
                Level::Admin,
                remove_image,
            );
    }

    /// Runs `work` on the store, off the async threads: it reads and writes
    /// files.
    async fn store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> Result<T, Failure> + Send + 'static,
    ) -> Result<T, Failure> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || work(&store))
            .await
            .map_err(Failure::internal)?
    }
}

fn person(user: User) -> Person {
    Person {
        name: user.shown_name().to_string(),
        id: user.id,
    }
}

fn ok<T: Serialize>(value: &T) -> Response {
    api::write_json(StatusCode::OK, value)
}

fn no_content() -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    response
}

// --- tickets -------------------------------------------------------------

#[derive(Serialize)]
struct List {
    items: Vec<Summary>,
    /// How many tickets are open, whatever the filter.
    open: usize,
    /// How many are done.
    done: usize,
}

fn bad_status(allowed: &'static [&'static str]) -> Failure {
    Invalid::new("status", Expected::OneOf, Got::Unknown)
        .allowed(allowed.iter().copied())
        .error(
            moss_acquisition::codes::INVALID_STATE,
            format!("status is not one of {}", allowed.join(", ")),
        )
        .into()
}

async fn list(State(h): Shared, request: Request) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let status = match query.get("status").filter(|v| !v.is_empty()) {
        None | Some("all") => None,
        Some(text) => {
            Some(Status::parse(text).ok_or_else(|| bad_status(&["open", "done", "all"]))?)
        }
    };
    let tickets = h.store(|store| store.list()).await?;
    let open = tickets.iter().filter(|t| t.status == Status::Open).count();
    let done = tickets.len() - open;
    let items = tickets
        .into_iter()
        .filter(|ticket| status.is_none_or(|status| ticket.status == status))
        .map(Summary::from)
        .collect();
    Ok(ok(&List { items, open, done }))
}

/// A new ticket or message: the id of the draft to send, or a text (for a
/// script, which has no draft).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendBody {
    #[serde(default)]
    draft: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    context: Context,
}

async fn create(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let body: SendBody = api::decode_json(request).await?;
    let user = person(user);
    let (ticket, new) = h
        .store(move |store| match body.draft {
            Some(draft) => store.create_from_draft(&user, &draft),
            None => store
                .create(&user, &body.text.unwrap_or_default(), body.context)
                .map(|ticket| (ticket, true)),
        })
        .await?;
    let status = if new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok(api::write_json(status, &ticket))
}

async fn get(State(h): Shared, Path(id): Path<String>) -> Result<Response, Failure> {
    let ticket: Ticket = h.store(move |store| store.get(&id)).await?;
    Ok(ok(&ticket))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    status: Option<String>,
}

async fn patch(
    State(h): Shared,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let body: Patch = api::decode_json(request).await?;
    if body.title.is_none() && body.status.is_none() {
        return Err(Invalid::new("title", Expected::String, Got::Missing)
            .range(1, MAX_TITLE_CHARS)
            .error(
                crate::codes::INVALID_TITLE,
                "send a title, a status or both",
            )
            .into());
    }
    let status = body
        .status
        .map(|text| Status::parse(&text).ok_or_else(|| bad_status(&["open", "done"])))
        .transpose()?;
    let ticket = h
        .store(move |store| store.update(&id, body.title.as_deref(), status))
        .await?;
    Ok(ok(&ticket))
}

async fn delete(State(h): Shared, Path(id): Path<String>) -> Result<Response, Failure> {
    h.store(move |store| store.delete(&id)).await?;
    Ok(no_content())
}

async fn reply(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let body: SendBody = api::decode_json(request).await?;
    let user = person(user);
    let ticket = h
        .store(move |store| match body.draft {
            Some(draft) => store.reply_from_draft(&user, &id, &draft),
            None => store.reply(&user, &id, &body.text.unwrap_or_default()),
        })
        .await?;
    Ok(ok(&ticket))
}

async fn image(
    State(h): Shared,
    Path((id, name)): Path<(String, String)>,
) -> Result<Response, Failure> {
    h.store(move |store| store.image(&id, &name))
        .await
        .map(picture)
}

/// An image's bytes. The name is made once and its file never changes, so the
/// browser may keep it.
fn picture((kind, bytes): (ImageType, Vec<u8>)) -> Response {
    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    for (name, value) in [
        (header::CONTENT_TYPE, kind.media_type()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (
            header::CACHE_CONTROL,
            "private, max-age=31536000, immutable",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

// --- drafts --------------------------------------------------------------

/// A user's draft; `null` when there is none.
#[derive(Serialize)]
struct DraftBody {
    draft: Option<Draft>,
}

async fn draft(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    Path(slot): Path<String>,
) -> Result<Response, Failure> {
    let draft = h
        .store(move |store| store.draft(&person(user), &slot))
        .await?;
    Ok(ok(&DraftBody { draft }))
}

async fn save_draft(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    Path(slot): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let body: DraftText = api::decode_json(request).await?;
    let draft = h
        .store(move |store| store.save_draft(&person(user), &slot, body))
        .await?;
    Ok(ok(&DraftBody { draft }))
}

async fn delete_draft(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    Path(slot): Path<String>,
) -> Result<Response, Failure> {
    h.store(move |store| store.delete_draft(&person(user), &slot))
        .await?;
    Ok(no_content())
}

/// The new image's file name, and the draft that holds it.
#[derive(Serialize)]
struct Uploaded {
    image: String,
    draft: Draft,
}

/// The body is the image itself. The content type does not count: the first
/// bytes say what it is.
async fn add_image(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    Path(slot): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let bytes = api::read_body(request.into_body(), MAX_IMAGE_BYTES).await?;
    let (image, draft) = h
        .store(move |store| store.add_image(&person(user), &slot, &bytes))
        .await?;
    Ok(api::write_json(
        StatusCode::CREATED,
        &Uploaded { image, draft },
    ))
}

async fn draft_image(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    Path((slot, name)): Path<(String, String)>,
) -> Result<Response, Failure> {
    h.store(move |store| store.draft_image(&person(user), &slot, &name))
        .await
        .map(picture)
}

async fn remove_image(
    State(h): Shared,
    CurrentUser(user): CurrentUser,
    Path((slot, name)): Path<(String, String)>,
) -> Result<Response, Failure> {
    let draft = h
        .store(move |store| store.remove_image(&person(user), &slot, &name))
        .await?;
    Ok(ok(&DraftBody { draft }))
}
