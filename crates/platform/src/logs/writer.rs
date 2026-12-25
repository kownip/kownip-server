//! The writer thread: scrubs each row once, writes it to `logs.db` in
//! batches and to `moss.log`, runs the purge and reports drops.

use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration as StdDuration, Instant};

use super::db::LogDb;
use super::textfile::{format_line, TextFile};
use super::{
    priority, scrub, Control, LogRow, Msg, PurgeReport, Retention, Stats, BATCH_ROWS, BATCH_WAIT,
};
use crate::secrets::REDACTED;
use crate::timestamp::Timestamp;

/// How often a drop count is reported at most.
const DROP_REPORT_EVERY: StdDuration = StdDuration::from_secs(10);

pub(super) struct Writer {
    db: Option<LogDb>,
    file: Option<TextFile>,
    batch: Vec<LogRow>,
    retention: Arc<Retention>,
    stats: Arc<Stats>,
    control: Arc<Control>,
    reported_drops: u64,
    last_drop_report: Instant,
}

impl Writer {
    pub(super) fn new(
        db: Option<LogDb>,
        file: Option<TextFile>,
        retention: Arc<Retention>,
        stats: Arc<Stats>,
        control: Arc<Control>,
    ) -> Writer {
        Writer {
            db,
            file,
            batch: Vec::with_capacity(BATCH_ROWS),
            retention,
            stats,
            control,
            reported_drops: 0,
            last_drop_report: Instant::now(),
        }
    }

    /// Runs until [`Msg::Stop`] or until every sender is gone. `queued`
    /// counts the rows sent and not yet taken.
    pub(super) fn run(mut self, rx: Receiver<Msg>, queued: Arc<AtomicUsize>) {
        let mut deadline = Instant::now() + BATCH_WAIT;
        loop {
            let wait = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(Msg::Row(row)) => {
                    queued.fetch_sub(1, Ordering::AcqRel);
                    self.batch.push(*row);
                    if self.batch.len() >= BATCH_ROWS {
                        self.write_batch();
                    }
                }
                Ok(Msg::Flush(done)) => {
                    self.write_batch();
                    self.flush_file();
                    let _ = done.send(());
                }
                Ok(Msg::Purge(done)) => {
                    self.write_batch();
                    let report = self.purge(Timestamp::now().0);
                    let _ = done.send(report);
                }
                Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => {
                    self.report_drops(true);
                    self.write_batch();
                    self.flush_file();
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if Instant::now() >= deadline {
                self.report_drops(false);
                self.write_batch();
                self.flush_file();
                self.control.expire(Timestamp::now().0);
                deadline = Instant::now() + BATCH_WAIT;
            }
        }
    }

    /// Scrubs and writes the pending rows.
    fn write_batch(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        for row in &mut self.batch {
            scrub_row(row);
        }
        if let Some(db) = &mut self.db {
            if let Err(e) = db.insert(&self.batch) {
                // One note on stderr and in the file, then go on without it.
                let note = format!("logs: cannot write logs.db: {e}; continuing without it");
                eprintln!("kownip: {note}");
                self.batch.push(note_row(note, 3));
                self.db = None;
            }
        }
        if let Some(file) = &mut self.file {
            for row in &self.batch {
                if let Err(e) = file.write_line(&format_line(row)) {
                    eprintln!("kownip: logs: cannot write moss.log: {e}; continuing without it");
                    self.file = None;
                    break;
                }
            }
        }
        self.batch.clear();
    }

    fn flush_file(&mut self) {
        if let Some(file) = &mut self.file {
            if let Err(e) = file.flush() {
                eprintln!("kownip: logs: cannot write moss.log: {e}; continuing without it");
                self.file = None;
            }
        }
    }

    /// Writes one `warn` row with the rows dropped since the last report.
    /// The channel was full, so the row goes straight into the batch.
    fn report_drops(&mut self, now: bool) {
        if !now && self.last_drop_report.elapsed() < DROP_REPORT_EVERY {
            return;
        }
        let total = self.stats.dropped.load(Ordering::Relaxed);
        let new = total.saturating_sub(self.reported_drops);
        if new == 0 {
            return;
        }
        self.reported_drops = total;
        self.last_drop_report = Instant::now();
        let mut row = note_row(format!("logs: {new} log events dropped"), 3);
        row.fields.push(("dropped_total", total.to_string()));
        self.batch.push(row);
    }

    /// Runs the retention purge and writes one `info` row with the counts.
    fn purge(&mut self, now_ms: i64) -> PurgeReport {
        let Some(db) = &mut self.db else {
            return PurgeReport::default();
        };
        let policy = self.retention.policy();
        match db.purge(policy, now_ms) {
            Ok(report) => {
                self.stats
                    .purged
                    .fetch_add(report.by_age + report.by_size, Ordering::Relaxed);
                let mut row = note_row("logs: purged".to_string(), 2);
                row.fields.extend([
                    ("by_age", report.by_age.to_string()),
                    ("by_size", report.by_size.to_string()),
                    ("used_bytes", report.used_bytes.to_string()),
                ]);
                self.batch.push(row);
                self.write_batch();
                report
            }
            Err(e) => {
                self.batch
                    .push(note_row(format!("logs: purge failed: {e}"), 3));
                self.write_batch();
                PurgeReport::default()
            }
        }
    }
}

/// A row the writer makes itself.
fn note_row(message: String, level: u8) -> LogRow {
    LogRow {
        at: Timestamp::now().0,
        level,
        priority: super::default_priority(level).max(priority::NORMAL),
        target: "moss::logs",
        message,
        ..LogRow::default()
    }
}

/// Scrubs the message and every field; a field whose name is secret loses
/// its whole value. Ids are made by moss or cleaned at the edge, so they stay.
pub(super) fn scrub_row(row: &mut LogRow) {
    row.message = scrub::scrub_owned(std::mem::take(&mut row.message));
    for (key, value) in &mut row.fields {
        if scrub::secret_name(key) && !value.is_empty() {
            *value = REDACTED.to_string();
        } else {
            *value = scrub::scrub_owned(std::mem::take(value));
        }
    }
}
