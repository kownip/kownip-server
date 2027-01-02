//! `POST /api/v1/admin/grabs`: send a release to a client. The grab list
//! and removal are in `queue.rs`.

use moss_acquisition::clients::store::ClientNames;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::Response;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{client_problem, Handler};
use moss_acquisition::grab::{protocol_key, GrabError, GrabRecord, GrabRequest, TitleCheck};
use moss_acquisition::import::Target;
use moss_acquisition::search::MatchedFormat;
use moss_download::indexer::page_url;
use moss_platform::api::{self, Expected, Failure, Got, Invalid};
use moss_platform::timestamp::Timestamp;
use moss_release::{Protocol, LANGUAGES};

/// The body of a grab: a release as `searchReleases` listed it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GrabBody {
    #[serde(default)]
    indexer_id: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    guid: String,
    #[serde(default)]
    protocol: String,
    #[serde(default)]
    download_url: Option<String>,
    #[serde(default)]
    magnet_url: Option<String>,
    #[serde(default)]
    info_hash: Option<String>,
    /// The release's page on its indexer (`FoundRelease.info_url`).
    #[serde(default)]
    info_url: Option<String>,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    quality: Option<String>,
    /// The custom formats the search matched, as it listed them.
    #[serde(default)]
    custom_formats: Vec<FormatBody>,
    /// The audio languages the search read from the name.
    #[serde(default)]
    languages: Vec<String>,
    /// What the release is for, so a finished download can be imported.
    #[serde(default)]
    target: Option<serde_json::Value>,
}

/// One custom format of a grab body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FormatBody {
    #[serde(default)]
    name: String,
    #[serde(default)]
    score: i32,
}

/// The most custom formats a grab body may list.
const MAX_FORMATS: usize = 50;
/// The most languages a grab body may list.
const MAX_LANGUAGES: usize = 20;
/// The longest custom format name a grab body may give.
const MAX_FORMAT_NAME: usize = 200;

/// The answer to a grab that failed: `protocol` is the release's.
pub(crate) fn grab_failure(e: GrabError, protocol: Protocol) -> Failure {
    match e {
        GrabError::NoClient(p) => api::conflict(
            crate::codes::NO_DOWNLOAD_CLIENT,
            format!(
                "no enabled download client takes {} releases",
                protocol_key(p)
            ),
        )
        .with_details(json!({ "protocol": protocol_key(p) }))
        .into(),
        GrabError::NoTaggedClient(p) => api::conflict(
            crate::codes::NO_DOWNLOAD_CLIENT,
            format!(
                "no enabled download client for {} releases matches the title's tags",
                protocol_key(p)
            ),
        )
        .with_details(json!({ "protocol": protocol_key(p), "reason": "tags" }))
        .into(),
        e @ GrabError::Limited { until, .. } => {
            api::conflict(crate::codes::INDEXER_LIMIT_REACHED, e.to_string())
                .with_details(json!({ "until": until }))
                .into()
        }
        e @ GrabError::PinnedClient(_) => {
            api::conflict(crate::codes::NO_DOWNLOAD_CLIENT, e.to_string())
                .with_details(
                    json!({ "protocol": protocol_key(protocol), "reason": "indexer_client" }),
                )
                .into()
        }
        GrabError::BadRelease(m) => invalid("download_url", Got::Invalid, &m),
        e @ GrabError::Fetch(_) => api::Error::new(crate::codes::INDEXER_ERROR, e.to_string())
            .with_details(json!({ "reason": "fetch" }))
            .into(),
        GrabError::Client(e) => {
            let problem = client_problem(&e);
            api::Error::new(crate::codes::DOWNLOAD_CLIENT_ERROR, problem.message.clone())
                .with_details(json!({ "reason": problem.code }))
                .into()
        }
        e @ GrabError::AlreadyGrabbed { .. } => {
            let GrabError::AlreadyGrabbed { grab_id } = &e else {
                unreachable!()
            };
            api::conflict(
                crate::codes::GRAB_EXISTS,
                "the release is already being downloaded",
            )
            .with_details(json!({ "grab_id": grab_id }))
            .into()
        }
        // Only a request's own search meets it, and it answers for itself.
        e @ (GrabError::RequestClosed | GrabError::Store(_)) => Failure::internal(e),
    }
}

/// A grab as the routes show it.
#[derive(Serialize)]
pub(crate) struct GrabView<'a> {
    id: &'a str,
    client_id: Option<&'a str>,
    client_name: &'a str,
    client_item_id: &'a str,
    protocol: &'static str,
    indexer_id: Option<&'a str>,
    release_title: &'a str,
    guid: &'a str,
    info_hash: Option<&'a str>,
    info_url: Option<&'a str>,
    size: Option<u64>,
    quality: Option<&'a str>,
    /// The quality's display name, beside its key.
    quality_name: Option<&'static str>,
    custom_formats: &'a [MatchedFormat],
    languages: &'a [String],
    target: Option<&'a serde_json::Value>,
    state: &'a str,
    message: Option<&'a str>,
    other_title: bool,
    created_at: Timestamp,
    updated_at: Timestamp,
    request_id: Option<&'a str>,
}

/// `names` gives the client's name now (see [`ClientNames`]).
pub(crate) fn grab_view<'a>(g: &'a GrabRecord, names: &'a ClientNames) -> GrabView<'a> {
    GrabView {
        id: &g.id,
        client_id: g.client_id.as_deref(),
        client_name: names.of(g.client_id.as_deref(), &g.client_name),
        client_item_id: &g.client_item_id,
        protocol: protocol_key(g.protocol),
        indexer_id: g.indexer_id.as_deref(),
        release_title: &g.release_title,
        guid: &g.guid,
        info_hash: g.info_hash.as_deref(),
        info_url: g.info_url.as_deref(),
        size: g.size,
        quality: g.quality.as_deref(),
        quality_name: g
            .quality
            .as_deref()
            .and_then(moss_release::Quality::name_of_key),
        custom_formats: &g.custom_formats,
        languages: &g.languages,
        target: g.target.as_ref(),
        state: &g.state,
        message: g.message.as_deref(),
        other_title: g.title_check == Some(TitleCheck::OtherTitle),
        created_at: g.created_at,
        updated_at: g.updated_at,
        request_id: g.request_id.as_deref(),
    }
}

fn invalid(field: &'static str, got: Got, message: &str) -> Failure {
    Invalid::new(field, Expected::String, got)
        .error(crate::codes::INVALID_GRAB, message)
        .into()
}

fn opt(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl GrabBody {
    fn check(self) -> Result<GrabRequest, Failure> {
        let title = self.title.trim().to_string();
        if title.is_empty() {
            return Err(invalid("title", Got::Missing, "title is required"));
        }
        if title.chars().count() > 500 {
            return Err(invalid(
                "title",
                Got::TooLong,
                "title has at most 500 characters",
            ));
        }
        let protocol = match self.protocol.trim() {
            "usenet" => Protocol::Usenet,
            "torrent" => Protocol::Torrent,
            other => {
                let got = if other.is_empty() {
                    Got::Missing
                } else {
                    Got::Unknown
                };
                return Err(Invalid::new("protocol", Expected::OneOf, got)
                    .allowed(["usenet", "torrent"])
                    .error(
                        crate::codes::INVALID_GRAB,
                        "protocol must be usenet or torrent",
                    )
                    .into());
            }
        };
        let download_url = opt(self.download_url);
        let magnet_url = opt(self.magnet_url);
        if download_url.is_none() && magnet_url.is_none() {
            return Err(invalid(
                "download_url",
                Got::Missing,
                "a grab needs a download_url or a magnet_url",
            ));
        }
        if let Some(url) = &download_url {
            if !(url.starts_with("http://")
                || url.starts_with("https://")
                || url.starts_with("magnet:"))
            {
                return Err(invalid(
                    "download_url",
                    Got::Malformed,
                    "download_url must be http, https or magnet",
                ));
            }
        }
        if let Some(m) = &magnet_url {
            if !m.starts_with("magnet:") || protocol != Protocol::Torrent {
                return Err(invalid(
                    "magnet_url",
                    Got::Malformed,
                    "magnet_url must be a magnet link of a torrent",
                ));
            }
        }
        let target = match self.target {
            None | Some(serde_json::Value::Null) => None,
            Some(raw) => {
                let target: Target = serde_json::from_value(raw).map_err(|e| {
                    Failure::from(
                        Invalid::new("target", Expected::Object, Got::Invalid).error(
                            crate::codes::INVALID_GRAB,
                            format!("target is not valid: {e}"),
                        ),
                    )
                })?;
                if target.library_id().trim().is_empty() {
                    return Err(invalid("target", Got::Missing, "target needs a library_id"));
                }
                Some(serde_json::to_value(&target).expect("a target is JSON"))
            }
        };
        if self.custom_formats.len() > MAX_FORMATS {
            return Err(Invalid::new("custom_formats", Expected::List, Got::TooLong)
                .max(MAX_FORMATS)
                .error(
                    crate::codes::INVALID_GRAB,
                    format!("custom_formats has at most {MAX_FORMATS} items"),
                )
                .into());
        }
        let mut custom_formats = Vec::with_capacity(self.custom_formats.len());
        for f in self.custom_formats {
            let name = f.name.trim().to_string();
            if name.is_empty() {
                return Err(invalid(
                    "custom_formats",
                    Got::Missing,
                    "each custom format needs a name",
                ));
            }
            if name.chars().count() > MAX_FORMAT_NAME {
                return Err(invalid(
                    "custom_formats",
                    Got::TooLong,
                    "a custom format name has at most 200 characters",
                ));
            }
            custom_formats.push(MatchedFormat {
                name,
                score: f.score,
            });
        }
        if self.languages.len() > MAX_LANGUAGES {
            return Err(Invalid::new("languages", Expected::List, Got::TooLong)
                .max(MAX_LANGUAGES)
                .error(
                    crate::codes::INVALID_GRAB,
                    format!("languages has at most {MAX_LANGUAGES} items"),
                )
                .into());
        }
        let mut languages: Vec<String> = Vec::with_capacity(self.languages.len());
        for l in &self.languages {
            let Some(known) = LANGUAGES.iter().find(|k| k.eq_ignore_ascii_case(l.trim())) else {
                return Err(Invalid::new("languages", Expected::OneOf, Got::Unknown)
                    .allowed(LANGUAGES.iter().copied())
                    .error(
                        crate::codes::INVALID_GRAB,
                        format!("{l:?} is not a known language"),
                    )
                    .into());
            };
            if !languages.iter().any(|o| o == known) {
                languages.push(known.to_string());
            }
        }
        let guid = opt(Some(self.guid))
            .or_else(|| download_url.clone())
            .or_else(|| magnet_url.clone())
            .unwrap_or_default();
        Ok(GrabRequest {
            indexer_id: opt(self.indexer_id),
            title,
            guid,
            protocol,
            download_url,
            magnet_url,
            info_hash: opt(self.info_hash).map(|h| h.to_ascii_lowercase()),
            // A link that is not http or https is dropped, not refused: it
            // only labels the grab.
            info_url: self.info_url.as_deref().and_then(page_url),
            size: self.size,
            quality: opt(self.quality),
            custom_formats,
            languages,
            target,
        })
    }
}

pub(super) async fn create_grab(
    State(h): State<Arc<Handler>>,
    request: Request,
) -> Result<Response, Failure> {
    let body: GrabBody = api::decode_json(request).await?;
    let req = body.check()?;
    match h.grabber.grab_as(&req, true).await {
        // A grab made now kept its client's name now.
        Ok(record) => Ok(api::write_json(
            StatusCode::CREATED,
            &grab_view(&record, &ClientNames::default()),
        )),
        Err(e) => Err(grab_failure(e, req.protocol)),
    }
}
