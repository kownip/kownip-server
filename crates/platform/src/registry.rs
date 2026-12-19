//! Matches a search query against small in-memory lists of named entries
//! (settings and pages), for the in-app and admin searches. Port of
//! `internal/platform/registry`.
//!
//! Names and labels match by word prefix or with a typo; descriptions match the
//! same way but rank lower, and without the common words ("from", "the").
//! Values are never searched.

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use crate::common_words::is_common_word;

/// One searchable item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// "setting" or "page".
    pub kind: String,
    /// The dotted key, for example `admin.settings.search.online_per_minute`.
    pub name: String,
    /// The short title.
    pub label: String,
    /// The description.
    pub description: String,
    /// The page the entry lives on.
    pub page: String,
}

/// The field a [`Match`] reports.
pub const FIELD_LABEL: &str = "label";
/// The field a [`Match`] reports.
pub const FIELD_NAME: &str = "name";
/// The field a [`Match`] reports.
pub const FIELD_DESCRIPTION: &str = "description";

/// One entry the query matched. Lower `score` is better.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// The entry.
    pub entry: Entry,
    /// The rank; lower is better.
    pub score: i32,
    /// [`FIELD_LABEL`], [`FIELD_NAME`] or [`FIELD_DESCRIPTION`].
    pub matched: &'static str,
    /// Whether the match needed a typo.
    pub typo: bool,
}

/// Returns the entries every query word matches, best first: label or name
/// before description, exact prefixes before typos, then by label.
pub fn search(entries: &[Entry], query: &str) -> Vec<Match> {
    let tokens = words(query);
    if tokens.is_empty() {
        return Vec::new();
    }
    let telling = |word: &String| !is_common_word(word);
    let telling_tokens: Vec<String> = tokens.iter().filter(|t| telling(t)).cloned().collect();
    let mut out = Vec::new();
    for entry in entries {
        let mut label = words(&entry.label);
        label.extend(words(&entry.name.replace('_', " ")));
        if let Some(typo) = all_match(&tokens, &label) {
            let matched = matched_title(&tokens, entry);
            out.push(Match {
                entry: entry.clone(),
                score: score(0, typo),
                matched,
                typo,
            });
            continue;
        }
        if telling_tokens.is_empty() {
            continue;
        }
        let mut with_description = label;
        with_description.extend(words(&entry.description).into_iter().filter(telling));
        if let Some(typo) = all_match(&telling_tokens, &with_description) {
            out.push(Match {
                entry: entry.clone(),
                score: score(2, typo),
                matched: FIELD_DESCRIPTION,
                typo,
            });
        }
    }
    out.sort_by(|a, b| {
        a.score
            .cmp(&b.score)
            .then_with(|| a.entry.label.cmp(&b.entry.label))
            .then_with(|| a.entry.name.cmp(&b.entry.name))
    });
    out
}

fn score(base: i32, typo: bool) -> i32 {
    if typo {
        base + 1
    } else {
        base
    }
}

fn matched_title(tokens: &[String], entry: &Entry) -> &'static str {
    if all_match(tokens, &words(&entry.label)).is_some() {
        return FIELD_LABEL;
    }
    FIELD_NAME
}

/// Whether every token matches some word, and whether any needed a typo.
fn all_match(tokens: &[String], ws: &[String]) -> Option<bool> {
    let mut typo = false;
    for token in tokens {
        let mut exact = false;
        let mut fuzzy = false;
        for w in ws {
            if w.starts_with(token.as_str()) {
                exact = true;
                break;
            }
            if !fuzzy && typo_match(token, w) {
                fuzzy = true;
            }
        }
        if !exact && !fuzzy {
            return None;
        }
        if !exact {
            typo = true;
        }
    }
    Some(typo)
}

/// Whether `t` is within the allowed edit distance of `w` or of `w`'s prefix of
/// `t`'s length: none below 4 runes, 1 up to 7, 2 from 8. Words of fewer than 5
/// runes never take a typo, so "usres" finds "users" but not "uses". The first
/// letter must be the same: people rarely mistype it, and without this rule
/// "gore" finds "foreign" (through its prefix "fore").
fn typo_match(t: &str, w: &str) -> bool {
    let tr: Vec<char> = t.chars().collect();
    let wr: Vec<char> = w.chars().collect();
    if wr.len() < 5 || tr.first() != wr.first() {
        return false;
    }
    let allowed = match tr.len() {
        n if n >= 8 => 2,
        n if n >= 4 => 1,
        _ => 0,
    };
    if allowed == 0 {
        return false;
    }
    if distance(&tr, &wr) <= allowed {
        return true;
    }
    if wr.len() > tr.len() {
        return distance(&tr, &wr[..tr.len()]) <= allowed;
    }
    false
}

/// The optimal string alignment distance (Levenshtein plus adjacent
/// transpositions).
fn distance(a: &[char], b: &[char]) -> usize {
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// Folds `s` (case, accents) and splits it on everything that is not a letter
/// or digit.
fn words(s: &str) -> Vec<String> {
    let mut out = String::new();
    for c in s.nfd() {
        if is_combining_mark(c) || c == '\'' {
            continue;
        }
        if c.is_alphabetic() || c.is_numeric() {
            // Go folds with unicode.ToLower, one rune at a time; take the first
            // char of Rust's full lowercase mapping, which is the same simple
            // mapping for every character a registry name uses.
            out.push(c.to_lowercase().next().unwrap_or(c));
        } else {
            out.push(' ');
        }
    }
    out.split_whitespace().map(str::to_string).collect()
}

/// Sorts matches by their stable order, exposed for callers that merge lists.
pub fn sort_matches(matches: &mut [Match]) {
    matches.sort_by(|a, b| {
        a.score
            .cmp(&b.score)
            .then_with(|| a.entry.label.cmp(&b.entry.label))
            .then_with(|| a.entry.name.cmp(&b.entry.name))
    });
}

/// The scope of a settings name: `user` or `admin`, the first dotted segment.
pub fn scope_of(name: &str) -> &str {
    name.split('.').next().unwrap_or("")
}

/// The area of a settings name `<scope>.settings.<area>.<key>`: the third
/// dotted segment, or empty for a shorter name.
pub fn area_of(name: &str) -> &str {
    name.split('.').nth(2).unwrap_or("")
}

/// Searches settings with the dotted query rules:
///
/// - A leading `kownip` word is ignored, so `KOWNIP_PLAYBACK_LINK_TTL` and
///   `playback link ttl` are the same query.
/// - `user.` and `admin.` limit the scope. `settings` is never typed.
/// - `<area>.` lists the area; `<area>.<words>` matches the words inside it.
///   The area is an exact or prefix match and takes no typo; the words after it
///   do.
/// - A dotted query whose area matches nothing finds nothing.
/// - A query with no dot matches the words anywhere (see [`search`]).
///
/// A bare `.` matches nothing: the area list comes from [`areas`].
pub fn search_scoped(entries: &[Entry], query: &str) -> Vec<Match> {
    let query = query.trim();
    if !query.contains('.') {
        return search(entries, strip_product(query));
    }
    let mut parts: Vec<&str> = query.split('.').map(str::trim).collect();
    if parts[0].eq_ignore_ascii_case("kownip") {
        parts.remove(0);
    }
    let mut scope = "";
    if let Some(first) = parts.first() {
        let lower = first.to_ascii_lowercase();
        if (lower == "user" || lower == "admin") && parts.len() > 1 {
            scope = if lower == "user" { "user" } else { "admin" };
            parts.remove(0);
        }
    }
    if parts
        .first()
        .is_some_and(|p| p.eq_ignore_ascii_case("settings"))
        && parts.len() > 1
    {
        parts.remove(0);
    }
    let area = parts.first().map(|p| p.to_lowercase()).unwrap_or_default();
    let text = parts[parts.len().min(1)..].join(" ");
    let in_scope = |e: &&Entry| scope.is_empty() || scope_of(&e.name) == scope;
    if area.is_empty() {
        if scope.is_empty() {
            return Vec::new();
        }
        return listed(entries.iter().filter(in_scope), &text);
    }
    let in_area: Vec<Entry> = entries
        .iter()
        .filter(in_scope)
        .filter(|e| area_of(&e.name).starts_with(area.as_str()))
        .cloned()
        .collect();
    if in_area.is_empty() {
        return Vec::new();
    }
    listed(in_area.iter(), &text)
}

/// Every entry of `entries` when `text` is blank, else the ones `text` matches.
fn listed<'a>(entries: impl Iterator<Item = &'a Entry>, text: &str) -> Vec<Match> {
    let list: Vec<Entry> = entries.cloned().collect();
    if !words(text).is_empty() {
        return search(&list, text);
    }
    let mut out: Vec<Match> = list
        .into_iter()
        .map(|entry| Match {
            entry,
            score: 0,
            matched: FIELD_NAME,
            typo: false,
        })
        .collect();
    out.sort_by(|a, b| a.entry.name.cmp(&b.entry.name));
    out
}

/// Drops a leading `kownip` word from `query`.
fn strip_product(query: &str) -> &str {
    let lower = query.to_ascii_lowercase();
    match lower.strip_prefix("kownip") {
        Some(rest) if rest.is_empty() || !rest.starts_with(|c: char| c.is_alphanumeric()) => {
            query[6..].trim_start_matches(|c: char| !c.is_alphanumeric())
        }
        _ => query,
    }
}

/// The areas of `entries` with the entries in each, sorted by area, for the
/// suggestion list.
pub fn areas(entries: &[Entry]) -> Vec<(String, Vec<Entry>)> {
    let mut map: std::collections::BTreeMap<String, Vec<Entry>> = std::collections::BTreeMap::new();
    for e in entries {
        let area = area_of(&e.name);
        if !area.is_empty() {
            map.entry(area.to_string()).or_default().push(e.clone());
        }
    }
    let mut out: Vec<(String, Vec<Entry>)> = map.into_iter().collect();
    for (_, list) in &mut out {
        list.sort_by(|a, b| a.name.cmp(&b.name));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(matches: &[Match]) -> Vec<String> {
        matches.iter().map(|m| m.entry.name.clone()).collect()
    }

    fn settings() -> Vec<Entry> {
        let e = |name: &str, label: &str, description: &str| Entry {
            kind: "setting".into(),
            name: name.into(),
            label: label.into(),
            description: description.into(),
            page: area_of(name).into(),
        };
        vec![
            e(
                "user.settings.playback.audio_language",
                "Default audio language",
                "Audio track.",
            ),
            e(
                "user.settings.appearance.scheme",
                "Colour scheme",
                "Light or dark.",
            ),
            e(
                "admin.settings.playback.link_ttl",
                "Playback link lifetime",
                "How long a link lasts.",
            ),
            e(
                "admin.settings.playback.segment_duration_ms",
                "Segment length",
                "Segment size.",
            ),
            e(
                "admin.settings.server.log_level",
                "Log level",
                "The log level.",
            ),
        ]
    }

    #[test]
    fn a_common_word_matches_no_description() {
        let all = settings();
        for (q, want) in [
            ("or", &[][..]),
            (
                "a",
                &[
                    "user.settings.playback.audio_language",
                    "user.settings.appearance.scheme",
                ][..],
            ),
            ("the", &[]),
            ("light or dark", &["user.settings.appearance.scheme"]),
            ("dark and light", &["user.settings.appearance.scheme"]),
        ] {
            let mut got = names(&search(&all, q));
            let mut want: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
            got.retain(|n| !n.starts_with("admin."));
            got.sort();
            want.sort();
            assert_eq!(got, want, "search({q:?})");
        }
    }

    #[test]
    fn scoped_search_follows_the_dotted_rules() {
        let all = settings();
        let tests: &[(&str, &[&str])] = &[
            // an area lists its keys, both scopes
            (
                "playback.",
                &[
                    "admin.settings.playback.link_ttl",
                    "admin.settings.playback.segment_duration_ms",
                    "user.settings.playback.audio_language",
                ],
            ),
            // an area prefix
            (
                "play.",
                &[
                    "admin.settings.playback.link_ttl",
                    "admin.settings.playback.segment_duration_ms",
                    "user.settings.playback.audio_language",
                ],
            ),
            // area plus words
            ("playback.link", &["admin.settings.playback.link_ttl"]),
            // a typo applies only after the area
            (
                "playback.langauge",
                &["user.settings.playback.audio_language"],
            ),
            ("playbak.link", &[]),
            // scope
            (
                "user.",
                &[
                    "user.settings.appearance.scheme",
                    "user.settings.playback.audio_language",
                ],
            ),
            ("user.playback.", &["user.settings.playback.audio_language"]),
            ("admin.playback.link", &["admin.settings.playback.link_ttl"]),
            // the settings segment may be typed
            (
                "admin.settings.server.",
                &["admin.settings.server.log_level"],
            ),
            // product prefix and env style
            (
                "KOWNIP_PLAYBACK_LINK_TTL",
                &["admin.settings.playback.link_ttl"],
            ),
            (
                "kownip playback link ttl",
                &["admin.settings.playback.link_ttl"],
            ),
            ("playback link ttl", &["admin.settings.playback.link_ttl"]),
            // an unknown area finds nothing
            ("nothing.level", &[]),
            // a bare dot lists nothing
            (".", &[]),
        ];
        for (q, want) in tests {
            let got = names(&search_scoped(&all, q));
            let want: Vec<String> = want.iter().map(|s| (*s).to_string()).collect();
            assert_eq!(got, want, "search_scoped({q:?})");
        }
    }
}
