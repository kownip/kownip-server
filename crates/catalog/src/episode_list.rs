//! The episodes with a file of many series in one order, for a client that
//! lists them without naming a series.
use moss_platform::db::{DbRef, Value};

use super::episodes_of::episode_files_sql;
use super::store::{escape_like, placeholders};
use super::{Result, Store, TitleScope};

/// The order of a list of episodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EpisodeSort {
    /// By series title, season and number.
    #[default]
    Series,
    /// By the first arrival of a file.
    Added,
    /// By air date.
    Aired,
}

/// Which episodes to list. Only those with a file are.
#[derive(Debug, Clone, Default)]
pub struct EpisodeQuery {
    /// The libraries to read; empty for every one the caller may see.
    pub library_ids: Vec<String>,
    /// Words in the title of the episode; empty for any.
    pub search: String,
    pub sort: EpisodeSort,
    /// The last one first.
    pub descending: bool,
    pub offset: i64,
    /// Every row after the offset when absent.
    pub limit: Option<i64>,
}

/// One row of a list of episodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeRow {
    pub id: String,
    pub series_id: String,
}

impl Store {
    /// A page of the episodes in `scope`, and how many there are in all.
    pub(crate) async fn episodes_on(
        &self,
        db: &mut DbRef<'_>,
        scope: &TitleScope,
        query: &EpisodeQuery,
    ) -> Result<(Vec<EpisodeRow>, i64)> {
        let mut from = "FROM episodes e JOIN seasons s ON s.id = e.season_id \
                        JOIN series t ON t.id = e.series_id WHERE e.has_file = TRUE"
            .to_string();
        let mut args: Vec<Value> = Vec::new();
        let asked = !query.library_ids.is_empty();
        if asked || !scope.all {
            let seen = |id: &&String| scope.all || scope.libraries.contains(id);
            let wanted = if asked {
                &query.library_ids
            } else {
                &scope.libraries
            };
            let libraries: Vec<&String> = wanted.iter().filter(seen).collect();
            if libraries.is_empty() {
                return Ok((Vec::new(), 0));
            }
            from.push_str(&format!(
                " AND t.library_id IN ({})",
                placeholders(libraries.len())
            ));
            args.extend(libraries.into_iter().map(|id| id.clone().into()));
        }
        if !query.search.is_empty() {
            from.push_str(r" AND LOWER(e.title) LIKE ? ESCAPE '\'");
            args.push(format!("%{}%", escape_like(&query.search.to_lowercase())).into());
        }
        let mut count = db.query(&format!("SELECT COUNT(*) AS n {from}"));
        for arg in &args {
            count = count.bind(arg.clone());
        }
        let total: i64 = count.fetch_one_on(db).await?.get("n")?;

        let way = if query.descending { "DESC" } else { "ASC" };
        let in_series = [format!("t.{}", self.sort_col())]
            .into_iter()
            .chain(["t.id", "s.number", "e.number"].map(String::from));
        let keys: Vec<String> = match query.sort {
            EpisodeSort::Series => in_series.collect(),
            EpisodeSort::Added => vec![
                format!(
                    "(SELECT MIN(f.added_at) FROM {} f)",
                    episode_files_sql("e.id")
                ),
                "s.number".into(),
                "e.number".into(),
            ],
            EpisodeSort::Aired => vec!["COALESCE(e.air_date, '')".into()],
        };
        let order: Vec<String> = keys
            .iter()
            .map(String::as_str)
            .chain(["e.id"])
            .map(|key| format!("{key} {way}"))
            .collect();
        let limit = query.limit.map_or(i64::MAX, |limit| limit.max(0));
        let mut rows = db.query(&format!(
            "SELECT e.id AS id, e.series_id AS series_id {from} ORDER BY {} LIMIT ? OFFSET ?",
            order.join(", ")
        ));
        for arg in args {
            rows = rows.bind(arg);
        }
        let rows = rows
            .bind(limit)
            .bind(query.offset.max(0))
            .fetch_all_on(db)
            .await?;
        let rows = rows
            .iter()
            .map(|row| {
                Ok(EpisodeRow {
                    id: row.get("id")?,
                    series_id: row.get("series_id")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((rows, total))
    }
}
