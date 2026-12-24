//! The device sign-in routes. A device with no keyboard starts a sign-in and
//! shows its code; a signed-in user approves the code; the device polls with
//! its secret and then redeems the secret for a session of that user.

use std::sync::Arc;

use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};

use super::{invalid_string, login_response, Deps};
use moss_accounts::auth;
use moss_accounts::devicesignin::{self, Device, Error, State as SignInState, Status};
use moss_accounts::signin::SignIn;
use moss_platform::api::{self, Failure, Level};
use moss_platform::http::client_addr;
use moss_platform::identity::{self, CurrentUser};
use moss_platform::ratelimit;
use moss_platform::timestamp::Timestamp;

/// Mounts the device sign-in routes.
pub(super) fn routes(mux: &mut api::Mux, deps: &Deps) {
    let ctx = Ctx {
        devices: Arc::clone(&deps.device_signin),
        signin: Arc::clone(&deps.signin),
    };
    api::routes(mux, ctx)
        .add("POST /api/v1/auth/device-sign-in", Level::Public, start)
        .add("POST /api/v1/auth/device-sign-in/poll", Level::Public, poll)
        .add(
            "POST /api/v1/auth/device-sign-in/redeem",
            Level::Public,
            redeem,
        )
        .add("GET /api/v1/me/device-sign-in/{code}", Level::User, find)
        .add(
            "POST /api/v1/me/device-sign-in/{code}/approve",
            Level::User,
            approve,
        )
        .add(
            "POST /api/v1/me/device-sign-in/{code}/deny",
            Level::User,
            deny,
        );
}

/// What the device sign-in routes need.
#[derive(Clone)]
struct Ctx {
    devices: Arc<devicesignin::Service>,
    signin: Arc<SignIn>,
}

#[derive(Deserialize)]
struct StartRequest {
    app_name: String,
    app_version: String,
    device_id: String,
    device_name: String,
}

#[derive(Serialize)]
struct StartedBody {
    secret: String,
    code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    verification_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verification_url_complete: Option<String>,
    expires_at: Timestamp,
}

#[derive(Deserialize)]
struct SecretRequest {
    secret: String,
}

#[derive(Serialize)]
struct StatusBody {
    state: &'static str,
    code: String,
    app_name: String,
    app_version: String,
    device_id: String,
    device_name: String,
    created_at: Timestamp,
    expires_at: Timestamp,
}

fn status_body(status: Status) -> StatusBody {
    StatusBody {
        state: match status.state {
            SignInState::Pending => "pending",
            SignInState::Approved => "approved",
        },
        code: status.code,
        app_name: status.device.app_name,
        app_version: status.device.app_version,
        device_id: status.device.device_id,
        device_name: status.device.device_name,
        created_at: status.created_at,
        expires_at: status.expires_at,
    }
}

/// `POST /api/v1/auth/device-sign-in`: starts a sign-in for a device. 201
/// with the secret the device keeps, the code it shows and, when the server
/// has a public URL, the page to open. The address never comes from the
/// request: anyone can start a sign-in, and a `Host` header they choose would
/// put their own site in the QR code.
async fn start(State(ctx): State<Ctx>, request: Request) -> Result<Response, Failure> {
    let client = client_addr::client_addr(&request);
    let body: StartRequest = api::decode_json(request).await?;
    let device = Device {
        app_name: body.app_name,
        app_version: body.app_version,
        device_id: body.device_id,
        device_name: body.device_name,
    };
    let started = ctx.devices.start(device, client).await.map_err(failure)?;
    let page = ctx
        .signin
        .public_url()
        .map(|base| format!("{}/app/#/device", base.as_str()));
    let page_with_code = page.as_ref().map(|page| format!("{page}/{}", started.code));
    Ok(api::write_json(
        StatusCode::CREATED,
        &StartedBody {
            secret: started.secret,
            code: started.code,
            verification_url: page,
            verification_url_complete: page_with_code,
            expires_at: started.expires_at,
        },
    ))
}

/// `POST /api/v1/auth/device-sign-in/poll`: whether the sign-in of a secret
/// is approved. 404 when it is unknown, denied or expired.
async fn poll(State(ctx): State<Ctx>, request: Request) -> Result<Response, Failure> {
    let body: SecretRequest = api::decode_json(request).await?;
    let status = ctx.devices.poll(&body.secret).await.map_err(failure)?;
    Ok(api::write_json(StatusCode::OK, &status_body(status)))
}

/// `POST /api/v1/auth/device-sign-in/redeem`: the session of an approved
/// sign-in. It sets no cookie: the caller is a device, not a browser.
async fn redeem(State(ctx): State<Ctx>, request: Request) -> Result<Response, Failure> {
    let body: SecretRequest = api::decode_json(request).await?;
    let redeemed = ctx.devices.redeem(&body.secret).await.map_err(failure)?;
    Ok(api::write_json(
        StatusCode::OK,
        &login_response(redeemed.session),
    ))
}

/// `GET /api/v1/me/device-sign-in/{code}`: the device that waits with a
/// code, so the user sees what they approve.
async fn find(
    State(ctx): State<Ctx>,
    Path(code): Path<String>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    require_session(&request)?;
    let status = ctx.devices.find(&user.id, &code).await.map_err(failure)?;
    Ok(api::write_json(StatusCode::OK, &status_body(status)))
}

/// `POST /api/v1/me/device-sign-in/{code}/approve`: lets the device sign in
/// as the user.
async fn approve(
    State(ctx): State<Ctx>,
    Path(code): Path<String>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    require_session(&request)?;
    let status = ctx
        .devices
        .approve(&user.id, &code)
        .await
        .map_err(failure)?;
    tracing::info!(user = %user.id, app = %status.device.app_name, "device sign-in approved");
    Ok(api::write_json(StatusCode::OK, &status_body(status)))
}

/// `POST /api/v1/me/device-sign-in/{code}/deny`: refuses the device. 204.
async fn deny(
    State(ctx): State<Ctx>,
    Path(code): Path<String>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    require_session(&request)?;
    ctx.devices.deny(&user.id, &code).await.map_err(failure)?;
    Ok(auth::no_content())
}

/// Only a person in a signed-in app approves a device, so the request must
/// carry a sign-in session.
fn require_session(request: &Request) -> Result<(), Failure> {
    match identity::session_from(request.extensions()) {
        Some(_) => Ok(()),
        None => Err(identity::sign_in_required()),
    }
}

fn failure(e: Error) -> Failure {
    match e {
        Error::InvalidDevice(field) => invalid_string(
            field,
            crate::codes::INVALID_DEVICE,
            format!("{field} must be 1 to 128 characters, with no control characters"),
        )
        .into(),
        Error::NotFound => api::error(
            crate::codes::DEVICE_SIGN_IN_NOT_FOUND,
            "no device sign-in has this code or secret: it is unknown, denied or expired",
        )
        .into(),
        Error::Approved => api::error(
            crate::codes::DEVICE_SIGN_IN_APPROVED,
            "the device sign-in is approved already",
        )
        .into(),
        Error::Pending => api::error(
            crate::codes::DEVICE_SIGN_IN_PENDING,
            "nobody approved the device sign-in yet",
        )
        .into(),
        Error::TooManyAttempts(wait) => {
            auth::too_many_attempts(wait, "too many wrong device codes; try again later")
        }
        Error::RateLimited(wait) => api::error(
            api::codes::RATE_LIMITED,
            "too many device sign-ins started; try again later",
        )
        .with_retry_after(ratelimit::retry_after_secs(wait))
        .into(),
        e => Failure::internal(e),
    }
}
