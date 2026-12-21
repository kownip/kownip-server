//! `/sabnzbd/api`: SABnzbd's API over the mock's jobs, in its JSON.

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::Json;
use http::{header, HeaderMap, StatusCode, Uri};
use serde_json::{json, Value};

use super::job::{Job, JobState};
use super::{nzb, Inner, Sabnzbd, URL_BASE, VERSION};

/// The router serving the API at `/sabnzbd/api`.
pub fn router(state: Sabnzbd) -> axum::Router {
    axum::Router::new()
        .route(&format!("{URL_BASE}/api"), any(api))
        .with_state(state)
}

/// The request's parameters: the query, then the form's fields (the query
/// wins), and an uploaded file.
#[derive(Default)]
struct Params {
    values: HashMap<String, String>,
    file: Option<(Option<String>, Vec<u8>)>,
}

impl Params {
    fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn text(&self, name: &str) -> &str {
        self.get(name).unwrap_or("").trim()
    }

    fn list(&self, name: &str) -> Vec<String> {
        self.text(name)
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn number(&self, name: &str) -> usize {
        self.text(name).parse().unwrap_or(0)
    }
}

fn query(text: &str) -> impl Iterator<Item = (String, String)> + '_ {
    url::form_urlencoded::parse(text.as_bytes()).into_owned()
}

async fn read_params(uri: &Uri, headers: &HeaderMap, body: Body) -> Result<Params, String> {
    let mut params = Params::default();
    for (k, v) in query(uri.query().unwrap_or("")) {
        params.values.entry(k).or_insert(v);
    }
    let kind = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let essence = kind.split(';').next().unwrap_or("").trim();
    if essence.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
        let bytes = axum::body::to_bytes(body, 1 << 20)
            .await
            .map_err(|e| e.to_string())?;
        for (k, v) in query(&String::from_utf8_lossy(&bytes)) {
            params.values.entry(k).or_insert(v);
        }
    } else if essence.eq_ignore_ascii_case("multipart/form-data") {
        let boundary = multer::parse_boundary(kind).map_err(|e| e.to_string())?;
        let mut parts = multer::Multipart::new(body.into_data_stream(), boundary);
        while let Some(field) = parts.next_field().await.map_err(|e| e.to_string())? {
            let name = field.name().unwrap_or("").to_string();
            let file_name = field.file_name().map(str::to_string);
            let bytes = field.bytes().await.map_err(|e| e.to_string())?;
            if (name == "name" || name == "nzbfile") && (file_name.is_some() || bytes.len() > 256) {
                params.file = Some((file_name, bytes.to_vec()));
            } else {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                params.values.entry(name).or_insert(text);
            }
        }
    }
    Ok(params)
}

/// SABnzbd's answer for a refused key: `403` with plain text.
fn forbidden(message: &str) -> Response {
    (
        StatusCode::FORBIDDEN,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        message.to_string(),
    )
        .into_response()
}

/// SABnzbd's JSON error (`report(error)`).
fn error(message: &str) -> Response {
    Json(json!({"status": false, "error": message})).into_response()
}

async fn api(State(sab): State<Sabnzbd>, uri: Uri, headers: HeaderMap, body: Body) -> Response {
    let params = match read_params(&uri, &headers, body).await {
        Ok(p) => p,
        Err(e) => return error(&e),
    };
    let mode = params.text("mode").to_string();
    if !matches!(mode.as_str(), "version" | "auth") {
        match params.get("apikey") {
            None | Some("") => return forbidden("API Key Required"),
            Some(key) if key != sab.fixed.api_key => return forbidden("API Key Incorrect"),
            Some(_) => {}
        }
    }
    match mode.as_str() {
        "version" => Json(json!({"version": VERSION})).into_response(),
        "auth" => Json(json!({"auth": "apikey"})).into_response(),
        "get_config" => Json(config(&sab, &params)).into_response(),
        "get_cats" => {
            let names: Vec<&str> = sab
                .fixed
                .categories
                .iter()
                .map(|c| c.name.as_str())
                .collect();
            Json(json!({"categories": names})).into_response()
        }
        "addurl" => add_url(&sab, &params).await,
        "addfile" => add_file(&sab, &params).await,
        "queue" => match params.text("name") {
            "" => Json(queue(&sab, &*sab.settled().await, &params)).into_response(),
            "delete" => delete_queued(&sab, &params).await,
            "pause" => pause_jobs(&sab, &params, true).await,
            "resume" => pause_jobs(&sab, &params, false).await,
            _ => error("not implemented"),
        },
        "history" => match params.text("name") {
            "" => Json(history(&sab, &*sab.settled().await, &params)).into_response(),
            "delete" => delete_finished(&sab, &params).await,
            _ => error("not implemented"),
        },
        "pause" => pause_queue(&sab, true).await,
        "resume" => pause_queue(&sab, false).await,
        "change_cat" => change_category(&sab, &params).await,
        "status" | "fullstatus" => Json(status(&sab, &*sab.settled().await)).into_response(),
        _ => error("not implemented"),
    }
}

/// `get_config`, all of it or one `section` (and in `misc` one `keyword`).
fn config(sab: &Sabnzbd, params: &Params) -> Value {
    let categories: Vec<Value> = sab
        .fixed
        .categories
        .iter()
        .enumerate()
        .map(|(order, c)| {
            json!({
                "name": c.name, "order": order, "pp": "3", "script": "None", "dir": c.dir,
                "newzbin": "", "priority": if c.name == "*" { 0 } else { -100 },
            })
        })
        .collect();
    let complete = sab.fixed.complete_dir.to_string_lossy();
    let mut config = json!({
        "misc": {
            "complete_dir": complete,
            "download_dir": sab.fixed.complete_dir.join("incomplete").to_string_lossy(),
            "api_key": sab.fixed.api_key,
            "pre_check": false,
            "enable_tv_sorting": false,
            "enable_movie_sorting": false,
            "enable_date_sorting": false,
            "history_retention": "",
        },
        "categories": categories,
        "servers": [],
        "sorters": [],
    });
    let section = params.text("section");
    if !section.is_empty() {
        let found = config[section].take();
        let keyword = params.text("keyword");
        config = if !keyword.is_empty() && found.is_object() {
            json!({section: {keyword: found[keyword]}})
        } else {
            json!({section: found})
        };
    }
    json!({"config": config})
}

/// `bytes` with a unit, as SABnzbd writes it (`1.2 G`).
fn units(bytes: f64) -> String {
    const UNITS: [&str; 6] = ["", "K", "M", "G", "T", "P"];
    let (mut value, mut unit) = (bytes.max(0.0), 0);
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 | 1 => format!("{value:.0} {}", UNITS[unit]),
        _ => format!("{value:.1} {}", UNITS[unit]),
    }
    .trim_end()
    .to_string()
}

fn mib(bytes: f64) -> String {
    format!("{:.2}", bytes.max(0.0) / (1024.0 * 1024.0))
}

/// `[days:]hours:minutes:seconds`.
fn time_left(left: u64) -> String {
    let (days, hours) = (left / 86400, left / 3600 % 24);
    let (minutes, seconds) = (left / 60 % 60, left % 60);
    match days {
        0 => format!("{hours}:{minutes:02}:{seconds:02}"),
        _ => format!("{days}:{hours:02}:{minutes:02}:{seconds:02}"),
    }
}

/// Which jobs a list asks for: `cat`, `nzo_ids`, `search`, `status`.
fn takes(params: &Params, job: &Job, state: JobState) -> bool {
    let one_of = |wanted: Vec<String>, it: &str| {
        wanted.is_empty() || wanted.iter().any(|w| w.eq_ignore_ascii_case(it))
    };
    one_of(params.list("cat"), &job.category)
        && one_of(params.list("nzo_ids"), &job.nzo_id)
        && one_of(params.list("status"), state.word())
        && job
            .name
            .to_lowercase()
            .contains(&params.text("search").to_lowercase())
}

/// The `start` and `limit` (0: all) page of `items`.
fn page<T>(params: &Params, items: Vec<T>) -> Vec<T> {
    let limit = match params.number("limit") {
        0 => usize::MAX,
        n => n,
    };
    items
        .into_iter()
        .skip(params.number("start"))
        .take(limit)
        .collect()
}

/// The fields the queue and the status share.
fn totals(sab: &Sabnzbd, inner: &Inner) -> serde_json::Map<String, Value> {
    let now = sab.now();
    let speed: f64 = inner
        .jobs
        .iter()
        .map(|j| j.speed(now, inner.queue_paused))
        .sum();
    let status = match (inner.queue_paused, speed > 0.0) {
        (true, _) => "Paused",
        (false, true) => "Downloading",
        (false, false) => "Idle",
    };
    let fields = json!({
        "version": VERSION,
        "paused": inner.queue_paused,
        "paused_all": false,
        "pause_int": "0",
        "status": status,
        "kbpersec": format!("{:.2}", speed / 1024.0),
        "speed": units(speed),
        "speedlimit": "100",
        "speedlimit_abs": "",
        "have_warnings": "0",
        "diskspace1": "1000.00",
        "diskspace2": "1000.00",
        "diskspacetotal1": "2000.00",
        "diskspacetotal2": "2000.00",
        "cache_art": "0",
        "cache_size": "0 B",
        "finishaction": null,
        "quota": "0 ",
        "have_quota": false,
    });
    match fields {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    }
}

/// `queue`.
fn queue(sab: &Sabnzbd, inner: &Inner, params: &Params) -> Value {
    let now = sab.now();
    let queued: Vec<(&Job, JobState)> = inner
        .jobs
        .iter()
        .map(|j| (j, j.state(now)))
        .filter(|(_, s)| s.in_queue())
        .collect();
    let all = queued.len();
    let found: Vec<(&Job, JobState)> = queued
        .into_iter()
        .filter(|(j, s)| takes(params, j, *s))
        .collect();
    let (total, left) = found.iter().fold((0.0, 0.0), |(t, l), (j, _)| {
        let size = j.plan.size as f64;
        (t + size, l + size - j.done_bytes(now) as f64)
    });
    let count = found.len();
    let slots: Vec<Value> = page(params, found.into_iter().enumerate().collect())
        .into_iter()
        .map(|(index, (job, state))| {
            let size = job.plan.size as f64;
            let done = job.done_bytes(now) as f64;
            let speed = job.speed(now, inner.queue_paused);
            let left = size - done;
            let percentage = if size > 0.0 && done > 0.0 {
                (done / size * 100.0) as u64
            } else {
                0
            };
            let status = match state {
                // A job that downloads while the queue is paused shows the
                // state it had, as in SABnzbd.
                JobState::Downloading if inner.queue_paused => "Queued",
                s => s.word(),
            };
            json!({
                "index": index,
                "nzo_id": job.nzo_id,
                "status": status,
                "filename": job.name,
                "cat": job.category,
                "priority": "Normal",
                "script": "None",
                "unpackopts": "3",
                "labels": [],
                "password": "",
                "mb": mib(size),
                "mbleft": mib(left),
                "mbmissing": "0.00",
                "size": format!("{}B", units(size)),
                "sizeleft": format!("{}B", units(left)),
                "percentage": percentage.to_string(),
                "timeleft": time_left(if speed > 0.0 { (left / speed).ceil() as u64 } else { 0 }),
                "avg_age": "1d",
                "time_added": job.added_unix,
                "direct_unpack": null,
            })
        })
        .collect();
    let speed: f64 = inner
        .jobs
        .iter()
        .map(|j| j.speed(now, inner.queue_paused))
        .sum();
    let mut queue = totals(sab, inner);
    let start = params.number("start");
    let limit = params.number("limit");
    queue.extend([
        ("mb".to_string(), json!(mib(total))),
        ("mbleft".into(), json!(mib(left))),
        ("size".into(), json!(format!("{}B", units(total)))),
        ("sizeleft".into(), json!(format!("{}B", units(left)))),
        (
            "timeleft".into(),
            json!(time_left(if speed > 0.0 {
                (left / speed).ceil() as u64
            } else {
                0
            })),
        ),
        ("noofslots_total".into(), json!(all)),
        ("noofslots".into(), json!(count)),
        ("start".into(), json!(start)),
        ("limit".into(), json!(limit)),
        ("finish".into(), json!(start.saturating_add(limit))),
        ("slots".into(), json!(slots)),
    ]);
    json!({"queue": queue})
}

/// `history`: post-processing first, then the finished jobs, newest first.
fn history(sab: &Sabnzbd, inner: &Inner, params: &Params) -> Value {
    let now = sab.now();
    let mut found: Vec<(&Job, JobState)> = inner
        .jobs
        .iter()
        .rev()
        .map(|j| (j, j.state(now)))
        .filter(|(j, s)| !s.in_queue() && takes(params, j, *s))
        .collect();
    let finished = |job: &Job| inner.finished.get(&job.nzo_id).copied();
    // Stable: jobs that finished at the same second stay newest first.
    found.sort_by_key(|(j, _)| std::cmp::Reverse(finished(j).unwrap_or(u64::MAX)));
    let count = found.len();
    let post = found
        .iter()
        .filter(|(_, s)| !matches!(s, JobState::Completed | JobState::Failed))
        .count();
    let slots: Vec<Value> = page(params, found)
        .into_iter()
        .map(|(job, state)| {
            let size = job.done_bytes(now);
            let completed = finished(job).unwrap_or(0);
            let storage = match (state, &job.storage) {
                (JobState::Completed, Some(dir)) => dir.to_string_lossy().into_owned(),
                _ => String::new(),
            };
            json!({
                "nzo_id": job.nzo_id,
                "status": state.word(),
                "name": job.name,
                "nzb_name": format!("{}.nzb", job.name),
                "category": job.category,
                "pp": "D",
                "script": "None",
                "report": "",
                "url": "",
                "storage": storage,
                "path": "",
                "script_line": "",
                "download_time": completed.saturating_sub(job.added_unix),
                "postproc_time": 0,
                "stage_log": [],
                "downloaded": size,
                "bytes": size,
                "size": format!("{}B", units(size as f64)),
                "completed": completed,
                "time_added": job.added_unix,
                "fail_message": job.fail_message_at(now).unwrap_or_default(),
                "url_info": "",
                "action_line": "",
                "md5sum": "",
                "password": "",
                "duplicate_key": "",
                "loaded": false,
                "retry": 0,
                "archive": false,
            })
        })
        .collect();
    json!({"history": {
        "version": VERSION,
        "noofslots": count,
        "ppslots": post,
        "day_size": "0 B",
        "week_size": "0 B",
        "month_size": "0 B",
        "total_size": "0 B",
        "last_history_update": sab.unix_now(),
        "slots": slots,
    }})
}

/// `status` and `fullstatus`.
fn status(sab: &Sabnzbd, inner: &Inner) -> Value {
    let mut fields = totals(sab, inner);
    let complete = sab.fixed.complete_dir.to_string_lossy().into_owned();
    fields.extend([
        ("completedir".to_string(), json!(complete)),
        (
            "downloaddir".into(),
            json!(sab.fixed.complete_dir.join("incomplete").to_string_lossy()),
        ),
        ("loglevel".into(), json!("1")),
        ("uptime".into(), json!(units(0.0))),
        ("servers".into(), json!([])),
        ("warnings".into(), json!([])),
    ]);
    json!({"status": fields})
}

/// The job name: the NZB's own, else `nzbname`, else `fallback`.
fn job_name(read: Option<&nzb::Nzb>, params: &Params, fallback: Option<String>) -> String {
    read.and_then(|n| n.name.clone())
        .or_else(|| Some(params.text("nzbname").to_string()).filter(|n| !n.is_empty()))
        .or(fallback)
        .unwrap_or_else(|| "unknown".to_string())
}

/// `addurl`: fetches the NZB, then adds the job (a job that failed, when
/// the NZB could not be fetched or read, as in SABnzbd).
async fn add_url(sab: &Sabnzbd, params: &Params) -> Response {
    let url = params.text("name");
    if url.is_empty() {
        return error("expects one parameter");
    }
    let fetched: Result<(Vec<u8>, Option<String>), String> = async {
        let response = sab
            .fixed
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!("Server returned {}", response.status().as_u16()));
        }
        let named = response
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(nzb::disposition_name);
        let bytes = response.bytes().await.map_err(|e| e.to_string())?;
        Ok((bytes.to_vec(), named))
    }
    .await;
    let from_url = nzb::name_of_url(url);
    let category = params.get("cat");
    let paused = params.text("priority") == "-2";
    let id = match fetched {
        Ok((bytes, named)) => match nzb::read(&bytes) {
            Ok(read) => {
                let name = job_name(Some(&read), params, named.or(from_url));
                let mut inner = sab.inner.lock().await;
                sab.add(&mut inner, name, category, read.size, paused)
            }
            Err(_) => {
                let name = job_name(None, params, named.or(from_url));
                let mut inner = sab.inner.lock().await;
                sab.add_failed(
                    &mut inner,
                    name,
                    category,
                    "URL Fetching failed; Unusable NZB file".into(),
                )
            }
        },
        Err(reason) => {
            let name = job_name(None, params, from_url);
            let mut inner = sab.inner.lock().await;
            sab.add_failed(
                &mut inner,
                name,
                category,
                format!("URL Fetching failed; {reason}"),
            )
        }
    };
    Json(json!({"status": true, "nzo_ids": [id]})).into_response()
}

/// `addfile`: a file that is no NZB is refused, with no job.
async fn add_file(sab: &Sabnzbd, params: &Params) -> Response {
    let Some((file_name, bytes)) = &params.file else {
        return error("expects one parameter");
    };
    let Ok(read) = nzb::read(bytes) else {
        return Json(json!({"status": false, "nzo_ids": []})).into_response();
    };
    let name = job_name(
        Some(&read),
        params,
        file_name.as_deref().and_then(nzb::without_nzb),
    );
    let mut inner = sab.inner.lock().await;
    let id = sab.add(
        &mut inner,
        name,
        params.get("cat"),
        read.size,
        params.text("priority") == "-2",
    );
    Json(json!({"status": true, "nzo_ids": [id]})).into_response()
}

/// Whether `job` is one that `value` (ids, or `all`) names.
fn named(value: &[String], job: &Job, search: &str) -> bool {
    match value.first() {
        Some(w) if w.eq_ignore_ascii_case("all") => job.name.to_lowercase().contains(search),
        _ => value.contains(&job.nzo_id),
    }
}

/// `queue&name=delete`: `{"status": <any removed>, "nzo_ids": [...]}`; an
/// id that is not in the queue (a finished job) is not removed.
async fn delete_queued(sab: &Sabnzbd, params: &Params) -> Response {
    let value = params.list("value");
    if value.is_empty() {
        return error("expects one parameter");
    }
    let search = params.text("search").to_lowercase();
    let mut inner = sab.settled().await;
    let now = sab.now();
    let mut removed = Vec::new();
    inner.jobs.retain(|job| {
        let hit = job.state(now).in_queue() && named(&value, job, &search);
        if hit {
            removed.push(job.nzo_id.clone());
        }
        !hit
    });
    inner.deleted += removed.len() as u64;
    Json(json!({"status": !removed.is_empty(), "nzo_ids": removed})).into_response()
}

/// `history&name=delete`: ids, or `all`, `completed`, `failed`. As in
/// SABnzbd the answer is `{"status": true}`, an id that is not there
/// included, and a completed job's files stay.
async fn delete_finished(sab: &Sabnzbd, params: &Params) -> Response {
    let value = params.list("value");
    if value.is_empty() {
        return error("expects one parameter");
    }
    let search = params.text("search").to_lowercase();
    let mut inner = sab.settled().await;
    let now = sab.now();
    let special = value
        .first()
        .map(|v| v.to_ascii_lowercase())
        .filter(|v| v == "completed" || v == "failed");
    let before = inner.jobs.len();
    inner.jobs.retain(|job| {
        let state = job.state(now);
        if state.in_queue() {
            return true;
        }
        let hit = match &special {
            Some(word) => {
                state.word().eq_ignore_ascii_case(word) && job.name.to_lowercase().contains(&search)
            }
            None => named(&value, job, &search),
        };
        !hit
    });
    let removed = (before - inner.jobs.len()) as u64;
    inner.deleted += removed;
    Json(json!({"status": true})).into_response()
}

/// `queue&name=pause` and `resume`: the queued jobs in `value`.
async fn pause_jobs(sab: &Sabnzbd, params: &Params, pause: bool) -> Response {
    let value = params.list("value");
    if value.is_empty() {
        return error("expects one parameter");
    }
    let mut inner = sab.settled().await;
    let now = sab.now();
    let queue_paused = inner.queue_paused;
    let mut handled = Vec::new();
    for job in inner.jobs.iter_mut() {
        if job.state(now).in_queue() && named(&value, job, "") {
            job.settle(now, queue_paused);
            job.paused = pause;
            job.settle(now, queue_paused);
            handled.push(job.nzo_id.clone());
        }
    }
    Json(json!({"status": !handled.is_empty(), "nzo_ids": handled})).into_response()
}

/// `pause` and `resume`: the whole queue.
async fn pause_queue(sab: &Sabnzbd, pause: bool) -> Response {
    let mut inner = sab.settled().await;
    let now = sab.now();
    let was = inner.queue_paused;
    for job in inner.jobs.iter_mut() {
        job.settle(now, was);
    }
    inner.queue_paused = pause;
    for job in inner.jobs.iter_mut() {
        job.settle(now, pause);
    }
    Json(json!({"status": true})).into_response()
}

/// `change_cat`: `value` the job, `value2` the category.
async fn change_category(sab: &Sabnzbd, params: &Params) -> Response {
    let id = params.text("value").to_string();
    let category = sab.category_of(params.get("value2"));
    let mut inner = sab.settled().await;
    let mut changed = false;
    for job in inner.jobs.iter_mut().filter(|j| j.nzo_id == id) {
        job.category = category.clone();
        changed = true;
    }
    Json(json!({"status": changed})).into_response()
}
