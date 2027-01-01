//! Ranking, paging and the search query itself. Port of
//! `internal/catalog/search/query.go`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::normalize::{
    compact, escape_like, fold, is_apostrophe, is_digit, is_letter, is_mn, parse_query, title_text,
    words,
};
use super::{Field, Index, Result, FIELD_ALIAS, FIELD_ORIGINAL_TITLE, FIELD_SERIES, FIELD_TITLE};
use moss_catalog::tables::TitleTable;
use moss_platform::common_words::is_common_word;
use moss_platform::db::Value;

/// A movie.
pub const KIND_MOVIE: &str = moss_catalog::OWNER_MOVIE;
/// A series.
pub const KIND_SERIES: &str = moss_catalog::OWNER_SERIES;
/// An episode.
pub const KIND_EPISODE: &str = moss_catalog::OWNER_EPISODE;
/// A library.
pub const KIND_LIBRARY: &str = moss_catalog::INDEX_LIBRARY;

/// The kinds [`Search`] returns when the caller names none.
pub const ALL_KINDS: [&str; 4] = [KIND_MOVIE, KIND_SERIES, KIND_EPISODE, KIND_LIBRARY];

/// The whole title equals the query.
pub const TIER_EXACT: i64 = 0;
/// The title starts with the query.
pub const TIER_TITLE_PREFIX: i64 = 1;
/// Every query word starts a word of the title.
pub const TIER_WORD_PREFIX: i64 = 2;
/// Matched in another Field.
pub const TIER_OTHER: i64 = 3;

/// The part of the catalog the caller may see. It is the one access predicate
/// of a search, applied in SQL before LIMIT so pages and cursors never count
/// hidden rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    /// Every library.
    pub all: bool,
    /// The visible libraries when `all` is false.
    pub libraries: Vec<String>,
}

/// One page request.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// What the user typed.
    pub text: String,
    /// `None` means [`ALL_KINDS`]; unknown kinds match nothing.
    pub kinds: Option<Vec<String>>,
    /// `""` means every library in [`Query::scope`].
    pub library_id: String,
    /// What the caller may see.
    pub scope: Scope,
    /// Leaves out the titles that no library holds.
    pub held_only: bool,
    /// Where the page starts.
    pub after: Option<Cursor>,
    /// Hits returned at most.
    pub limit: i64,
}

/// A position in the ranked order. Every Field is part of the order, the last
/// two make it total.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cursor {
    /// Titles (0) before libraries (1).
    #[serde(rename = "g")]
    pub group: i64,
    /// The match tier.
    #[serde(rename = "t")]
    pub tier: i64,
    /// 1 for a discovery row.
    #[serde(rename = "d")]
    pub discovery: i64,
    /// Movies and series (0) before episodes (1).
    #[serde(rename = "w")]
    pub kind_rank: i64,
    /// 1 when the title's year is not the query's year.
    #[serde(rename = "y")]
    pub year_miss: i64,
    /// The score.
    #[serde(rename = "r")]
    pub rank: f64,
    /// Negative TMDB popularity when the tied titles all have a score.
    #[serde(default, rename = "p")]
    pub popularity_rank: f64,
    /// The folded sort title.
    #[serde(rename = "s")]
    pub sort_title: String,
    /// The hit's kind.
    #[serde(rename = "k")]
    pub kind: String,
    /// The hit's id.
    #[serde(rename = "i")]
    pub ref_id: String,
}

/// A piece of a snippet; [`Segment::r#match`] marks the words that matched.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// The text of the piece.
    pub text: String,
    /// Whether the words in it matched.
    #[serde(rename = "match")]
    pub r#match: bool,
}

/// A library title that has the kind, name and year of a discovery hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Namesake {
    /// The library title's id.
    pub id: String,
    /// The library that holds it.
    pub library_id: String,
    /// The library's name.
    pub library_name: String,
}

/// One search result.
#[derive(Debug, Clone, Default)]
pub struct Hit {
    /// The hit's kind.
    pub kind: String,
    /// The row id.
    pub id: String,
    /// The title.
    pub title: String,
    /// The library the hit belongs to; empty for a discovery hit.
    pub library_id: String,
    /// The library's name; empty for a discovery hit.
    pub library_name: String,
    /// The series of an episode.
    pub parent_id: String,
    /// The series' title.
    pub parent_title: String,
    /// The year; 0 unknown.
    pub year: i64,
    /// The season number of an episode.
    pub season: i64,
    /// The episode number of an episode.
    pub episode: i64,
    /// The match tier.
    pub tier: i64,
    /// The Field the query matched, see the `FIELD_*` constants.
    pub matched: String,
    /// For matches outside the title; `None` otherwise.
    pub snippet: Option<Vec<Segment>>,
    /// A poster (or an episode thumb) exists.
    pub poster: bool,
    /// An episode without a thumb whose series has a poster.
    pub parent_art: bool,

    /// Discovery hits are `titles_metadata` rows no visible library holds: the
    /// id is the metadata row's, the library is empty and the poster is the
    /// provider's.
    pub discovery: bool,
    /// The provider of a discovery hit.
    pub provider: String,
    /// The provider's id of a discovery hit.
    pub provider_id: String,
    /// The provider's image URL of a discovery hit.
    pub poster_url: String,
    /// For a discovery hit: a library title without metadata that has its kind, name and year.
    pub namesake: Option<Namesake>,

    pub(crate) cursor: Cursor,
}

/// One page of hits; `next` is `None` on the last page.
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// The hits, in ranked order.
    pub hits: Vec<Hit>,
    /// Where the next page starts.
    pub next: Option<Cursor>,
}

fn known_kind(kind: &str) -> bool {
    ALL_KINDS.contains(&kind)
}

/// The FTS5 `MATCH` expression for the tokens: each one a quoted prefix term,
/// all required, limited to the given columns.
pub(crate) fn fts_match(tokens: &[String], columns: &str) -> String {
    let terms: Vec<String> = tokens
        .iter()
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    format!("{{{columns}}} : ({})", terms.join(" AND "))
}

/// The Postgres `to_tsquery` text for the tokens: each one a prefix term
/// limited to the given weights. Tokens hold only letters and digits, so they
/// cannot carry tsquery operators.
pub(crate) fn ts_query(tokens: &[String], weights: &str) -> String {
    let terms: Vec<String> = tokens
        .iter()
        .map(|t| format!("'{}':*{weights}", t.replace('\'', "''")))
        .collect();
    terms.join(" & ")
}

/// The words a hit outside the title must have. A common word ("from") must be
/// in a name, and counts only when the query has no other word but a year at its
/// end ("it 2017"), or names an episode of a series.
fn required(p: &super::normalize::ParsedQuery) -> (Vec<String>, Vec<String>) {
    let (common, telling): (Vec<String>, Vec<String>) =
        p.tokens.iter().cloned().partition(|t| is_common_word(t));
    if telling.len() == usize::from(p.ends_with_year) || p.has_sxe {
        (common, telling)
    } else {
        (Vec::new(), telling)
    }
}

// --- phases ------------------------------------------------------------------

/// Phase sources.
const SOURCE_PREFIX: i32 = 0;
const SOURCE_WORDS: i32 = 1;
const SOURCE_OTHER: i32 = 2;
const SOURCE_SXE: i32 = 3;

/// One slice of the ranked order: a group, a source (which fixes the tiers) and
/// a kind rank.
#[derive(Debug, Clone)]
struct Phase {
    group: i64,
    kind_rank: i64,
    discovery: i64,
    source: i32,
    kinds: Vec<String>,
}

impl Phase {
    /// Whether `c` lies inside the phase.
    fn holds(&self, c: &Cursor) -> bool {
        if c.group != self.group || c.kind_rank != self.kind_rank || c.discovery != self.discovery {
            return false;
        }
        match self.source {
            SOURCE_PREFIX => c.tier <= TIER_TITLE_PREFIX,
            SOURCE_WORDS => c.tier == TIER_WORD_PREFIX,
            _ => c.tier == TIER_OTHER,
        }
    }
}

fn intersect(a: &[&str], b: &[String]) -> Vec<String> {
    a.iter()
        .filter(|k| b.iter().any(|x| x == *k))
        .map(|k| (*k).to_string())
        .collect()
}

/// Lists the phases of a query in ranked order.
fn phases(p: &super::normalize::ParsedQuery, kinds: &[String], discovery: bool) -> Vec<Phase> {
    struct Group {
        group: i64,
        kind_rank: i64,
        discovery: i64,
        kinds: Vec<String>,
    }
    let mut all = vec![
        Group {
            group: 0,
            kind_rank: 0,
            discovery: 0,
            kinds: intersect(&[KIND_MOVIE, KIND_SERIES], kinds),
        },
        Group {
            group: 0,
            kind_rank: 1,
            discovery: 0,
            kinds: intersect(&[KIND_EPISODE], kinds),
        },
        Group {
            group: 0,
            kind_rank: 0,
            discovery: 1,
            kinds: intersect(&[KIND_MOVIE, KIND_SERIES], kinds),
        },
        Group {
            group: 1,
            kind_rank: 0,
            discovery: 0,
            kinds: intersect(&[KIND_LIBRARY], kinds),
        },
    ];
    if !discovery || p.has_sxe {
        // Go's `append(all[:2], all[3])`: the discovery group is dropped and
        // the library group keeps its place.
        all = vec![all.remove(0), all.remove(0), all.remove(1)];
    }
    let groups: Vec<Group> = all.into_iter().filter(|g| !g.kinds.is_empty()).collect();
    let sources: Vec<i32> = if p.tokens.is_empty() {
        vec![SOURCE_SXE]
    } else {
        vec![SOURCE_PREFIX, SOURCE_WORDS, SOURCE_OTHER]
    };
    let mut out = Vec::new();
    for grp in [0, 1] {
        for src in &sources {
            for g in &groups {
                if g.group == grp {
                    out.push(Phase {
                        group: g.group,
                        kind_rank: g.kind_rank,
                        discovery: g.discovery,
                        source: *src,
                        kinds: g.kinds.clone(),
                    });
                }
            }
        }
    }
    out
}

/// The smallest string greater than every string that starts with `s`, in byte
/// (and so code point) order: `s` with its last rune incremented. `None` when
/// there is none.
fn prefix_end(s: &str) -> Option<String> {
    let mut chars: Vec<char> = s.chars().collect();
    let last = *chars.last()?;
    if last as u32 >= char::MAX as u32 {
        return None;
    }
    let mut value = last as u32 + 1;
    if (0xD800..=0xDFFF).contains(&value) {
        value = 0xE000;
    }
    let incremented = char::from_u32(value)?;
    *chars.last_mut()? = incremented;
    Some(chars.into_iter().collect())
}

impl Index {
    /// Returns one page of hits for `q`. The order is: titles before
    /// libraries; then the match tier; then movies and series before episodes;
    /// then titles whose year is a 4-digit year in the query; then a score;
    /// then TMDB popularity for tied title matches when available;
    /// then sort title, kind and id.
    ///
    /// The query runs as phases that follow that order, each a slice of it with
    /// its own cheap source, and stops once the page is full.
    pub async fn search(&self, q: &Query) -> Result<Page> {
        let p = parse_query(&q.text);
        if p.empty() || q.limit <= 0 {
            return Ok(Page::default());
        }
        // A caller who can see no library still sees discovery hits, which
        // claim nothing about the server (decision Q1a).
        let no_libraries = !q.scope.all && q.scope.libraries.is_empty();
        let mut kinds: Vec<String> = ALL_KINDS.iter().map(|k| (*k).to_string()).collect();
        if let Some(named) = &q.kinds {
            kinds = named
                .iter()
                .filter(|k| known_kind(k))
                .cloned()
                .collect::<Vec<String>>();
        }
        if p.has_sxe {
            // A season and episode number can only name an episode.
            kinds = intersect(&[KIND_EPISODE], &kinds);
        }
        if kinds.is_empty() {
            return Ok(Page::default());
        }

        let mut hits: Vec<Hit> = Vec::new();
        let mut started = q.after.is_none();
        // A library filter names owned titles only.
        for ph in phases(&p, &kinds, q.library_id.is_empty() && !q.held_only) {
            if no_libraries && ph.discovery == 0 {
                continue;
            }
            let mut after: Option<Cursor> = None;
            if !started {
                let Some(cursor) = &q.after else { continue };
                if !ph.holds(cursor) {
                    continue;
                }
                started = true;
                after = Some(cursor.clone());
            }
            let limit = q.limit + 1 - hits.len() as i64;
            let got = self.run_phase(q, &p, &ph, after.as_ref(), limit).await?;
            hits.extend(got);
            if hits.len() as i64 > q.limit {
                break;
            }
        }

        let mut page = Page::default();
        if hits.len() as i64 > q.limit {
            hits.truncate(q.limit as usize);
            let next = hits[hits.len() - 1].cursor.clone();
            page.next = Some(next);
        }
        self.mark_art(&mut hits).await?;
        self.mark_namesakes(&mut hits, &q.scope).await?;
        page.hits = hits;
        Ok(page)
    }

    /// Runs one phase, finishing with its hits.
    async fn run_phase(
        &self,
        q: &Query,
        p: &super::normalize::ParsedQuery,
        ph: &Phase,
        after: Option<&Cursor>,
        limit: i64,
    ) -> Result<Vec<Hit>> {
        let mut args: Vec<Value> = Vec::new();
        let mut sel = String::new();
        let collate = if self.is_postgres() {
            " COLLATE \"C\""
        } else {
            ""
        };

        // Tier.
        if p.tokens.is_empty() {
            sel.push_str(&format!("{TIER_OTHER} AS tier"));
        } else {
            sel.push_str(
                "CASE
			WHEN d.norm_title = ? OR d.compact_title = ? THEN 0
			WHEN d.norm_title LIKE ? ESCAPE '\\' OR d.compact_title LIKE ? ESCAPE '\\' THEN 1
			WHEN ",
            );
            args.push(Value::from(p.folded.clone()));
            args.push(Value::from(p.compact.clone()));
            args.push(Value::from(format!("{}%", escape_like(&p.folded))));
            args.push(Value::from(format!("{}%", escape_like(&p.compact))));
            for (i, t) in p.tokens.iter().enumerate() {
                if i > 0 {
                    sel.push_str(" AND ");
                }
                sel.push_str("d.title_words LIKE ? ESCAPE '\\'");
                args.push(Value::from(format!("% {}%", escape_like(t))));
            }
            sel.push_str(" THEN 2 ELSE 3 END AS tier");
        }
        sel.push_str(&format!(
            ", {} AS grp, {} AS disc, {} AS kind_rank",
            ph.group, ph.discovery, ph.kind_rank
        ));
        if p.year > 0 {
            sel.push_str(", CASE WHEN d.year = ? THEN 0 ELSE 1 END AS year_miss");
            args.push(Value::from(p.year));
        } else {
            sel.push_str(", 0 AS year_miss");
        }

        // Source and score.
        let mut from = "search_docs d".to_string();
        let mut where_clauses: Vec<String> = Vec::new();
        let tiers: &str = match ph.source {
            SOURCE_PREFIX => {
                sel.push_str(", CAST(LENGTH(d.norm_title) AS DOUBLE PRECISION) AS rank");
                let mut ranges: Vec<String> = Vec::new();
                for (column, value) in [
                    ("d.norm_title", p.folded.clone()),
                    ("d.compact_title", p.compact.clone()),
                ] {
                    match prefix_end(&value) {
                        Some(end) => {
                            ranges.push(format!(
                                "({column}{collate} >= ? AND {column}{collate} < ?)"
                            ));
                            args.push(Value::from(value));
                            args.push(Value::from(end));
                        }
                        None => {
                            ranges.push(format!("{column} LIKE ? ESCAPE '\\'"));
                            args.push(Value::from(format!("{}%", escape_like(&value))));
                        }
                    }
                }
                where_clauses.push(format!("({})", ranges.join(" OR ")));
                "h.tier <= 1"
            }
            SOURCE_WORDS => {
                if self.is_postgres() {
                    let tsq = ts_query(&p.tokens, "");
                    sel.push_str(
                        ", (-ts_rank(d.tsv_title, to_tsquery('simple', ?)))::float8 AS rank",
                    );
                    where_clauses.push("d.tsv_title @@ to_tsquery('simple', ?)".to_string());
                    args.push(Value::from(tsq.clone()));
                    args.push(Value::from(tsq));
                } else {
                    sel.push_str(", bm25(search_title_fts) AS rank");
                    from =
                        "search_title_fts JOIN search_docs d ON d.doc_id = search_title_fts.rowid"
                            .to_string();
                    where_clauses.push("search_title_fts MATCH ?".to_string());
                    args.push(Value::from(fts_match(&p.tokens, "title")));
                }
                "h.tier = 2"
            }
            SOURCE_OTHER => {
                let (common, telling) = required(p);
                // The columns and the weights of the names, then of all text.
                let (names, all) = if p.has_sxe {
                    (
                        ("title alt_titles parent", "ABD"),
                        ("title alt_titles body extra parent", ""),
                    )
                } else {
                    (
                        ("title alt_titles", "AB"),
                        ("title alt_titles body extra", "ABC"),
                    )
                };
                let parts = [(common, names), (telling, all)];
                let parts = parts.iter().filter(|(tokens, _)| !tokens.is_empty());
                if self.is_postgres() {
                    let tsq = parts
                        .map(|(tokens, (_, weights))| ts_query(tokens, weights))
                        .collect::<Vec<_>>()
                        .join(" & ");
                    sel.push_str(
                        ", (-ts_rank('{0.1, 0.2, 0.4, 1.0}', d.tsv, to_tsquery('simple', ?)))::float8 AS rank",
                    );
                    where_clauses.push("d.tsv @@ to_tsquery('simple', ?)".to_string());
                    args.push(Value::from(tsq.clone()));
                    args.push(Value::from(tsq));
                } else {
                    sel.push_str(", bm25(search_fts, 10.0, 4.0, 1.0, 2.0, 1.0) AS rank");
                    from =
                        "search_fts JOIN search_docs d ON d.doc_id = search_fts.rowid".to_string();
                    where_clauses.push("search_fts MATCH ?".to_string());
                    let matches = parts
                        .map(|(tokens, (columns, _))| fts_match(tokens, columns))
                        .collect::<Vec<_>>()
                        .join(" AND ");
                    args.push(Value::from(matches));
                }
                "h.tier = 3"
            }
            _ => {
                sel.push_str(", CAST(0 AS DOUBLE PRECISION) AS rank");
                "h.tier = 3"
            }
        };

        // Filters.
        where_clauses.push("d.searchable = 1".to_string());
        where_clauses.push(format!("d.kind IN ({})", placeholders(ph.kinds.len())));
        for kind in &ph.kinds {
            args.push(Value::from(kind.clone()));
        }
        where_clauses.push(format!("d.discovery = {}", ph.discovery));
        if ph.discovery == 1 {
            // A row a visible library holds is shown once, as that library's
            // hit; a row held only by hidden libraries stays a plain discovery
            // hit.
            let mut linked =
                "l.metadata_id = d.ref_id AND l.kind = d.kind AND l.discovery = 0 AND l.searchable = 1"
                    .to_string();
            if q.scope.all {
                where_clauses.push(format!(
                    "NOT EXISTS (SELECT 1 FROM search_docs l WHERE {linked})"
                ));
            } else if !q.scope.libraries.is_empty() {
                linked.push_str(&format!(
                    " AND l.library_id IN ({})",
                    placeholders(q.scope.libraries.len())
                ));
                for library in &q.scope.libraries {
                    args.push(Value::from(library.clone()));
                }
                where_clauses.push(format!(
                    "NOT EXISTS (SELECT 1 FROM search_docs l WHERE {linked})"
                ));
            }
        } else if !q.scope.all {
            where_clauses.push(format!(
                "d.library_id IN ({})",
                placeholders(q.scope.libraries.len())
            ));
            for library in &q.scope.libraries {
                args.push(Value::from(library.clone()));
            }
        }
        if !q.library_id.is_empty() {
            where_clauses.push("d.library_id = ?".to_string());
            args.push(Value::from(q.library_id.clone()));
        }
        if p.has_sxe {
            where_clauses.push("d.season_number = ? AND d.episode_number = ?".to_string());
            args.push(Value::from(p.season));
            args.push(Value::from(p.episode));
        }

        let rank_titles = ph.group == 0 && ph.kind_rank == 0 && ph.source == SOURCE_PREFIX;
        if rank_titles {
            let metadata_id = if ph.discovery == 1 {
                "d.ref_id"
            } else {
                "d.metadata_id"
            };
            from.push_str(&format!(
                " LEFT JOIN titles_metadata t ON t.id = {metadata_id} AND t.provider = 'tmdb'"
            ));
            sel.push_str(", COALESCE(t.popularity, 0) AS popularity");
        }

        let inner = format!(
            "SELECT d.kind, d.ref_id, d.library_id, d.parent_id, d.parent_title, d.title, d.sort_title,
		d.year, d.season_number, d.episode_number, d.fields, d.provider, d.provider_id, d.poster_url, {}
		FROM {from} WHERE {}",
            sel,
            where_clauses.join(" AND ")
        );

        let popularity_rank = if rank_titles {
            // A tie has one sort order even when some titles lack a comparable score.
            "CASE WHEN MIN(h.popularity) OVER (PARTITION BY h.tier, h.year_miss, h.rank) > 0
                  THEN -h.popularity ELSE CAST(0 AS DOUBLE PRECISION) END"
        } else {
            "CAST(0 AS DOUBLE PRECISION)"
        };
        let ranked = format!(
            "SELECT h.*, {popularity_rank} AS popularity_rank FROM ({inner}) h WHERE {tiers}"
        );

        let order = format!(
            "h.grp, h.tier, h.disc, h.kind_rank, h.year_miss, h.rank, h.popularity_rank, h.sort_title{collate}, h.kind{collate}, h.ref_id{collate}"
        );
        let mut query = format!(
            "SELECT h.kind, h.ref_id, h.library_id, l.name, h.parent_id, h.parent_title, h.title,
		h.sort_title, h.year, h.season_number, h.episode_number, h.fields, h.provider, h.provider_id, h.poster_url,
		h.grp, h.tier, h.disc, h.kind_rank, h.year_miss, h.rank, h.popularity_rank
		FROM ({ranked}) h LEFT JOIN libraries l ON l.id = h.library_id"
        );
        if let Some(c) = after {
            query.push_str(&format!(
                " WHERE ({order}) > (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
            ));
            args.push(Value::from(c.group));
            args.push(Value::from(c.tier));
            args.push(Value::from(c.discovery));
            args.push(Value::from(c.kind_rank));
            args.push(Value::from(c.year_miss));
            args.push(Value::from(c.rank));
            args.push(Value::from(c.popularity_rank));
            args.push(Value::from(c.sort_title.clone()));
            args.push(Value::from(c.kind.clone()));
            args.push(Value::from(c.ref_id.clone()));
        }
        query.push_str(&format!(" ORDER BY {order} LIMIT ?"));
        args.push(Value::from(limit));

        let mut builder = self.db().query(&query);
        for value in &args {
            builder = builder.bind(value.clone());
        }
        let rows = builder
            .fetch_all(self.db())
            .await
            .map_err(|e| super::context("query", e))?;
        let mut hits = Vec::with_capacity(rows.len());
        for row in &rows {
            let mut h = Hit {
                kind: row.get_index(0)?,
                id: row.get_index(1)?,
                library_id: row.get_index(2)?,
                title: row.get_index(6)?,
                ..Hit::default()
            };
            let library_name: Option<String> = row.get_index(3)?;
            let parent: Option<String> = row.get_index(4)?;
            let parent_title: Option<String> = row.get_index(5)?;
            h.cursor.sort_title = row.get_index(7)?;
            let year: Option<i64> = row.get_index(8)?;
            let season: Option<i64> = row.get_index(9)?;
            let episode: Option<i64> = row.get_index(10)?;
            let fields: String = row.get_index(11)?;
            let provider: Option<String> = row.get_index(12)?;
            let provider_id: Option<String> = row.get_index(13)?;
            let poster_url: Option<String> = row.get_index(14)?;
            h.cursor.group = row.get_index(15)?;
            h.cursor.tier = row.get_index(16)?;
            h.cursor.discovery = row.get_index(17)?;
            h.cursor.kind_rank = row.get_index(18)?;
            h.cursor.year_miss = row.get_index(19)?;
            h.cursor.rank = row.get_index(20)?;
            h.cursor.popularity_rank = row.get_index(21)?;
            h.cursor.kind = h.kind.clone();
            h.cursor.ref_id = h.id.clone();
            h.library_name = library_name.unwrap_or_default();
            h.parent_id = parent.unwrap_or_default();
            h.parent_title = parent_title.unwrap_or_default();
            h.year = year.unwrap_or(0);
            h.season = season.unwrap_or(0);
            h.episode = episode.unwrap_or(0);
            h.tier = h.cursor.tier;
            h.discovery = h.cursor.discovery == 1;
            h.provider = provider.unwrap_or_default();
            h.provider_id = provider_id.unwrap_or_default();
            h.poster_url = poster_url.unwrap_or_default();
            let fs: Vec<Field> = serde_json::from_str(&fields).unwrap_or_default();
            let (matched, snippet) = explain(h.tier, &fs, p);
            h.matched = matched;
            h.snippet = snippet;
            hits.push(h);
        }
        Ok(hits)
    }

    /// Sets [`Hit::namesake`] of the discovery hits of one page, from the libraries in `scope`. A
    /// library title that is linked to metadata does not count: its id already says what it is.
    pub(crate) async fn mark_namesakes(&self, hits: &mut [Hit], scope: &Scope) -> Result<()> {
        if !scope.all && scope.libraries.is_empty() {
            return Ok(());
        }
        let key = |h: &Hit| {
            let name = fold(&h.title);
            (h.discovery && h.year != 0 && !name.is_empty()).then(|| (h.kind.clone(), name, h.year))
        };
        let names: std::collections::BTreeSet<String> = hits
            .iter()
            .filter_map(key)
            .map(|(_, name, _)| name)
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        let mut args: Vec<Value> = vec![Value::from(KIND_MOVIE), Value::from(KIND_SERIES)];
        args.extend(names.iter().map(Value::from));
        let mut visible = String::new();
        if !scope.all {
            visible = format!(
                " AND d.library_id IN ({})",
                placeholders(scope.libraries.len())
            );
            args.extend(scope.libraries.iter().map(Value::from));
        }
        // The index on the name has this collation on Postgres.
        let collate = if self.is_postgres() {
            " COLLATE \"C\""
        } else {
            ""
        };
        let query = format!(
            "SELECT d.kind, d.norm_title, d.year, d.ref_id, d.library_id, l.name
		FROM search_docs d JOIN libraries l ON l.id = d.library_id
		WHERE d.kind IN (?, ?) AND d.norm_title{collate} IN ({}){visible}
			AND d.discovery = 0 AND d.searchable = 1 AND d.metadata_id IS NULL AND d.year IS NOT NULL
		ORDER BY l.name, d.ref_id",
            placeholders(names.len())
        );
        let mut builder = self.db().query(&query);
        for value in &args {
            builder = builder.bind(value.clone());
        }
        let rows = builder
            .fetch_all(self.db())
            .await
            .map_err(|e| super::context("namesakes", e))?;
        let mut found: HashMap<(String, String, i64), Namesake> = HashMap::new();
        for row in &rows {
            let of = (row.get_index(0)?, row.get_index(1)?, row.get_index(2)?);
            let namesake = Namesake {
                id: row.get_index(3)?,
                library_id: row.get_index(4)?,
                library_name: row.get_index(5)?,
            };
            found.entry(of).or_insert(namesake);
        }
        for h in hits.iter_mut() {
            h.namesake = key(h).and_then(|k| found.get(&k).cloned());
        }
        Ok(())
    }

    /// Sets [`Hit::poster`] and [`Hit::parent_art`] from the images table, for
    /// one page.
    pub(crate) async fn mark_art(&self, hits: &mut [Hit]) -> Result<()> {
        let mut owners: Vec<String> = Vec::new();
        for h in hits.iter() {
            owners.push(h.id.clone());
            if !h.parent_id.is_empty() {
                owners.push(h.parent_id.clone());
            }
        }
        if owners.is_empty() {
            return Ok(());
        }
        // Title art is stored on the metadata row a movie, series or episode
        // links (see `moss_catalog::image_owner`); look those rows up too.
        let metadata = self.art_metadata_ids(hits).await?;
        owners.extend(metadata.values().cloned());
        let mut args: Vec<Value> = owners.iter().map(Value::from).collect();
        args.push(Value::from(moss_catalog::IMAGE_POSTER));
        args.push(Value::from(moss_catalog::IMAGE_THUMB));
        let query = format!(
            "SELECT owner_kind, owner_id, kind FROM images
		WHERE owner_id IN ({}) AND kind IN (?, ?)",
            placeholders(owners.len())
        );
        let mut builder = self.db().query(&query);
        for value in &args {
            builder = builder.bind(value.clone());
        }
        let rows = builder
            .fetch_all(self.db())
            .await
            .map_err(|e| super::context("images", e))?;
        let mut have: std::collections::HashSet<(String, String, String)> =
            std::collections::HashSet::new();
        for row in &rows {
            let owner_kind: String = row.get_index(0)?;
            let owner_id: String = row.get_index(1)?;
            let kind: String = row.get_index(2)?;
            have.insert((owner_kind, owner_id, kind));
        }
        let has = |owner_kind: &str, id: &str, image_kind: &str| {
            have.contains(&(
                owner_kind.to_string(),
                id.to_string(),
                image_kind.to_string(),
            )) || metadata.get(id).is_some_and(|meta| {
                have.contains(&(
                    moss_catalog::OWNER_METADATA.to_string(),
                    meta.clone(),
                    image_kind.to_string(),
                ))
            })
        };
        for h in hits.iter_mut() {
            let kind = h.kind.as_str();
            if kind == KIND_MOVIE || kind == KIND_SERIES {
                h.poster = has(&h.kind, &h.id, moss_catalog::IMAGE_POSTER);
            } else if kind == KIND_EPISODE {
                h.poster = has(&h.kind, &h.id, moss_catalog::IMAGE_THUMB);
                h.parent_art =
                    !h.poster && has(KIND_SERIES, &h.parent_id, moss_catalog::IMAGE_POSTER);
            }
        }
        Ok(())
    }

    /// The `metadata_id` of each movie, series or episode row the hits name
    /// (an episode hit's series too) that has one, by row id. Only the
    /// tables of the kinds present are read.
    async fn art_metadata_ids(
        &self,
        hits: &[Hit],
    ) -> Result<std::collections::HashMap<String, String>> {
        let mut by_table: [(TitleTable, Vec<String>); 3] = [
            (TitleTable::Movies, Vec::new()),
            (TitleTable::Series, Vec::new()),
            (TitleTable::Episodes, Vec::new()),
        ];
        for h in hits {
            match h.kind.as_str() {
                KIND_MOVIE => by_table[0].1.push(h.id.clone()),
                KIND_SERIES => by_table[1].1.push(h.id.clone()),
                KIND_EPISODE => {
                    by_table[2].1.push(h.id.clone());
                    if !h.parent_id.is_empty() {
                        by_table[1].1.push(h.parent_id.clone());
                    }
                }
                _ => {}
            }
        }
        let parts: Vec<&(TitleTable, Vec<String>)> =
            by_table.iter().filter(|(_, ids)| !ids.is_empty()).collect();
        let mut out = std::collections::HashMap::new();
        if parts.is_empty() {
            return Ok(out);
        }
        let query = parts
            .iter()
            .map(|(table, ids)| {
                format!(
                    "SELECT id, metadata_id FROM {} \
                     WHERE id IN ({}) AND metadata_id IS NOT NULL",
                    table.as_sql(),
                    placeholders(ids.len())
                )
            })
            .collect::<Vec<_>>()
            .join(" UNION ALL ");
        let mut builder = self.db().query(&query);
        for (_, ids) in &parts {
            for id in ids {
                builder = builder.bind(id.clone());
            }
        }
        let rows = builder
            .fetch_all(self.db())
            .await
            .map_err(|e| super::context("images", e))?;
        for row in &rows {
            out.insert(row.get_index::<String>(0)?, row.get_index::<String>(1)?);
        }
        Ok(out)
    }
}

/// `?, ?, ...` for `n` values, for the query builder in this module.
fn placeholders(n: usize) -> String {
    super::placeholders(n)
}

// --- why it matched ----------------------------------------------------------

/// Names the Field a hit matched in and, outside the title, a snippet of it
/// with the matching words marked.
fn explain(
    tier: i64,
    fs: &[Field],
    p: &super::normalize::ParsedQuery,
) -> (String, Option<Vec<Segment>>) {
    if tier < TIER_OTHER {
        return (FIELD_TITLE.to_string(), None);
    }
    if p.tokens.is_empty() {
        // An SxxEyy-only query matched on numbers, not text.
        return (FIELD_TITLE.to_string(), None);
    }
    let (common, telling) = required(p);
    for f in fs {
        if f.name == FIELD_SERIES && !p.has_sxe {
            continue;
        }
        let name = [FIELD_TITLE, FIELD_ORIGINAL_TITLE, FIELD_ALIAS, FIELD_SERIES]
            .contains(&f.name.as_str());
        if !field_matches(f, &telling, name) && !(name && field_matches(f, &common, name)) {
            continue;
        }
        if f.name == FIELD_TITLE {
            return (FIELD_TITLE.to_string(), None);
        }
        return (f.name.clone(), Some(snippet(&f.text, &p.tokens, name)));
    }
    (FIELD_TITLE.to_string(), None)
}

fn field_matches(f: &Field, tokens: &[String], name: bool) -> bool {
    let mut ws = words(&title_text(&f.text));
    ws.retain(|w| name || !is_common_word(w));
    for t in tokens {
        for w in &ws {
            if w.starts_with(t.as_str()) {
                return true;
            }
        }
    }
    false
}

/// How many words of context a snippet keeps around its first matching word:
/// before, and in total.
const SNIPPET_BEFORE: usize = 6;
/// See [`SNIPPET_BEFORE`].
const SNIPPET_WORDS: usize = 24;

/// Cuts a window of text around the first matching word and marks every word
/// that starts with a token. A common word is marked only in a `name`.
pub fn snippet(text: &str, tokens: &[String], name: bool) -> Vec<Segment> {
    struct Piece {
        text: String,
        word: bool,
        r#match: bool,
    }
    // Split into alternating words and separators, keeping the original text.
    let mut pieces: Vec<Piece> = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    for r in text.chars() {
        let w = is_letter(r) || is_digit(r) || is_apostrophe(r) || is_mn(r);
        if w != in_word {
            if !cur.is_empty() {
                pieces.push(Piece {
                    text: std::mem::take(&mut cur),
                    word: in_word,
                    r#match: false,
                });
            }
            in_word = w;
        }
        cur.push(r);
    }
    if !cur.is_empty() {
        pieces.push(Piece {
            text: cur,
            word: in_word,
            r#match: false,
        });
    }
    for pc in &mut pieces {
        if !pc.word {
            continue;
        }
        let folded = compact(&fold(&pc.text));
        if !name && is_common_word(&folded) {
            continue;
        }
        if tokens.iter().any(|t| folded.starts_with(t.as_str())) {
            pc.r#match = true;
        }
    }

    // Window, counted in words.
    let mut word_idx: Vec<usize> = Vec::new();
    let mut first: Option<usize> = None;
    for (i, pc) in pieces.iter().enumerate() {
        if pc.word {
            if pc.r#match && first.is_none() {
                first = Some(word_idx.len());
            }
            word_idx.push(i);
        }
    }
    if word_idx.is_empty() {
        return vec![Segment {
            text: text.to_string(),
            r#match: false,
        }];
    }
    let first = first.unwrap_or(0);
    let start_word = first.saturating_sub(SNIPPET_BEFORE);
    let end_word = (start_word + SNIPPET_WORDS).min(word_idx.len());
    let mut from = word_idx[start_word];
    let mut to = word_idx[end_word - 1] + 1;
    if start_word == 0 {
        from = 0;
    }
    if end_word == word_idx.len() {
        to = pieces.len();
    }

    let mut out: Vec<Segment> = Vec::new();
    let mut push = |s: &str, matched: bool| {
        if s.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last.r#match == matched {
                last.text.push_str(s);
                return;
            }
        }
        out.push(Segment {
            text: s.to_string(),
            r#match: matched,
        });
    };
    if from > 0 {
        push("…", false);
    }
    for pc in &pieces[from..to] {
        push(&pc.text, pc.r#match);
    }
    if to < pieces.len() {
        push("…", false);
    }
    out
}
