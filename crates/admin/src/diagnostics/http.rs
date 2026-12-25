//! The admin diagnostics routes:
//!
//! - `GET /api/v1/admin/logs`: stored rows, newest first, with filters.
//! - `GET /api/v1/admin/logs/status`: size, retention, counters, debug window.
//! - `GET /api/v1/admin/logs/files` and `.../files/{name}`: the text log.
//! - `GET /api/v1/admin/diagnostics/report`: the troubleshooting report.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::response::Response;
use http::{header, HeaderValue, StatusCode};
use serde::Serialize;

use moss_platform::api::{self, ErrorCode, Expected, Failure, Got, Invalid, Level, Query};
use moss_platform::logs::{self, read};
use moss_platform::timestamp::Timestamp;

use super::{files, Diagnostics, Report, Target};

/// The default page size of `GET /api/v1/admin/logs`.
pub const DEFAULT_LIMIT: i64 = 100;
/// The most lines `?tail=` takes from a log file.
pub const MAX_TAIL_LINES: i64 = 10_000;
/// The longest request or job id the report accepts.
const MAX_ID: usize = 128;
/// The longest text search.
const MAX_TEXT: usize = 200;

/// Serves the diagnostics routes.
pub struct Handler {
    svc: Arc<Diagnostics>,
}

impl Handler {
    /// A handler over `svc`.
    pub fn new(svc: Arc<Diagnostics>) -> Handler {
        Handler { svc }
    }

    /// Registers the routes, admin only.
    pub fn routes(self, mux: &mut api::Mux) {
        api::routes(mux, Arc::new(self))
            .add("GET /api/v1/admin/logs", Level::Admin, list)
            .add("GET /api/v1/admin/logs/status", Level::Admin, status)
            .add("GET /api/v1/admin/logs/files", Level::Admin, list_files)
            .add(
                "GET /api/v1/admin/logs/files/{name}",
                Level::Admin,
                get_file,
            )
            .add("GET /api/v1/admin/diagnostics/report", Level::Admin, report);
    }
}

async fn list(State(h): State<Arc<Handler>>, request: Request) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let filter = parse_filter(&query)?;
    let limit = filter.limit;
    let read::Page { rows, total } = h.svc.page(filter).await?;
    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|r| r.id.to_string())
    } else {
        None
    };
    Ok(api::write_json(
        StatusCode::OK,
        &LogPage {
            items: rows.iter().map(row_json).collect(),
            next_cursor,
            total,
        },
    ))
}

async fn status(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let status = h.svc.status();
    let policy = status.retention.unwrap_or(logs::Policy {
        max_bytes: 0,
        ages_ms: [0; 3],
    });
    let now = Timestamp::now();
    let body = StatusJson {
        stored: status.db_path.is_some(),
        file: status.log_dir.is_some(),
        used_bytes: h.svc.used_bytes().await,
        max_bytes: policy.max_bytes,
        max_age_seconds: AgesJson {
            low: policy.ages_ms[0] / 1000,
            normal: policy.ages_ms[1] / 1000,
            high: policy.ages_ms[2] / 1000,
        },
        dropped: status.dropped,
        purged: status.purged,
        last_purge: status.last_purge.map(|(at, report)| PurgeJson {
            at,
            by_age: report.by_age,
            by_size: report.by_size,
            used_bytes: report.used_bytes,
        }),
        debug_until: status.debug_until.filter(|u| u.0 > now.0),
    };
    Ok(api::write_json(StatusCode::OK, &body))
}

async fn list_files(State(h): State<Arc<Handler>>) -> Result<Response, Failure> {
    let dir = h.svc.status().log_dir;
    let items = tokio::task::spawn_blocking(move || files(dir.as_deref()))
        .await
        .unwrap_or_default();
    Ok(api::write_json(
        StatusCode::OK,
        &FilesJson {
            items: items
                .into_iter()
                .map(|f| FileJson {
                    name: f.name,
                    size: f.size,
                    modified: f.modified,
                })
                .collect(),
        },
    ))
}

async fn get_file(
    State(h): State<Arc<Handler>>,
    Path(name): Path<String>,
    request: Request,
) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let tail = match query.get("tail").filter(|v| !v.is_empty()) {
        None => None,
        Some(raw) => Some(parse_int(
            raw,
            "tail",
            1,
            MAX_TAIL_LINES,
            api::codes::INVALID_LIMIT,
        )?),
    };
    let download = query.get("download") == Some("1");
    let Some(dir) = h.svc.status().log_dir else {
        return Err(api::not_found("log_file", &name, "log file not found").into());
    };
    // Only names the rotation made are served, so a name cannot hold a
    // path.
    let listed = {
        let dir = dir.clone();
        tokio::task::spawn_blocking(move || files(Some(&dir)))
            .await
            .unwrap_or_default()
    };
    if !listed.iter().any(|f| f.name == name) {
        return Err(api::not_found("log_file", &name, "log file not found").into());
    }
    let path = dir.join(&name);
    let text = tokio::task::spawn_blocking(move || match tail {
        Some(lines) => read::tail_file(&path, lines as usize, 16 * 1024 * 1024),
        None => std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()),
    })
    .await
    .map_err(|e| super::internal(format!("logs: read file: {e}")))?
    .map_err(|e| super::internal(format!("logs: read file: {e}")))?;
    Ok(text_response(text, download.then_some(name.as_str())))
}

async fn report(State(h): State<Arc<Handler>>, request: Request) -> Result<Response, Failure> {
    let query = Query::parse(request.uri().query().unwrap_or_default())?;
    let request_id = parse_id(&query, "request_id")?;
    let job_id = parse_id(&query, "job")?;
    if request_id.is_none() && job_id.is_none() {
        return Err(Invalid::new("request_id", Expected::String, Got::Missing)
            .error(crate::codes::INVALID_REPORT, "pass request_id, job or both")
            .into());
    }
    let report = h.svc.report(&Target { request_id, job_id }).await?;
    if query.get("download") == Some("1") {
        let name = report_file_name(&report);
        return Ok(text_response(report.text(), Some(&name)));
    }
    let text = report.text();
    Ok(api::write_json(
        StatusCode::OK,
        &ReportJson {
            report: &report,
            text,
        },
    ))
}

/// The file name a downloaded report gets.
pub fn report_file_name(report: &Report) -> String {
    let id = report
        .request_id
        .as_deref()
        .or(report.job_id.as_deref())
        .unwrap_or("report");
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(64)
        .collect();
    format!("kownip-report-{safe}.txt")
}

fn text_response(text: String, attachment: Option<&str>) -> Response {
    let mut response = Response::new(Body::from(text));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(name) = attachment {
        if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
            headers.insert(header::CONTENT_DISPOSITION, value);
        }
    }
    response
}

/// The filter from the query: `level`, `priority`, `from`, `to`,
/// `request_id`, `job`, `task`, `q`, `cursor`, `offset`,
/// `limit`.
pub fn parse_filter(query: &Query) -> Result<read::Filter, Failure> {
    let value = |name: &str| query.get(name).filter(|v| !v.is_empty());
    let mut filter = read::Filter {
        limit: DEFAULT_LIMIT,
        ..read::Filter::default()
    };
    if let Some(raw) = value("level") {
        filter.min_level = Some(match raw.to_ascii_lowercase().as_str() {
            "trace" => 0,
            "debug" => 1,
            "info" => 2,
            "warn" => 3,
            "error" => 4,
            _ => {
                return Err(Invalid::new("level", Expected::OneOf, Got::Unknown)
                    .allowed(["trace", "debug", "info", "warn", "error"])
                    .error(crate::codes::INVALID_LEVEL, "level is not a log level")
                    .into())
            }
        });
    }
    if let Some(raw) = value("priority") {
        filter.priority = Some(match raw {
            "low" => logs::priority::LOW,
            "normal" => logs::priority::NORMAL,
            "high" => logs::priority::HIGH,
            _ => {
                return Err(Invalid::new("priority", Expected::OneOf, Got::Unknown)
                    .allowed(["low", "normal", "high"])
                    .error(
                        crate::codes::INVALID_PRIORITY,
                        "priority is not low, normal or high",
                    )
                    .into())
            }
        });
    }
    filter.from_ms = value("from")
        .map(|raw| parse_time(raw, "from"))
        .transpose()?;
    filter.to_ms = value("to").map(|raw| parse_time(raw, "to")).transpose()?;
    filter.request_id = parse_id(query, "request_id")?;
    filter.job_id = parse_id(query, "job")?;
    filter.task_id = parse_id(query, "task")?;
    if let Some(text) = value("q") {
        if text.chars().count() > MAX_TEXT {
            return Err(Invalid::new("q", Expected::String, Got::TooLong)
                .max(MAX_TEXT)
                .error(api::codes::INVALID_QUERY, "q is too long")
                .into());
        }
        // A text search scans rows: it needs a time window.
        if filter.from_ms.is_none() {
            return Err(Invalid::new("from", Expected::Time, Got::Missing)
                .error(crate::codes::INVALID_TIME, "a text search needs from")
                .into());
        }
        filter.text = Some(text.to_string());
    }
    if let Some(raw) = value("cursor") {
        match raw.parse::<i64>() {
            Ok(id) if id > 0 => filter.before_id = Some(id),
            _ => return Err(api::invalid_cursor().into()),
        }
    }
    filter.offset = moss_catalog::browse::parse_offset(query, filter.before_id.is_some())?;
    if let Some(raw) = value("limit") {
        filter.limit = parse_int(raw, "limit", 1, read::MAX_LIMIT, api::codes::INVALID_LIMIT)?;
    }
    Ok(filter)
}

fn parse_time(raw: &str, field: &'static str) -> Result<i64, Failure> {
    Timestamp::parse_rfc3339(raw).map(|t| t.0).ok_or_else(|| {
        Invalid::new(field, Expected::Time, Got::Malformed)
            .error(
                crate::codes::INVALID_TIME,
                format!("{field} is not an RFC 3339 time"),
            )
            .into()
    })
}

fn parse_int(
    raw: &str,
    field: &'static str,
    min: i64,
    max: i64,
    code: ErrorCode,
) -> Result<i64, Failure> {
    match raw.trim().parse::<i64>() {
        Ok(n) if (min..=max).contains(&n) => Ok(n),
        _ => Err(Invalid::new(field, Expected::Integer, Got::of_integer(raw))
            .range(min, max)
            .error(code, format!("{field} must be between {min} and {max}"))
            .into()),
    }
}

/// An id query value: at most 128 plain characters.
fn parse_id(query: &Query, field: &'static str) -> Result<Option<String>, Failure> {
    let Some(raw) = query.get(field).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let plain = raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
    if raw.len() > MAX_ID || !plain {
        return Err(Invalid::new(field, Expected::String, Got::Invalid)
            .max(MAX_ID)
            .error(
                moss_catalog::codes::INVALID_ID,
                format!("{field} is not a valid id"),
            )
            .into());
    }
    Ok(Some(raw.to_string()))
}

#[derive(Serialize)]
struct LogPage {
    items: Vec<RowJson>,
    next_cursor: Option<String>,
    total: i64,
}

/// One stored row on the wire.
#[derive(Serialize)]
struct RowJson {
    id: i64,
    time: Timestamp,
    level: &'static str,
    priority: &'static str,
    target: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fields: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    job_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
}

fn row_json(row: &read::StoredRow) -> RowJson {
    RowJson {
        id: row.id,
        time: Timestamp(row.at),
        level: match row.level {
            0 => "trace",
            1 => "debug",
            2 => "info",
            3 => "warn",
            _ => "error",
        },
        priority: match row.priority {
            0 => "low",
            1 => "normal",
            _ => "high",
        },
        target: row.target.clone(),
        message: row.message.clone(),
        fields: row.fields.clone(),
        request_id: row.request_id.clone(),
        client_request_id: row.client_request_id.clone(),
        user_id: row.user_id.clone(),
        job_id: row.job_id.clone(),
        task_id: row.task_id.clone(),
    }
}

#[derive(Serialize)]
struct StatusJson {
    stored: bool,
    file: bool,
    used_bytes: u64,
    max_bytes: i64,
    max_age_seconds: AgesJson,
    dropped: u64,
    purged: u64,
    last_purge: Option<PurgeJson>,
    debug_until: Option<Timestamp>,
}

#[derive(Serialize)]
struct AgesJson {
    low: i64,
    normal: i64,
    high: i64,
}

#[derive(Serialize)]
struct PurgeJson {
    at: Timestamp,
    by_age: u64,
    by_size: u64,
    used_bytes: u64,
}

#[derive(Serialize)]
struct FilesJson {
    items: Vec<FileJson>,
}

#[derive(Serialize)]
struct FileJson {
    name: String,
    size: u64,
    modified: Timestamp,
}

#[derive(Serialize)]
struct ReportJson<'a> {
    #[serde(flatten)]
    report: &'a Report,
    text: String,
}
