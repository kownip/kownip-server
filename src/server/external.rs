//! The routes of signing in with an outside provider: the admin's provider
//! and approval routes, the start of a sign-in, and the provider's callback.
//! Design: `docs/external-sign-in.md` (local note).
//!
//! The callback is a top-level GET from the provider, not under `/api/`, so
//! the same-origin check does not apply to it; the flow's browser binding
//! cookie stands in for it. It always answers 303 to kow: `/app/#<next>`
//! after a sign-in, `/app/#/login?signin_error=<code>&provider=<id>` after
//! a refusal, `/app/#/preferences/security?linked=<provider id>` or
//! `?link_error=<code>` after a link.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::Deps;
use moss_accounts::auth;
use moss_accounts::external::admin::{Input, TestResult, View};
use moss_accounts::external::callback::{Kind, Params, Refusal};
use moss_accounts::external::flow;
use moss_accounts::external::resolve::{Done, Pending};
use moss_accounts::external::store::Link;
use moss_accounts::external::{Error, Service};
use moss_accounts::users;
use moss_accounts::ways_in::Remover;
use moss_platform::api::{self, Failure, Level};
use moss_platform::http::client_addr;
use moss_platform::identity::{self, CurrentUser};
use moss_platform::ratelimit;
use moss_platform::secrets::Secret;
use moss_platform::timestamp::Timestamp;

/// What the routes need.
#[derive(Clone)]
struct Ctx {
    external: Arc<Service>,
    auth: Arc<auth::Service>,
    users: Arc<users::Service>,
}

/// Mounts the routes.
pub(super) fn routes(mux: &mut api::Mux, deps: &Deps) {
    let ctx = Ctx {
        external: Arc::clone(&deps.external),
        auth: Arc::clone(&deps.auth),
        users: Arc::clone(&deps.users),
    };
    api::routes(mux, ctx)
        .add("GET /api/v1/me/sign-in-links", Level::User, my_links)
        .add(
            "POST /api/v1/me/sign-in-links/{provider_id}/start",
            Level::User,
            start_link,
        )
        .add(
            "DELETE /api/v1/me/sign-in-links/{id}",
            Level::User,
            unlink_mine,
        )
        .add(
            "GET /api/v1/admin/users/{id}/sign-in-links",
            Level::Admin,
            user_links,
        )
        .add(
            "DELETE /api/v1/admin/users/{id}/sign-in-links/{link_id}",
            Level::Admin,
            unlink_for_user,
        )
        .add(
            "POST /api/v1/auth/external/{id}/start",
            Level::Public,
            start_sign_in,
        )
        .add(
            "GET /auth/external/{provider}/callback",
            Level::Public,
            callback,
        )
        .add(
            "GET /api/v1/admin/sign-in-approvals",
            Level::Admin,
            list_pending,
        )
        .add(
            "POST /api/v1/admin/sign-in-approvals/{user_id}/approve",
            Level::Admin,
            approve,
        )
        .add(
            "DELETE /api/v1/admin/sign-in-approvals/{user_id}",
            Level::Admin,
            refuse,
        )
        .add(
            "GET /api/v1/admin/sign-in-providers",
            Level::Admin,
            list_providers,
        )
        .add(
            "POST /api/v1/admin/sign-in-providers",
            Level::Admin,
            create_provider,
        )
        .add(
            "GET /api/v1/admin/sign-in-providers/{id}",
            Level::Admin,
            get_provider,
        )
        .add(
            "PUT /api/v1/admin/sign-in-providers/{id}",
            Level::Admin,
            replace_provider,
        )
        .add(
            "DELETE /api/v1/admin/sign-in-providers/{id}",
            Level::Admin,
            delete_provider,
        )
        .add(
            "POST /api/v1/admin/sign-in-providers/{id}/test",
            Level::Admin,
            test_provider,
        );
}

#[derive(Serialize)]
struct StatusBody {
    checked_at: Option<Timestamp>,
    error: Option<String>,
}

/// The wire shape of a provider. The client secret is never in it.
#[derive(Serialize)]
struct ProviderBody {
    id: String,
    label: String,
    enabled: bool,
    issuer: String,
    client_id: String,
    client_secret_set: bool,
    scopes: String,
    unknown_users: &'static str,
    allow_http: bool,
    ca_cert: Option<String>,
    redirect_uri: Option<String>,
    link_count: i64,
    pending_count: i64,
    status: StatusBody,
    position: i64,
    created_at: Timestamp,
    updated_at: Timestamp,
}

impl From<View> for ProviderBody {
    fn from(v: View) -> ProviderBody {
        let p = v.provider;
        ProviderBody {
            id: p.id,
            label: p.label,
            enabled: p.enabled,
            issuer: p.issuer,
            client_id: p.client_id,
            client_secret_set: p.secret.is_set(),
            scopes: p.scopes,
            unknown_users: p.unknown_users.as_str(),
            allow_http: p.allow_http,
            ca_cert: p.ca_cert,
            redirect_uri: v.redirect_uri,
            link_count: v.link_count,
            pending_count: v.pending_count,
            status: StatusBody {
                checked_at: v.status.checked_at,
                error: v.status.error.map(|e| e.class()),
            },
            position: p.position,
            created_at: p.created_at,
            updated_at: p.updated_at,
        }
    }
}

/// The create and replace body.
#[derive(Deserialize, Default)]
#[serde(default)]
struct ProviderRequest {
    label: String,
    enabled: bool,
    issuer: String,
    client_id: String,
    client_secret: Option<String>,
    scopes: Option<String>,
    unknown_users: Option<String>,
    allow_http: bool,
    ca_cert: Option<String>,
    position: Option<i64>,
}

impl From<ProviderRequest> for Input {
    fn from(r: ProviderRequest) -> Input {
        Input {
            label: r.label,
            enabled: r.enabled,
            issuer: r.issuer,
            client_id: r.client_id,
            client_secret: r.client_secret.map(Secret::new),
            scopes: r.scopes,
            unknown_users: r.unknown_users,
            allow_http: r.allow_http,
            ca_cert: r.ca_cert,
            position: r.position,
        }
    }
}

#[derive(Serialize)]
struct TestBody {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    userinfo_endpoint: Option<String>,
    signing_keys: usize,
}

impl From<TestResult> for TestBody {
    fn from(t: TestResult) -> TestBody {
        TestBody {
            issuer: t.issuer,
            authorization_endpoint: t.authorization_endpoint,
            token_endpoint: t.token_endpoint,
            userinfo_endpoint: t.userinfo_endpoint,
            signing_keys: t.signing_keys,
        }
    }
}

/// The API failure of `error`; `id` is the provider the request named.
pub(super) fn failure(error: Error, id: &str) -> Failure {
    let e = match error {
        Error::NotFound => api::not_found("sign_in_provider", id, "no such sign-in provider"),
        Error::Invalid { field, message } => {
            let expected = match field {
                "position" => api::Expected::Integer,
                _ => api::Expected::String,
            };
            api::Invalid::new(field, expected, api::Got::Invalid)
                .error(crate::codes::INVALID_PROVIDER_FIELD, message)
        }
        Error::LabelTaken => api::conflict(
            crate::codes::PROVIDER_LABEL_TAKEN,
            "another sign-in provider has this label",
        ),
        Error::IssuerTaken => api::conflict(
            crate::codes::ISSUER_TAKEN,
            "another sign-in provider uses this issuer",
        ),
        Error::SecretRequired(e) => e.error(),
        Error::IssuerHasLinks => api::conflict(
            crate::codes::ISSUER_HAS_LINKS,
            "people have linked accounts from this issuer; delete the provider and add a new one to change the issuer",
        ),
        Error::HasDependents(count) => api::conflict(
            crate::codes::PROVIDER_HAS_DEPENDENTS,
            format!("{count} people can only sign in with this provider; retry with ?dependents=remove"),
        )
        .with_details(json!({ "count": count })),
        Error::PublicUrlRequired => api::conflict(
            crate::codes::PUBLIC_URL_REQUIRED,
            "set KOWNIP_SERVER_PUBLIC_URL first: a provider sends people back to it",
        ),
        Error::Unreachable(e) => api::error(
            crate::codes::SIGNIN_PROVIDER_UNREACHABLE,
            format!("the provider could not be used: {}", e.class()),
        )
        .with_details(json!({ "class": e.class() })),
        Error::LastSignInMethod => api::conflict(
            crate::codes::LAST_SIGN_IN_METHOD,
            "the change would leave the account, or every administrator, with no way to sign in",
        ),
        Error::ProviderOff => api::conflict(
            crate::codes::SIGNIN_PROVIDER_OFF,
            "the sign-in provider is turned off",
        ),
        Error::PublicUrlMismatch(public_url) => api::error(
            crate::codes::PUBLIC_URL_MISMATCH,
            format!("start the sign-in from a page on {public_url}"),
        )
        .with_details(json!({ "public_url": public_url })),
        Error::RateLimited(wait) => api::error(
            api::codes::RATE_LIMITED,
            "too many sign-ins started; try again later",
        )
        .with_retry_after(ratelimit::retry_after_secs(wait)),
        Error::TooManyFlows => api::error(
            crate::codes::SIGNIN_BUSY,
            "too many sign-ins are in progress; try again in a minute",
        ),
        other => return Failure::internal(other),
    };
    e.into()
}

async fn list_providers(State(ctx): State<Ctx>) -> Result<Response, Failure> {
    let items: Vec<ProviderBody> = ctx
        .external
        .list()
        .await
        .map_err(|e| failure(e, ""))?
        .into_iter()
        .map(ProviderBody::from)
        .collect();
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

async fn create_provider(State(ctx): State<Ctx>, request: Request) -> Result<Response, Failure> {
    identity::require_recent_sign_in(request.extensions(), "adding a sign-in provider")?;
    let body: ProviderRequest = api::decode_json(request).await?;
    let made = ctx
        .external
        .create(body.into())
        .await
        .map_err(|e| failure(e, ""))?;
    Ok(api::write_json(
        StatusCode::CREATED,
        &ProviderBody::from(made),
    ))
}

async fn get_provider(State(ctx): State<Ctx>, Path(id): Path<String>) -> Result<Response, Failure> {
    let view = ctx.external.get(&id).await.map_err(|e| failure(e, &id))?;
    Ok(api::write_json(StatusCode::OK, &ProviderBody::from(view)))
}

async fn replace_provider(
    State(ctx): State<Ctx>,
    CurrentUser(caller): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    identity::require_recent_sign_in(request.extensions(), "changing a sign-in provider")?;
    let body: ProviderRequest = api::decode_json(request).await?;
    let view = ctx
        .external
        .replace(&id, body.into(), &caller.id)
        .await
        .map_err(|e| failure(e, &id))?;
    Ok(api::write_json(StatusCode::OK, &ProviderBody::from(view)))
}

async fn delete_provider(
    State(ctx): State<Ctx>,
    CurrentUser(caller): CurrentUser,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    // It can delete accounts (waiting ones, or with ?dependents=remove the
    // only way in of others).
    identity::require_recent_sign_in(request.extensions(), "deleting a sign-in provider")?;
    let query = api::Query::parse(request.uri().query().unwrap_or_default())?;
    let remove = match query.get("dependents") {
        None => false,
        Some("remove") => true,
        Some(_) => {
            return Err(
                api::Invalid::new("dependents", api::Expected::OneOf, api::Got::Unknown)
                    .allowed(["remove"])
                    .error(
                        moss_admin::codes::INVALID_DEPENDENTS,
                        "dependents must be remove",
                    )
                    .into(),
            )
        }
    };
    ctx.external
        .delete(&id, remove, &caller.id)
        .await
        .map_err(|e| failure(e, &id))?;
    Ok(auth::no_content())
}

async fn test_provider(
    State(ctx): State<Ctx>,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    let found = ctx.external.test(&id).await.map_err(|e| failure(e, &id))?;
    Ok(api::write_json(StatusCode::OK, &TestBody::from(found)))
}

// --- signing in ---------------------------------------------------------

#[derive(Deserialize, Default)]
#[serde(default)]
struct StartRequest {
    next: Option<String>,
}

/// `POST /api/v1/auth/external/{id}/start`: answers `{redirect_to}`, the
/// provider's authorization URL, and sets the flow's binding cookie.
async fn start_sign_in(
    State(ctx): State<Ctx>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let client = client_addr::client_addr(&request);
    let origin = request
        .headers()
        .get(http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body: StartRequest = api::decode_json(request).await?;
    let started = ctx
        .external
        .start_sign_in(&id, origin.as_deref(), client, body.next.as_deref())
        .await
        .map_err(|e| failure(e, &id))?;
    Ok(auth::with_set_cookie(
        api::write_json(
            StatusCode::OK,
            &json!({ "redirect_to": started.redirect_to }),
        ),
        &ctx.external.flow_cookie(&started.binding),
    ))
}

/// Where kow shows the end of a flow, under the public URL.
fn kow_url(ctx: &Ctx, route: &str) -> String {
    format!("{}/app/#{route}", ctx.external.public_base())
}

/// The kow route of a refusal. `provider` is the callback's path segment,
/// passed on only when it is a known provider id.
fn refusal_route(kind: &Kind, refusal: Refusal, provider: Option<&str>) -> String {
    match (kind, provider) {
        (Kind::SignIn, Some(id)) => {
            format!("/login?signin_error={}&provider={id}", refusal.code())
        }
        (Kind::SignIn, None) => format!("/login?signin_error={}", refusal.code()),
        (Kind::Link, _) => format!("/preferences/security?link_error={}", refusal.code()),
    }
}

/// `GET /auth/external/{id}/callback`: the provider sends the browser back
/// here. Always a 303 to kow, clearing the binding cookie.
async fn callback(
    State(ctx): State<Ctx>,
    Path(id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let params: Params = request
        .uri()
        .query()
        .and_then(callback_params)
        .unwrap_or_default();
    let binding = flow::binding_from(request.headers());
    let cookie = ctx.auth.cookie(request.extensions());
    let (kind, checked) = ctx
        .external
        .check_callback(&id, &params, binding.as_deref())
        .await;
    let route = match checked {
        Err(refusal) => Err(refusal),
        Ok(checked) => match ctx.external.finish(checked).await {
            Ok(done) => done,
            Err(e) => {
                tracing::error!(error = %e, "sign-in callback failed");
                Err(Refusal::ProviderError)
            }
        },
    };
    // Only a known id goes back into the URL kow reads.
    let provider = match ctx.external.store().get(&id).await {
        Ok(p) => Some(p.id),
        Err(_) => None,
    };
    let refused = |refusal| refusal_route(&kind, refusal, provider.as_deref());
    let response = match route {
        Ok(Done::SignedIn {
            user,
            next,
            link_id,
        }) => match ctx.auth.issue_session_through_link(&user, &link_id).await {
            Ok(result) => auth::with_set_cookie(
                redirect(&kow_url(&ctx, &next)),
                &cookie.set(&result.token, result.expires_at),
            ),
            Err(e) => {
                tracing::error!(error = %e, "sign-in callback: issuing the session");
                redirect(&kow_url(&ctx, &refused(Refusal::ProviderError)))
            }
        },
        Ok(Done::Linked { provider_id }) => redirect(&kow_url(
            &ctx,
            &format!("/preferences/security?linked={provider_id}"),
        )),
        Err(refusal) => redirect(&kow_url(&ctx, &refused(refusal))),
    };
    Ok(auth::with_set_cookie(
        response,
        &ctx.external.clear_flow_cookie(),
    ))
}

/// The callback query; a malformed one is an empty one, which fails as an
/// unknown state.
fn callback_params(query: &str) -> Option<Params> {
    let mut params = Params::default();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let slot = match key.as_ref() {
            "code" => &mut params.code,
            "state" => &mut params.state,
            "iss" => &mut params.iss,
            "error" => &mut params.error,
            "error_description" => &mut params.error_description,
            _ => continue,
        };
        // A repeated parameter is malformed (RFC 6749 3.1).
        if slot.is_some() {
            return None;
        }
        *slot = Some(value.into_owned());
    }
    Some(params)
}

/// A 303 to `location`, never cached.
pub(super) fn redirect(location: &str) -> Response {
    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::SEE_OTHER;
    if let Ok(value) = http::HeaderValue::from_str(location) {
        response.headers_mut().insert(http::header::LOCATION, value);
    }
    response.headers_mut().insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-store"),
    );
    response
}

// --- the approval queue -------------------------------------------------

#[derive(Serialize)]
struct PendingBody {
    user_id: String,
    username: String,
    display_name: String,
    email: Option<String>,
    provider_id: String,
    provider_label: String,
    requested_at: Timestamp,
}

impl From<Pending> for PendingBody {
    fn from(p: Pending) -> PendingBody {
        PendingBody {
            user_id: p.user_id,
            username: p.username,
            display_name: p.display_name,
            email: p.email,
            provider_id: p.provider_id,
            provider_label: p.provider_label,
            requested_at: p.requested_at,
        }
    }
}

async fn list_pending(State(ctx): State<Ctx>) -> Result<Response, Failure> {
    let items: Vec<PendingBody> = ctx
        .external
        .pending()
        .await
        .map_err(|e| failure(e, ""))?
        .into_iter()
        .map(PendingBody::from)
        .collect();
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

fn pending_failure(error: Error, user_id: &str) -> Failure {
    match error {
        Error::NotFound => {
            api::not_found("sign_in_approval", user_id, "no account waits with this id").into()
        }
        e => failure(e, user_id),
    }
}

async fn approve(
    State(ctx): State<Ctx>,
    Path(user_id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    identity::require_recent_sign_in(request.extensions(), "approving an account")?;
    ctx.external
        .approve(&user_id)
        .await
        .map_err(|e| pending_failure(e, &user_id))?;
    Ok(auth::no_content())
}

async fn refuse(
    State(ctx): State<Ctx>,
    Path(user_id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    identity::require_recent_sign_in(request.extensions(), "refusing an account")?;
    ctx.external
        .refuse_pending(&user_id)
        .await
        .map_err(|e| pending_failure(e, &user_id))?;
    Ok(auth::no_content())
}

// --- links --------------------------------------------------------------

/// The wire shape of a link. The `sub` is not shown: it identifies the
/// person at the provider, and kow has no use for it.
#[derive(Serialize)]
struct LinkBody {
    id: String,
    provider_id: String,
    provider_label: String,
    email: Option<String>,
    username: Option<String>,
    created_at: Timestamp,
    last_used_at: Option<Timestamp>,
}

impl From<Link> for LinkBody {
    fn from(l: Link) -> LinkBody {
        LinkBody {
            id: l.id,
            provider_id: l.provider_id,
            provider_label: l.provider_label,
            email: l.email,
            username: l.username,
            created_at: l.created_at,
            last_used_at: l.last_used_at,
        }
    }
}

async fn links_response(ctx: &Ctx, user_id: &str) -> Result<Response, Failure> {
    let items: Vec<LinkBody> = ctx
        .external
        .links_of(user_id)
        .await
        .map_err(|e| failure(e, ""))?
        .into_iter()
        .map(LinkBody::from)
        .collect();
    Ok(api::write_json(StatusCode::OK, &json!({ "items": items })))
}

fn link_failure(error: Error, id: &str) -> Failure {
    match error {
        Error::NotFound => api::not_found("sign_in_link", id, "no such linked account").into(),
        e => failure(e, id),
    }
}

async fn my_links(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
) -> Result<Response, Failure> {
    links_response(&ctx, &user.id).await
}

/// `POST /api/v1/me/sign-in-links/{provider_id}/start`: as a sign-in start,
/// for the signed-in user's session, which must have signed in in the last
/// 10 minutes: a link is a lasting way in.
async fn start_link(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    Path(provider_id): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    identity::require_recent_sign_in(request.extensions(), "linking an outside account")?;
    // Only a sign-in session can link: the callback checks it is still open.
    let Some(session_id) = identity::session_from(request.extensions()).map(str::to_string) else {
        return Err(identity::recent_sign_in_required(
            "linking an outside account",
        ));
    };
    let client = client_addr::client_addr(&request);
    let origin = request
        .headers()
        .get(http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let started = ctx
        .external
        .start_link(
            &user.id,
            &session_id,
            &provider_id,
            origin.as_deref(),
            client,
        )
        .await
        .map_err(|e| failure(e, &provider_id))?;
    Ok(auth::with_set_cookie(
        api::write_json(
            StatusCode::OK,
            &json!({ "redirect_to": started.redirect_to }),
        ),
        &ctx.external.flow_cookie(&started.binding),
    ))
}

async fn unlink_mine(
    State(ctx): State<Ctx>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<String>,
) -> Result<Response, Failure> {
    ctx.external
        .unlink(&user.id, &id, Remover::Owner)
        .await
        .map_err(|e| link_failure(e, &id))?;
    Ok(auth::no_content())
}

/// Fails with 404 `not_found` (resource `user`) unless the user exists.
async fn require_user(ctx: &Ctx, id: &str) -> Result<(), Failure> {
    match ctx.users.by_id(id).await {
        Ok(_) => Ok(()),
        Err(users::Error::NotFound) => Err(api::not_found("user", id, "user not found").into()),
        Err(e) => Err(Failure::internal(e)),
    }
}

async fn user_links(State(ctx): State<Ctx>, Path(id): Path<String>) -> Result<Response, Failure> {
    require_user(&ctx, &id).await?;
    links_response(&ctx, &id).await
}

#[derive(Deserialize)]
struct UserLink {
    id: String,
    link_id: String,
}

/// An admin removes any link, also the user's last way in: they can hand out
/// a sign-in code, as for passkeys. Only an admin who can sign in must be left.
async fn unlink_for_user(
    State(ctx): State<Ctx>,
    CurrentUser(caller): CurrentUser,
    Path(UserLink { id, link_id }): Path<UserLink>,
    request: Request,
) -> Result<Response, Failure> {
    identity::require_recent_sign_in(request.extensions(), "unlinking a user's outside account")?;
    require_user(&ctx, &id).await?;
    ctx.external
        .unlink(&id, &link_id, Remover::Admin(&caller.id))
        .await
        .map_err(|e| link_failure(e, &link_id))?;
    Ok(auth::no_content())
}
