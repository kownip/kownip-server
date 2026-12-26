//! `GET /api/v1/admin/transcode/hardware`: what vod's startup probe found
//! about the host's hardware encoders. moss never probes itself; vod owns the
//! encoder. Port of `internal/admin/hardware`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use http::StatusCode;
use serde::Serialize;

use moss_platform::api::{self, Level};
use moss_vodengine::Capabilities;

/// The engine's capabilities, read per request because the probe finishes
/// after startup.
pub trait Source: Send + Sync {
    /// The engine's capabilities now.
    fn capabilities(&self) -> Pin<Box<dyn Future<Output = Capabilities> + Send + '_>>;
}

/// One probed backend. Software is listed last when it was probed.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Backend {
    /// The backend's name; "gpu" for a GPU that no backend is for.
    pub name: String,
    /// The device that was tried; omitted for a backend's default device.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device: String,
    /// Whether the probe found it usable.
    pub usable: bool,
    /// Why it is not usable; omitted when it is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// A longer explanation; omitted when there is none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Whether the backend is marked experimental.
    pub experimental: bool,
    /// The codecs it encodes.
    pub codecs: Vec<String>,
    /// The measured encode speed, in multiples of real time.
    pub speed: f64,
    /// The first segment's latency, in seconds.
    pub first_segment: f64,
}

/// The response.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Body {
    /// True when transcoding is on (ffmpeg configured).
    pub enabled: bool,
    /// True while transcoding is set up but not ready: `enabled` is false only
    /// for now.
    pub waiting: bool,
    /// The backend new streams use; empty means software.
    pub active: String,
    /// The probe report; empty until its first results are there.
    pub backends: Vec<Backend>,
    /// The names of the backends that the probe has not come to yet. They are
    /// not in `backends`: a client that knows no `testing` would call them
    /// unusable.
    pub testing: Vec<String>,
}

/// Serves the endpoint.
pub struct Handler {
    source: Arc<dyn Source>,
}

impl Handler {
    /// Builds the handler over `source`.
    pub fn new(source: Arc<dyn Source>) -> Handler {
        Handler { source }
    }

    /// Registers the endpoint on `mux`.
    pub fn routes(self, mux: &mut api::Mux) {
        api::routes(mux, Arc::new(self)).add(
            "GET /api/v1/admin/transcode/hardware",
            Level::Admin,
            get,
        );
    }

    /// The response from the engine's current capabilities.
    pub async fn body(&self) -> Body {
        let capabilities = self.source.capabilities().await;
        let mut body = Body {
            waiting: capabilities.transcode_pending,
            ..Body::default()
        };
        let Some(transcode) = &capabilities.transcode else {
            return body;
        };
        body.enabled = true;
        body.active = transcode.hwaccel.clone();
        for backend in &transcode.hw_backends {
            if backend.reason == moss_vodengine::REASON_TESTING {
                body.testing.push(backend.name.clone());
            } else {
                body.backends.push(backend_of(backend));
            }
        }
        body
    }
}

pub(super) async fn get(State(h): State<Arc<Handler>>) -> Response {
    api::write_json(StatusCode::OK, &h.body().await)
}

fn backend_of(status: &moss_vodengine::HWBackendStatus) -> Backend {
    Backend {
        name: status.name.clone(),
        device: status.device.clone(),
        usable: status.usable,
        reason: status.reason.clone(),
        detail: status.detail.clone(),
        experimental: status.experimental,
        codecs: status.codecs.clone(),
        speed: status.speed,
        first_segment: status.first_segment,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Now(Capabilities);

    impl Source for Now {
        fn capabilities(&self) -> Pin<Box<dyn Future<Output = Capabilities> + Send + '_>> {
            Box::pin(async { self.0.clone() })
        }
    }

    #[tokio::test]
    async fn a_silent_ffmpeg_is_not_transcoding_that_is_off() {
        let mut capabilities = Capabilities::default();
        let mut answer = Vec::new();
        for pending in [false, true] {
            capabilities.transcode_pending = pending;
            let body = Handler::new(Arc::new(Now(capabilities.clone())))
                .body()
                .await;
            answer.push((body.enabled, body.waiting));
        }
        assert_eq!(answer, [(false, false), (false, true)]);
    }

    #[tokio::test]
    async fn an_encoder_without_a_result_is_not_called_unusable() {
        let row = |name: &str, reason: &str| moss_vodengine::HWBackendStatus {
            name: name.into(),
            reason: reason.into(),
            ..Default::default()
        };
        let mut capabilities = Capabilities::default();
        let transcode = capabilities.transcode.insert(Default::default());
        transcode.hw_backends = vec![row("qsv", "driver_error"), row("vaapi", "testing")];
        let body = Handler::new(Arc::new(Now(capabilities))).body().await;
        let names: Vec<&str> = body.backends.iter().map(|b| b.name.as_str()).collect();
        assert_eq!((names, body.testing), (vec!["qsv"], vec!["vaapi".into()]));
    }
}
