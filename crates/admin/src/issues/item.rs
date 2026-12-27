//! The title an issue is about: its name and, for a film or an episode, its
//! files and their tracks, as a report section. A user may name only a title
//! in a library they may see.

use std::fmt::Write as _;

use moss_platform::api::{self, Failure};
use moss_platform::db::{Db, Row};
use moss_platform::identity::User;

use super::db_failure;
use crate::diagnostics::{report, Section};

/// The most files listed.
const MAX_FILES: i64 = 10;

/// A title found for an issue.
pub(crate) struct Item {
    /// `Movie (1999)`, `Show S01E02 Pilot` or `Show (2004)`.
    pub name: String,
    /// The report section about the title and its files.
    pub section: Section,
}

/// One way to find a title by its id: the SQL gives the library id, then the
/// parts of the name.
struct Kind {
    kind: &'static str,
    sql: &'static str,
}

const KINDS: [Kind; 3] = [
    Kind {
        kind: "movie",
        sql: "SELECT m.library_id, l.name, m.title, m.year FROM movies m \
              JOIN libraries l ON l.id = m.library_id WHERE m.id = ?",
    },
    Kind {
        kind: "episode",
        sql: "SELECT s.library_id, l.name, s.title, se.number, e.number, e.title FROM episodes e \
              JOIN seasons se ON se.id = e.season_id JOIN series s ON s.id = e.series_id \
              JOIN libraries l ON l.id = s.library_id WHERE e.id = ?",
    },
    Kind {
        kind: "series",
        sql: "SELECT s.library_id, l.name, s.title, s.year FROM series s \
              JOIN libraries l ON l.id = s.library_id WHERE s.id = ?",
    },
];

/// Finds the title `id`, or answers `not_found` (`details.resource = "item"`)
/// when there is none or `user` may not see its library.
pub(crate) async fn describe(db: &Db, user: &User, id: &str) -> Result<Item, Failure> {
    let missing = || -> Failure { api::not_found("item", id, "item not found").into() };
    let mut found = None;
    for kind in &KINDS {
        let row = db
            .query(kind.sql)
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(db_failure)?;
        if let Some(row) = row {
            found = Some((kind.kind, row));
            break;
        }
    }
    let Some((kind, row)) = found else {
        return Err(missing());
    };
    let library_id: String = row.get_index(0).map_err(db_failure)?;
    let library: String = row.get_index(1).map_err(db_failure)?;
    if !user.is_admin {
        let granted = moss_accounts::access::Store::new(db.clone())
            .granted_library_ids(&user.id)
            .await
            .map_err(db_failure)?;
        if !granted.contains(&library_id) {
            return Err(missing());
        }
    }
    let name = name_of(kind, &row)?;

    let mut body = String::new();
    let _ = writeln!(body, "{kind}: {id}");
    let _ = write!(body, "name: ");
    moss_platform::logs::escape_into(&mut body, &name);
    body.push('\n');
    let _ = write!(body, "library: ");
    moss_platform::logs::escape_into(&mut body, &library);
    let _ = writeln!(body, " ({library_id})");
    if kind != "series" {
        files_text(db, kind, id, &mut body).await?;
    }
    Ok(Item {
        name,
        section: Section {
            id: "item",
            title: "Title",
            body: report::clean(&body, None),
            note: None,
        },
    })
}

fn name_of(kind: &str, row: &Row) -> Result<String, Failure> {
    let title: String = row.get_index(2).map_err(db_failure)?;
    Ok(match kind {
        "episode" => {
            let season: i64 = row.get_index(3).map_err(db_failure)?;
            let number: i64 = row.get_index(4).map_err(db_failure)?;
            let episode: String = row.get_index(5).map_err(db_failure)?;
            let mut name = format!("{title} S{season:02}E{number:02}");
            if !episode.is_empty() {
                let _ = write!(name, " {episode}");
            }
            name
        }
        _ => match row.get_index::<Option<i64>>(3).map_err(db_failure)? {
            Some(year) => format!("{title} ({year})"),
            None => title,
        },
    })
}

/// The live files of a film or an episode, each with its tracks.
async fn files_text(db: &Db, kind: &str, id: &str, out: &mut String) -> Result<(), Failure> {
    let files = db
        .query(
            "SELECT id, rel_path, size, container, duration_ms, quality, edition, probed_at \
             FROM owned_files WHERE owner_kind = ? AND owner_id = ? AND removed_at IS NULL \
             ORDER BY added_at LIMIT ?",
        )
        .bind(kind)
        .bind(id)
        .bind(MAX_FILES)
        .fetch_all(db)
        .await
        .map_err(db_failure)?;
    if files.is_empty() {
        out.push_str("files: none\n");
        return Ok(());
    }
    for file in &files {
        let file_id: String = file.get_index(0).map_err(db_failure)?;
        let path: String = file.get_index(1).map_err(db_failure)?;
        let size: i64 = file.get_index(2).map_err(db_failure)?;
        let container: Option<String> = file.get_index(3).map_err(db_failure)?;
        let duration: Option<i64> = file.get_index(4).map_err(db_failure)?;
        let quality: Option<String> = file.get_index(5).map_err(db_failure)?;
        let edition: Option<String> = file.get_index(6).map_err(db_failure)?;
        let probed: Option<i64> = file.get_index(7).map_err(db_failure)?;
        let _ = write!(out, "\nfile {file_id}: ");
        moss_platform::logs::escape_into(out, &path);
        out.push('\n');
        let mut facts = vec![format!("{size} bytes")];
        facts.extend(container.map(|c| format!("container {c}")));
        facts.extend(duration.map(|d| format!("{} s", d / 1000)));
        facts.extend(quality.map(|q| format!("quality {q}")));
        facts.extend(edition.map(|e| format!("edition {e}")));
        if probed.is_none() {
            facts.push("not probed".to_string());
        }
        let _ = write!(out, "  ");
        moss_platform::logs::escape_into(out, &facts.join(", "));
        out.push('\n');
        let tracks = db
            .query(
                "SELECT type, number, codec, language, channels, width, height, hdr_format, \
                 profile, is_default, is_forced FROM tracks WHERE video_file_id = ? \
                 ORDER BY type DESC, number",
            )
            .bind(file_id.as_str())
            .fetch_all(db)
            .await
            .map_err(db_failure)?;
        for track in &tracks {
            out.push_str("  ");
            moss_platform::logs::escape_into(out, &track_line(track)?);
            out.push('\n');
        }
    }
    Ok(())
}

/// `video 1: hevc 3840x2160 HDR10 (default)`.
fn track_line(track: &Row) -> Result<String, Failure> {
    let get = |i: usize| track.get_index::<Option<String>>(i).map_err(db_failure);
    let get_n = |i: usize| track.get_index::<Option<i64>>(i).map_err(db_failure);
    let kind: String = track.get_index(0).map_err(db_failure)?;
    let number: i64 = track.get_index(1).map_err(db_failure)?;
    let mut line = format!("{kind} {number}: {}", get(2)?.unwrap_or_else(|| "?".into()));
    if let (Some(w), Some(h)) = (get_n(5)?, get_n(6)?) {
        let _ = write!(line, " {w}x{h}");
    }
    if let Some(hdr) = get(7)? {
        let _ = write!(line, " {hdr}");
    }
    if let Some(profile) = get(8)? {
        let _ = write!(line, " {profile}");
    }
    if let Some(channels) = get_n(4)? {
        let _ = write!(line, " {channels} ch");
    }
    if let Some(language) = get(3)? {
        let _ = write!(line, " [{language}]");
    }
    let mut flags = Vec::new();
    if track.get_index::<bool>(9).map_err(db_failure)? {
        flags.push("default");
    }
    if track.get_index::<bool>(10).map_err(db_failure)? {
        flags.push("forced");
    }
    if !flags.is_empty() {
        let _ = write!(line, " ({})", flags.join(", "));
    }
    Ok(line)
}
