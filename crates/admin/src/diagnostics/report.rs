//! The troubleshooting report: one text file built from the stored log, the
//! job log, the tail of `moss.log` and system facts. Every part is scrubbed
//! again before it leaves, and user-controlled text sits in fenced blocks.

use std::fmt::Write as _;

use serde::Serialize;

use moss_jobs::tasks::{Job, LogLine};
use moss_platform::logs::{self, escape_into, read::StoredRow, scrub};
use moss_platform::timestamp::Timestamp;

/// Lines of `moss.log` the report takes from its end.
pub const FILE_TAIL_LINES: usize = 2000;
/// Bytes of `moss.log` the report reads from its end.
pub const FILE_TAIL_BYTES: u64 = 512 * 1024;
/// Stored rows the report takes per request or job.
pub const MAX_ROWS: i64 = 500;
/// Job log lines the report takes.
pub const MAX_JOB_LINES: i64 = 500;

/// One part of the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    /// A stable id: `summary`, `request_log`, `job`, `job_log`, `job_app_log`,
    /// `file_tail` or `system`.
    pub id: &'static str,
    /// The heading.
    pub title: &'static str,
    /// The text, scrubbed.
    pub body: String,
    /// A note under the heading, such as "120 earlier lines were trimmed".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The whole report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The request the report is about, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// The job the report is about, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    /// When it was built.
    pub generated_at: Timestamp,
    /// The parts, in order.
    pub sections: Vec<Section>,
}

/// Sections trimmed first when the text must fit a size, least useful first.
const TRIM_ORDER: [&str; 4] = ["file_tail", "job_app_log", "job_log", "request_log"];

impl Report {
    /// The report as one Markdown text file.
    pub fn text(&self) -> String {
        let mut out = String::new();
        out.push_str("# kownip troubleshooting report\n\n");
        let _ = writeln!(out, "Generated: {}", self.generated_at.rfc3339());
        if let Some(id) = &self.request_id {
            let _ = writeln!(out, "Request id: `{}`", inline(id));
        }
        if let Some(id) = &self.job_id {
            let _ = writeln!(out, "Job id: `{}`", inline(id));
        }
        for section in &self.sections {
            let _ = write!(out, "\n## {}\n\n", section.title);
            if let Some(note) = &section.note {
                let _ = write!(out, "{note}\n\n");
            }
            let fence = fence_for(&section.body);
            let _ = write!(out, "{fence}text\n{}", section.body);
            if !section.body.ends_with('\n') {
                out.push('\n');
            }
            let _ = writeln!(out, "{fence}");
        }
        out
    }

    /// [`Report::text`] cut to at most `max_bytes`: the oldest lines of the
    /// log sections go first, with a note in each section that lost lines.
    pub fn text_within(&self, max_bytes: usize) -> String {
        let mut report = self.clone();
        let mut text = report.text();
        for id in TRIM_ORDER {
            if text.len() <= max_bytes {
                break;
            }
            let over = text.len() - max_bytes;
            if let Some(section) = report.sections.iter_mut().find(|s| s.id == id) {
                let cut = trim_front(&mut section.body, over + 64);
                if cut > 0 {
                    let note = format!("{cut} earlier lines were cut to fit the size limit.");
                    section.note = Some(match section.note.take() {
                        Some(old) => format!("{old} {note}"),
                        None => note,
                    });
                }
            }
            text = report.text();
        }
        if text.len() > max_bytes {
            let mut end = max_bytes;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        text
    }
}

/// Drops whole lines from the front of `body` until at least `bytes` are
/// gone. Returns the lines dropped.
fn trim_front(body: &mut String, bytes: usize) -> usize {
    let mut cut = 0;
    let mut lines = 0;
    for line in body.split_inclusive('\n') {
        if cut >= bytes {
            break;
        }
        cut += line.len();
        lines += 1;
    }
    body.replace_range(..cut.min(body.len()), "");
    lines
}

/// A fence longer than any run of backticks in `body`, so the body cannot
/// close it.
fn fence_for(body: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in body.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat((longest + 1).max(3))
}

/// Text for inline code: no backticks, no control characters.
fn inline(text: &str) -> String {
    let mut out = String::new();
    escape_into(&mut out, &text.replace('`', "'"));
    out
}

/// Scrubs `text` and puts `~` in place of the home folder.
pub fn clean(text: &str, home: Option<&str>) -> String {
    let scrubbed = scrub::scrub(text).into_owned();
    match home.filter(|h| h.len() > 1) {
        Some(home) => scrubbed.replace(home, "~"),
        None => scrubbed,
    }
}

/// Stored rows as text lines: time, level, request id, target, message, ids
/// and fields. One row is one line.
pub fn rows_text(rows: &[StoredRow]) -> String {
    let mut out = String::new();
    for row in rows {
        out.push_str(&Timestamp(row.at).rfc3339_millis());
        let _ = write!(
            out,
            " {:<5} [{}] {}: ",
            logs::level_name(row.level),
            row.request_id.as_deref().unwrap_or("-"),
            row.target
        );
        escape_into(&mut out, &row.message);
        let ids = [
            ("user_id", &row.user_id),
            ("job", &row.job_id),
            ("task", &row.task_id),
        ];
        for (key, value) in ids {
            if let Some(value) = value {
                let _ = write!(out, " {key}=");
                escape_into(&mut out, value);
            }
        }
        if let Some(serde_json::Value::Object(fields)) = &row.fields {
            for (key, value) in fields {
                let _ = write!(out, " {key}=");
                match value {
                    serde_json::Value::String(text) => escape_into(&mut out, text),
                    other => escape_into(&mut out, &other.to_string()),
                }
            }
        }
        out.push('\n');
    }
    out
}

/// Job log lines as text.
pub fn job_lines_text(lines: &[LogLine]) -> String {
    let mut out = String::new();
    for line in lines {
        let _ = write!(
            out,
            "{} {:<5} #{} ",
            line.at.rfc3339_millis(),
            line.level.to_uppercase(),
            line.seq
        );
        escape_into(&mut out, &line.message);
        if let Some(attrs) = &line.attrs {
            out.push(' ');
            escape_into(&mut out, &attrs.to_string());
        }
        out.push('\n');
    }
    out
}

/// The job's facts as text.
pub fn job_text(job: &Job) -> String {
    let mut out = String::new();
    let mut put = |key: &str, value: &str| {
        let _ = write!(out, "{key}: ");
        escape_into(&mut out, value);
        out.push('\n');
    };
    put("id", &job.id);
    put("kind", &job.kind);
    put("key", &job.key);
    put("state", job.state.as_str());
    put("created_by", &job.created_by);
    put("created_at", &job.created_at.rfc3339());
    if !job.started_at.is_zero() {
        put("started_at", &job.started_at.rfc3339());
    }
    if !job.finished_at.is_zero() {
        put("finished_at", &job.finished_at.rfc3339());
    }
    put(
        "tasks",
        &format!(
            "{} total, {} done, {} failed",
            job.tasks_total, job.tasks_done, job.tasks_failed
        ),
    );
    if !job.error.is_empty() {
        put("error", &job.error);
    }
    if let Some(warnings) = &job.warnings {
        put("warnings", &warnings.to_string());
    }
    out
}

/// The request line of a request: what it was and how it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RequestLine {
    /// The HTTP method.
    pub method: String,
    /// The path, without the query.
    pub path: String,
    /// The status sent.
    pub status: String,
    /// The error code sent, if any.
    pub code: Option<String>,
    /// How long it took.
    pub duration_ms: String,
    /// Who made it.
    pub user_id: Option<String>,
}

/// The `api request` line among a request's rows.
pub fn request_line(rows: &[StoredRow]) -> Option<RequestLine> {
    let row = rows.iter().find(|row| row.message == "api request")?;
    let field = |name: &str| {
        row.fields.as_ref().and_then(|f| f.get(name)).map(|v| {
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string())
        })
    };
    Some(RequestLine {
        method: field("method").unwrap_or_default(),
        path: field("path").unwrap_or_default(),
        status: field("status").unwrap_or_default(),
        code: field("code").filter(|c| !c.is_empty()),
        duration_ms: field("duration_ms").unwrap_or_default(),
        user_id: row.user_id.clone(),
    })
}

/// The summary: what the request did and the first error it logged.
pub fn summary_text(request_rows: &[StoredRow], job: Option<&Job>) -> String {
    let mut out = String::new();
    if let Some(request) = request_line(request_rows) {
        let mut line = format!(
            "request: {} {} -> {}",
            request.method, request.path, request.status
        );
        if let Some(code) = &request.code {
            let _ = write!(line, " {code}");
        }
        let _ = write!(line, " in {} ms", request.duration_ms);
        if let Some(user) = &request.user_id {
            let _ = write!(line, " (user {user})");
        }
        escape_into(&mut out, &line);
        out.push('\n');
    } else if !request_rows.is_empty() {
        out.push_str("request: no request line is stored\n");
    }
    if let Some(row) = request_rows.iter().find(|row| row.level >= 4) {
        out.push_str("first error: ");
        escape_into(&mut out, &row.message);
        if let Some(serde_json::Value::Object(fields)) = &row.fields {
            if let Some(error) = fields.get("error").and_then(|v| v.as_str()) {
                out.push_str(": ");
                escape_into(&mut out, error);
            }
        }
        out.push('\n');
    }
    if let Some(job) = job {
        let _ = write!(out, "job: {} {} ", job.kind, job.state.as_str());
        escape_into(&mut out, &job.id);
        out.push('\n');
        if !job.error.is_empty() {
            out.push_str("job error: ");
            escape_into(&mut out, &job.error);
            out.push('\n');
        }
    }
    if out.is_empty() {
        out.push_str("nothing is stored for this request or job\n");
    }
    out
}
