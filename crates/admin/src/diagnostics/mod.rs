//! Diagnostics for admins: the stored log (`GET /api/v1/admin/logs`), its
//! status, the text log files, and the troubleshooting report
//! (`GET /api/v1/admin/diagnostics/report`). The report builder is shared with
//! issues, which store a snapshot of it.

pub mod http;
pub mod report;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::settings::service::Service as Settings;
use moss_jobs::tasks::{self, Job, Scheduler};
use moss_platform::api::{self, Failure};
use moss_platform::config::{SettingType, Source};
use moss_platform::db::Db;
use moss_platform::logging;
use moss_platform::logs::{self, read};
use moss_platform::timestamp::Timestamp;

pub use report::{Report, Section};

/// What the report is about. With neither set the report holds only the end
/// of the log and the system (an issue the browser sent without a request).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    /// A request id.
    pub request_id: Option<String>,
    /// A job id.
    pub job_id: Option<String>,
}

/// Reads the logs and builds reports.
pub struct Diagnostics {
    log: Arc<dyn logging::Handle>,
    db: Db,
    tasks: Option<Arc<Scheduler>>,
    settings: Option<Arc<Settings>>,
    version: String,
    started_at: Timestamp,
    home: Option<String>,
}

impl Diagnostics {
    /// A service over the log handle and the main database.
    pub fn new(
        log: Arc<dyn logging::Handle>,
        db: Db,
        version: String,
        started_at: Timestamp,
    ) -> Self {
        Diagnostics {
            log,
            db,
            tasks: None,
            settings: None,
            version,
            started_at,
            home: std::env::var("HOME").ok().filter(|h| h.len() > 1),
        }
    }

    /// Adds the scheduler, for job facts and job logs.
    pub fn with_tasks(mut self, tasks: Arc<Scheduler>) -> Self {
        self.tasks = Some(tasks);
        self
    }

    /// Adds the settings, for the report's settings list.
    pub fn with_settings(mut self, settings: Arc<Settings>) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Sets the home folder the report shortens to `~`; tests use it.
    pub fn with_home(mut self, home: Option<String>) -> Self {
        self.home = home;
        self
    }

    /// The stored log's status, or an empty one without a pipeline.
    pub fn status(&self) -> logs::Status {
        self.log.status().unwrap_or_default()
    }

    /// `logs.db`, when there is one.
    pub fn db_path(&self) -> Option<PathBuf> {
        self.status().db_path
    }

    /// Reads stored rows off the runtime.
    pub async fn query(&self, filter: read::Filter) -> Result<Vec<read::StoredRow>, Failure> {
        let Some(path) = self.db_path() else {
            return Ok(Vec::new());
        };
        tokio::task::spawn_blocking(move || read::query(&path, &filter))
            .await
            .map_err(|e| internal(format!("logs: read: {e}")))?
            .map_err(|e| internal(format!("logs: read: {e}")))
    }

    /// Reads a page of stored rows and how many the filter matches, off the
    /// runtime.
    pub async fn page(&self, filter: read::Filter) -> Result<read::Page, Failure> {
        let Some(path) = self.db_path() else {
            return Ok(read::Page::default());
        };
        tokio::task::spawn_blocking(move || read::page(&path, &filter))
            .await
            .map_err(|e| internal(format!("logs: read: {e}")))?
            .map_err(|e| internal(format!("logs: read: {e}")))
    }

    /// The user a stored request was made by. `None` when no row of it is
    /// stored; `Some(None)` when it had no user.
    pub async fn request_user(&self, request_id: &str) -> Result<Option<Option<String>>, Failure> {
        let Some(path) = self.db_path() else {
            return Ok(None);
        };
        let id = request_id.to_string();
        tokio::task::spawn_blocking(move || read::request_user(&path, &id))
            .await
            .map_err(|e| internal(format!("logs: read: {e}")))?
            .map_err(|e| internal(format!("logs: read: {e}")))
    }

    /// The used size of `logs.db` in bytes.
    pub async fn used_bytes(&self) -> u64 {
        let Some(path) = self.db_path() else {
            return 0;
        };
        tokio::task::spawn_blocking(move || read::used_bytes(&path).unwrap_or(0))
            .await
            .unwrap_or(0)
    }

    /// The job a request started, through `jobs.request_id`.
    async fn job_of_request(&self, request_id: &str) -> Result<Option<String>, Failure> {
        let row = self
            .db
            .query("SELECT id FROM jobs WHERE request_id = ? ORDER BY created_at DESC LIMIT 1")
            .bind(request_id.to_string())
            .fetch_optional(&self.db)
            .await
            .map_err(|e| internal(format!("diagnostics: job of request: {e}")))?;
        Ok(match row {
            Some(row) => row.get_index::<String>(0).ok(),
            None => None,
        })
    }

    async fn load_job(&self, id: &str) -> Result<Option<Job>, Failure> {
        let Some(tasks) = &self.tasks else {
            return Ok(None);
        };
        match tasks.store().get_job(id).await {
            Ok(job) => Ok(Some(job)),
            Err(tasks::Error::NotFound) => Ok(None),
            Err(e) => Err(internal(format!("diagnostics: load job: {e}"))),
        }
    }

    /// Builds the report for `target`. A job named directly must exist; a
    /// request with nothing stored still gets a report that says so.
    pub async fn report(&self, target: &Target) -> Result<Report, Failure> {
        let home = self.home.as_deref();
        let clean = |text: &str| report::clean(text, home);
        let mut sections = Vec::new();

        let request_rows = match &target.request_id {
            Some(id) => {
                self.query(read::Filter {
                    request_id: Some(id.clone()),
                    oldest_first: true,
                    limit: report::MAX_ROWS,
                    ..read::Filter::default()
                })
                .await?
            }
            None => Vec::new(),
        };

        let job_id = match (&target.job_id, &target.request_id) {
            (Some(id), _) => Some(id.clone()),
            (None, Some(request)) => self.job_of_request(request).await?,
            (None, None) => None,
        };
        let job = match &job_id {
            Some(id) => self.load_job(id).await?,
            None => None,
        };
        if let (Some(id), None) = (&target.job_id, &job) {
            return Err(api::not_found("job", id, "job not found").into());
        }

        // A report about neither (an issue the browser sent without a request) has no summary to give.
        if target.request_id.is_some() || target.job_id.is_some() {
            sections.push(Section {
                id: "summary",
                title: "Summary",
                body: clean(&report::summary_text(&request_rows, job.as_ref())),
                note: None,
            });
        }

        if target.request_id.is_some() {
            sections.push(Section {
                id: "request_log",
                title: "Server log for the request",
                body: clean(&report::rows_text(&request_rows)),
                note: request_rows.is_empty().then(|| {
                    "No rows are stored for this request id. They may have been purged, or the \
                     log level stored nothing for it."
                        .to_string()
                }),
            });
        }

        if let Some(job) = &job {
            sections.push(Section {
                id: "job",
                title: "Job",
                body: clean(&report::job_text(job)),
                note: None,
            });
            let (lines, dropped) = self.job_lines(&job.id).await?;
            let note = if lines.is_empty() {
                Some("The job log is empty or was pruned.".to_string())
            } else if dropped > 0 {
                Some(format!(
                    "{dropped} earlier lines were trimmed from the job log."
                ))
            } else {
                None
            };
            sections.push(Section {
                id: "job_log",
                title: "Job log",
                body: clean(&report::job_lines_text(&lines)),
                note,
            });
            let job_rows = self
                .query(read::Filter {
                    job_id: Some(job.id.clone()),
                    oldest_first: true,
                    limit: report::MAX_ROWS,
                    ..read::Filter::default()
                })
                .await?;
            sections.push(Section {
                id: "job_app_log",
                title: "Server log for the job",
                body: clean(&report::rows_text(&job_rows)),
                note: None,
            });
        }

        let status = self.status();
        if let Some(dir) = status.log_dir.clone() {
            let tail = tokio::task::spawn_blocking(move || {
                read::tail_file(
                    &dir.join(logs::TEXT_FILE),
                    report::FILE_TAIL_LINES,
                    report::FILE_TAIL_BYTES,
                )
            })
            .await
            .ok()
            .and_then(Result::ok);
            sections.push(Section {
                id: "file_tail",
                title: "End of moss.log",
                body: clean(tail.as_deref().unwrap_or("")),
                note: tail
                    .is_none()
                    .then(|| "moss.log could not be read.".to_string()),
            });
        }

        let system = self.system_text(&status).await;
        sections.push(Section {
            id: "system",
            title: "System",
            body: clean(&system),
            note: None,
        });

        Ok(Report {
            request_id: target.request_id.clone(),
            job_id,
            generated_at: Timestamp::now(),
            sections,
        })
    }

    /// The stored job lines and how many earlier lines were trimmed.
    async fn job_lines(&self, job_id: &str) -> Result<(Vec<tasks::LogLine>, i64), Failure> {
        let Some(tasks) = &self.tasks else {
            return Ok((Vec::new(), 0));
        };
        let lines = tasks
            .store()
            .job_logs(job_id, 0, report::MAX_JOB_LINES)
            .await
            .map_err(|e| internal(format!("diagnostics: job log: {e}")))?;
        let dropped = lines.first().map(|l| (l.seq - 1).max(0)).unwrap_or(0);
        Ok((lines, dropped))
    }

    async fn system_text(&self, status: &logs::Status) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let now = Timestamp::now();
        let _ = writeln!(out, "kownip: {}", self.version);
        let _ = writeln!(
            out,
            "os: {} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let _ = writeln!(out, "database: {}", self.db.driver().as_str());
        let _ = writeln!(
            out,
            "uptime: {} s",
            (now.0 - self.started_at.0).max(0) / 1000
        );
        if let Some(policy) = status.retention {
            let _ = writeln!(
                out,
                "log retention: {} MB; low {} h, normal {} h, high {} h",
                policy.max_bytes / (1024 * 1024),
                policy.ages_ms[0] / 3_600_000,
                policy.ages_ms[1] / 3_600_000,
                policy.ages_ms[2] / 3_600_000
            );
        }
        let _ = writeln!(out, "log rows dropped since start: {}", status.dropped);
        let _ = writeln!(out, "log rows purged since start: {}", status.purged);
        let _ = writeln!(out, "logs.db used: {} bytes", self.used_bytes().await);
        if let Some(until) = status.debug_until.filter(|u| u.0 > now.0) {
            let _ = writeln!(out, "debug logging until: {}", until.rfc3339());
        }
        if let Some(settings) = &self.settings {
            if let Ok(resolved) = settings.get().await {
                out.push_str("settings changed from the default:\n");
                for item in resolved.iter().filter(|r| r.source != Source::Default) {
                    let value = if item.setting.setting_type == SettingType::Secret {
                        if item.set { "[set]" } else { "[not set]" }.to_string()
                    } else {
                        item.setting.format(&item.value)
                    };
                    let _ = writeln!(
                        out,
                        "  {} = {} ({})",
                        item.key(),
                        value,
                        item.source.as_str()
                    );
                }
            }
        }
        out
    }
}

/// The text log files and their folder.
pub fn files(dir: Option<&Path>) -> Vec<logs::LogFile> {
    dir.map(logs::list_files).unwrap_or_default()
}

fn internal(message: String) -> Failure {
    Failure::internal(api::Error::new(api::codes::INTERNAL, message))
}
