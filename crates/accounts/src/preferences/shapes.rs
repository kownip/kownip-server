//! The value shape of each preference key. A document is a JSON object with
//! `version: 1`, and only the fields its key names, each with a checked type,
//! range or set of values. Every field is optional (absent means the client's
//! default), so a client saves only what the person changed. A field the key
//! does not name is refused: a new field needs a release of moss that names it.

use moss_platform::timestamp::Timestamp;
use std::collections::HashSet;

use serde_json::{Map, Value};

use moss_platform::api::{self, Expected, Got, Invalid};

/// The shapes. One per key; the keys that carry an id share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Appearance,
    SubtitleStyle,
    Playback,
    Language,
    ItemSubtitle,
    SeriesPlayback,
    Browse,
    SwipeActions,
    RecentSearches,
    Calendar,
    Discover,
    Home,
    Badges,
    AdminPortal,
}

type Check = std::result::Result<(), api::Error>;

/// The longest language string and id accepted.
const MAX_LANGUAGE: usize = 32;
const MAX_ID: usize = 128;
/// Most library ids pinned to Browse.
pub(super) const MAX_PINS: usize = 100;
/// Most rows in the person's own order of Home, and most rows in `shownRows`.
/// The client keeps the ids of rows that the person cannot see now, so this is
/// more than Home ever shows.
pub(super) const MAX_HOME_ROWS: usize = 200;
/// Most widgets on the portal's Dashboard, and the longest name of a widget and
/// of a size. The portal knows the names; moss checks only how they are written.
pub(super) const MAX_WIDGETS: usize = 60;
const MAX_WIDGET_NAME: usize = 32;
/// Most recent searches kept, and the longest one.
pub(super) const MAX_RECENT: usize = 20;
pub(super) const MAX_QUERY_CHARS: usize = 200;

const SCHEMES: &[&str] = &["moss", "ocean", "canyon", "nebula", "blossom"];
const CARD_SIZES: &[&str] = &["compact", "medium", "large", "x-large"];
const SEARCH_VIEWS: &[&str] = &["list", "cards"];
const SUBTITLE_MODES: &[&str] = &["off", "foreign_only", "always"];
const SWIPE_ACTIONS: &[&str] = &["none", "play", "restart", "watched", "search"];
const DISCOVER_TYPES: &[&str] = &["movies", "shows"];
const DISCOVER_SEASONS: &[&str] = &["winter", "spring", "summer", "fall"];
/// How the Discover page shows its titles.
const DISCOVER_VIEWS: &[&str] = &["bands", "shelves"];
/// The most pins on the Discover page.
const MAX_TOPICS: usize = 20;
const CALENDAR_VIEWS: &[&str] = &["month", "week", "list"];
const ROW_KINDS: &[&str] = &["row", "collection", "library"];
const WEEK_STARTS: &[&str] = &["auto", "sunday", "monday"];
/// The badges a poster can show; the names are the fields of `TitleBadges`
/// and of the title (`content_rating`), and `new`.
const BADGES: &[&str] = &[
    "resolution",
    "hdr",
    "audio",
    "multi_audio",
    "rating",
    "content_rating",
    "status",
    "unwatched",
    "new",
];
const BADGE_CORNERS: &[&str] = &["top-left", "top-right", "bottom-left"];
const BADGE_LOOKS: &[&str] = &["dark", "light", "accent"];
const FONTS: &[&str] = &["sans", "serif", "rounded", "mono", "dyslexia"];
const EDGES: &[&str] = &["none", "outline", "outline-shadow", "shadow", "raised"];
const REFRESH_SECONDS: &[i64] = &[0, 5, 15, 60];
const SEEK_SECONDS: &[i64] = &[5, 10, 15, 30];
const QUALITIES: &[&str] = &["auto", "original", "1080p", "720p", "480p"];
const HIDE_CONTROLS_SECONDS: &[i64] = &[0, 2, 3, 5];

impl Shape {
    /// Checks `object` against the shape.
    pub(super) fn check(self, object: &Map<String, Value>) -> Check {
        match self {
            Shape::Appearance => appearance(object),
            Shape::SubtitleStyle => subtitle_style(object),
            Shape::Playback => playback(object),
            Shape::Language => language_document(object),
            Shape::ItemSubtitle => item_subtitle(object),
            Shape::SeriesPlayback => series_playback(object),
            Shape::Browse => browse(object),
            Shape::SwipeActions => swipe_actions(object),
            Shape::RecentSearches => recent_searches(object),
            Shape::Calendar => calendar(object),
            Shape::Discover => discover(object),
            Shape::Home => home(object),
            Shape::Badges => badges(object),
            Shape::AdminPortal => admin_portal(object),
        }
    }
}

fn fail(field: String, expected: Expected, got: Got, message: String) -> api::Error {
    Invalid::new(field, expected, got).error(crate::codes::INVALID_PREFERENCE, message)
}

fn join(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.to_string()
    } else {
        format!("{path}.{name}")
    }
}

/// `value` must be an object that names only `fields` (and `version` at the top).
fn object<'a>(
    value: &'a Value,
    path: &str,
    fields: &[&str],
) -> std::result::Result<&'a Map<String, Value>, api::Error> {
    let Value::Object(map) = value else {
        return Err(fail(
            path.to_string(),
            Expected::Object,
            Got::Invalid,
            format!("{path} must be a JSON object"),
        ));
    };
    unknown_fields(map, path, fields)?;
    Ok(map)
}

fn unknown_fields(map: &Map<String, Value>, path: &str, fields: &[&str]) -> Check {
    for name in map.keys() {
        if !fields.contains(&name.as_str()) && !(path.is_empty() && name == "version") {
            let field = join(path, name);
            return Err(fail(
                field.clone(),
                Expected::Object,
                Got::Unknown,
                format!("{field} is not a field of this preference"),
            ));
        }
    }
    Ok(())
}

/// The top level: `version` is exactly 1, and nothing but `fields` besides it.
fn top(map: &Map<String, Value>, fields: &[&str]) -> Check {
    unknown_fields(map, "", fields)?;
    if map.get("version").and_then(Value::as_i64) != Some(1) {
        return Err(
            Invalid::new("value.version", Expected::Integer, Got::OutOfRange)
                .range(1, 1)
                .error(crate::codes::INVALID_PREFERENCE, "version must be 1"),
        );
    }
    Ok(())
}

fn one_of(
    map: &Map<String, Value>,
    path: &str,
    name: &'static str,
    allowed: &'static [&'static str],
) -> Check {
    let Some(value) = map.get(name) else {
        return Ok(());
    };
    if value.as_str().is_some_and(|text| allowed.contains(&text)) {
        return Ok(());
    }
    let field = join(path, name);
    Err(Invalid::new(field.clone(), Expected::OneOf, Got::Unknown)
        .allowed(allowed.iter().copied())
        .error(
            crate::codes::INVALID_PREFERENCE,
            format!("{field} is not one of its allowed values"),
        ))
}

fn one_of_i64(
    map: &Map<String, Value>,
    path: &str,
    name: &'static str,
    allowed: &'static [i64],
    allowed_labels: &'static [&'static str],
    message: &'static str,
) -> Check {
    let Some(value) = map.get(name) else {
        return Ok(());
    };
    if value.as_i64().is_some_and(|n| allowed.contains(&n)) {
        return Ok(());
    }
    let field = join(path, name);
    Err(Invalid::new(field, Expected::OneOf, Got::Unknown)
        .allowed(allowed_labels.iter().copied())
        .error(crate::codes::INVALID_PREFERENCE, message))
}

fn boolean(map: &Map<String, Value>, path: &str, name: &str) -> Check {
    match map.get(name) {
        None | Some(Value::Bool(_)) => Ok(()),
        Some(_) => {
            let field = join(path, name);
            Err(fail(
                field.clone(),
                Expected::OneOf,
                Got::Invalid,
                format!("{field} must be true or false"),
            ))
        }
    }
}

/// A number in `min..=max` (finite, whole or not).
fn number(map: &Map<String, Value>, path: &str, name: &str, min: f64, max: f64) -> Check {
    let Some(value) = map.get(name) else {
        return Ok(());
    };
    let field = join(path, name);
    let Some(n) = value.as_f64().filter(|n| n.is_finite()) else {
        return Err(
            Invalid::new(field.clone(), Expected::Integer, Got::NotANumber).error(
                crate::codes::INVALID_PREFERENCE,
                format!("{field} must be a number"),
            ),
        );
    };
    if n < min || n > max {
        return Err(
            Invalid::new(field.clone(), Expected::Integer, Got::OutOfRange)
                .range(min as i64, max as i64)
                .error(
                    crate::codes::INVALID_PREFERENCE,
                    format!("{field} must be from {min} to {max}"),
                ),
        );
    }
    Ok(())
}

/// A whole number in `min..=max`.
fn whole(map: &Map<String, Value>, path: &str, name: &str, min: i64, max: i64) -> Check {
    let Some(value) = map.get(name) else {
        return Ok(());
    };
    let field = join(path, name);
    match value.as_i64() {
        Some(n) if (min..=max).contains(&n) => Ok(()),
        Some(_) => Err(
            Invalid::new(field.clone(), Expected::Integer, Got::OutOfRange)
                .range(min, max)
                .error(
                    crate::codes::INVALID_PREFERENCE,
                    format!("{field} must be from {min} to {max}"),
                ),
        ),
        None => Err(
            Invalid::new(field.clone(), Expected::Integer, Got::NotANumber).error(
                crate::codes::INVALID_PREFERENCE,
                format!("{field} must be a whole number"),
            ),
        ),
    }
}

/// Text of 1 to `max` characters that satisfies `ok`.
fn text(
    map: &Map<String, Value>,
    path: &str,
    name: &str,
    max: usize,
    what: &str,
    ok: impl Fn(&str) -> bool,
) -> Check {
    let Some(value) = map.get(name) else {
        return Ok(());
    };
    let field = join(path, name);
    let Some(s) = value.as_str() else {
        return Err(
            Invalid::new(field.clone(), Expected::String, Got::Invalid).error(
                crate::codes::INVALID_PREFERENCE,
                format!("{field} must be text"),
            ),
        );
    };
    if s.chars().count() > max {
        return Err(Invalid::new(field.clone(), Expected::String, Got::TooLong)
            .range(1, max)
            .error(
                crate::codes::INVALID_PREFERENCE,
                format!("{field} is longer than {max} characters"),
            ));
    }
    if s.is_empty() || !ok(s) {
        return Err(Invalid::new(field.clone(), Expected::String, Got::Invalid)
            .range(1, max)
            .error(
                crate::codes::INVALID_PREFERENCE,
                format!("{field} must be {what}"),
            ));
    }
    Ok(())
}

/// `original`, `none`, or a language code with optional subtags
/// (`en`, `jpn`, `pt-BR`).
fn language_ok(s: &str) -> bool {
    if s == "original" || s == "none" {
        return true;
    }
    let mut parts = s.split(['-', '_']);
    let base = parts.next().unwrap_or("");
    (2..=3).contains(&base.len())
        && base.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn language(map: &Map<String, Value>, path: &str, name: &str) -> Check {
    text(
        map,
        path,
        name,
        MAX_LANGUAGE,
        "`original`, `none` or a language code such as en or pt-BR",
        language_ok,
    )
}

/// An id: letters, digits, underscores or hyphens.
fn id_ok(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn color(map: &Map<String, Value>, path: &str, name: &str) -> Check {
    text(map, path, name, 7, "a colour such as #ffffff", |s| {
        s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
    })
}

fn sub<'a>(
    map: &'a Map<String, Value>,
    path: &str,
    name: &str,
    fields: &[&str],
) -> std::result::Result<Option<&'a Map<String, Value>>, api::Error> {
    match map.get(name) {
        None => Ok(None),
        Some(value) => object(value, &join(path, name), fields).map(Some),
    }
}

fn appearance(map: &Map<String, Value>) -> Check {
    top(
        map,
        &[
            "scheme",
            "cardSize",
            "keyboardHelpButton",
            "keyboardTipsDisabled",
        ],
    )?;
    one_of(map, "", "scheme", SCHEMES)?;
    one_of(map, "", "cardSize", CARD_SIZES)?;
    boolean(map, "", "keyboardHelpButton")?;
    boolean(map, "", "keyboardTipsDisabled")
}

/// The overrides of the subtitle style: the layer of the account.
fn subtitle_overrides(map: &Map<String, Value>, path: &str) -> Check {
    number(map, path, "size", 2.0, 12.0)?;
    one_of(map, path, "font", FONTS)?;
    color(map, path, "color")?;
    one_of(map, path, "edge", EDGES)?;
    color(map, path, "edgeColor")?;
    number(map, path, "edgeSize", 0.5, 3.0)?;
    number(map, path, "edgeAngle", 0.0, 360.0)?;
    number(map, path, "position", 0.0, 80.0)?;
    boolean(map, path, "overrideEmbedded")?;
    if let Some(background) = sub(map, path, "background", &["color", "opacity", "padding"])? {
        let path = join(path, "background");
        color(background, &path, "color")?;
        number(background, &path, "opacity", 0.0, 1.0)?;
        number(background, &path, "padding", 0.0, 1.0)?;
    }
    Ok(())
}

const STYLE_FIELDS: &[&str] = &[
    "size",
    "font",
    "color",
    "edge",
    "edgeColor",
    "edgeSize",
    "edgeAngle",
    "position",
    "overrideEmbedded",
    "background",
];

/// The subtitle style of the account: the preset and its overrides. The
/// layer of one device stays on that device.
fn subtitle_style(map: &Map<String, Value>) -> Check {
    top(map, &["preset", "account"])?;
    text(map, "", "preset", 64, "a preset name", |_| true)?;
    if let Some(account) = sub(map, "", "account", STYLE_FIELDS)? {
        subtitle_overrides(account, "account")?;
    }
    Ok(())
}

fn playback(map: &Map<String, Value>) -> Check {
    top(
        map,
        &[
            "audio",
            "subtitles",
            "autoplay_next_episode",
            "seek_seconds",
            "quality",
            "hide_controls_seconds",
            "skip_buttons",
            "remember_volume",
        ],
    )?;
    if let Some(audio) = sub(map, "", "audio", &["language"])? {
        language(audio, "audio", "language")?;
    }
    if let Some(subtitles) = sub(map, "", "subtitles", &["mode", "language"])? {
        one_of(subtitles, "subtitles", "mode", SUBTITLE_MODES)?;
        language(subtitles, "subtitles", "language")?;
    }
    boolean(map, "", "autoplay_next_episode")?;
    boolean(map, "", "skip_buttons")?;
    boolean(map, "", "remember_volume")?;
    one_of(map, "", "quality", QUALITIES)?;
    one_of_i64(
        map,
        "",
        "hide_controls_seconds",
        HIDE_CONTROLS_SECONDS,
        &["0", "2", "3", "5"],
        "hide_controls_seconds must be 0, 2, 3 or 5",
    )?;
    one_of_i64(
        map,
        "",
        "seek_seconds",
        SEEK_SECONDS,
        &["5", "10", "15", "30"],
        "seek_seconds must be 5, 10, 15 or 30",
    )
}

/// `audio-language` and `subtitle-language`.
fn language_document(map: &Map<String, Value>) -> Check {
    top(map, &["language"])?;
    language(map, "", "language")
}

/// The choices for one item: a subtitle pick, the audio language and the audio
/// track picked of one file.
fn item_subtitle(map: &Map<String, Value>) -> Check {
    top(
        map,
        &[
            "pick",
            "fileId",
            "audioLanguage",
            "audioTrack",
            "audioFileId",
        ],
    )?;
    text(map, "", "fileId", MAX_ID, "a file id", id_ok)?;
    language(map, "", "audioLanguage")?;
    whole(map, "", "audioTrack", 1, 4096)?;
    text(map, "", "audioFileId", MAX_ID, "a file id", id_ok)?;
    if map.contains_key("audioTrack") != map.contains_key("audioFileId") {
        return Err(fail(
            "audioTrack".to_string(),
            Expected::Object,
            Got::Invalid,
            "audioTrack and audioFileId must both be set or both be left out".to_string(),
        ));
    }
    if let Some(pick) = sub(map, "", "pick", &["off", "track", "burn"])? {
        if pick.len() != 1 {
            return Err(fail(
                "pick".to_string(),
                Expected::Object,
                Got::Invalid,
                "pick must have exactly one of off, track or burn".to_string(),
            ));
        }
        if let Some(off) = pick.get("off") {
            if off != &Value::Bool(true) {
                return Err(fail(
                    "pick.off".to_string(),
                    Expected::OneOf,
                    Got::Invalid,
                    "pick.off must be true".to_string(),
                ));
            }
        }
        whole(pick, "pick", "track", 1, 4096)?;
        whole(pick, "pick", "burn", 1, 4096)?;
    }
    Ok(())
}

fn series_playback(map: &Map<String, Value>) -> Check {
    top(map, &["audioLanguage", "subtitleLanguage"])?;
    language(map, "", "audioLanguage")?;
    language(map, "", "subtitleLanguage")
}

fn browse(map: &Map<String, Value>) -> Check {
    top(map, &["pinnedLibraries", "searchView"])?;
    one_of(map, "", "searchView", SEARCH_VIEWS)?;
    if let Some(pins) = map.get("pinnedLibraries") {
        let list = list(pins, "pinnedLibraries", MAX_PINS)?;
        for (i, pin) in list.iter().enumerate() {
            let field = format!("pinnedLibraries[{i}]");
            match pin.as_str() {
                Some(id) if (1..=MAX_ID).contains(&id.len()) && id_ok(id) => {}
                _ => {
                    return Err(fail(
                        field.clone(),
                        Expected::String,
                        Got::Invalid,
                        format!("{field} must be a library id"),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn list<'a>(
    value: &'a Value,
    path: &str,
    max: usize,
) -> std::result::Result<&'a Vec<Value>, api::Error> {
    let Value::Array(items) = value else {
        return Err(fail(
            path.to_string(),
            Expected::List,
            Got::Invalid,
            format!("{path} must be a list"),
        ));
    };
    if items.len() > max {
        return Err(Invalid::new(path.to_string(), Expected::List, Got::TooLong)
            .max(max)
            .error(
                crate::codes::INVALID_PREFERENCE,
                format!("{path} has more than {max} items"),
            ));
    }
    Ok(items)
}

fn swipe_actions(map: &Map<String, Value>) -> Check {
    top(map, &["leftShort", "leftLong", "rightShort", "rightLong"])?;
    one_of(map, "", "leftShort", SWIPE_ACTIONS)?;
    one_of(map, "", "leftLong", SWIPE_ACTIONS)?;
    one_of(map, "", "rightShort", SWIPE_ACTIONS)?;
    one_of(map, "", "rightLong", SWIPE_ACTIONS)
}

/// Home: what it shows, and the order of its rows. Where a row is
/// (`customOrder`) and whether it shows (`shownRows`) are two facts: neither
/// says anything about the other. moss does not check that a row exists: a
/// library can be deleted, and access to one can come back.
fn home(map: &Map<String, Value>) -> Check {
    top(map, &["heroBanner", "customOrder", "shownRows"])?;
    boolean(map, "", "heroBanner")?;
    custom_order(map)?;
    shown_rows(map)
}

fn custom_order(map: &Map<String, Value>) -> Check {
    let Some(order) = map.get("customOrder") else {
        return Ok(());
    };
    let mut seen = HashSet::new();
    for (i, row) in list(order, "customOrder", MAX_HOME_ROWS)?
        .iter()
        .enumerate()
    {
        let field = format!("customOrder[{i}]");
        let Some(row) = row.as_str().filter(|row| home_row_ok(row)) else {
            return Err(fail(
                field.clone(),
                Expected::String,
                Got::Invalid,
                format!("{field} must be a row such as library:5f2c"),
            ));
        };
        if !seen.insert(row) {
            return Err(fail(
                field.clone(),
                Expected::String,
                Got::Invalid,
                format!("{field} is in the order twice"),
            ));
        }
    }
    Ok(())
}

/// The rows that the person turned on or off. A row that is not named has its
/// own default.
fn shown_rows(map: &Map<String, Value>) -> Check {
    const FIELD: &str = "shownRows";
    let Some(rows) = map.get(FIELD) else {
        return Ok(());
    };
    let Value::Object(rows) = rows else {
        return Err(fail(
            FIELD.to_string(),
            Expected::Object,
            Got::Invalid,
            format!("{FIELD} must be a JSON object"),
        ));
    };
    if rows.len() > MAX_HOME_ROWS {
        return Err(
            Invalid::new(FIELD.to_string(), Expected::Object, Got::TooLong)
                .max(MAX_HOME_ROWS)
                .error(
                    crate::codes::INVALID_PREFERENCE,
                    format!("{FIELD} has more than {MAX_HOME_ROWS} rows"),
                ),
        );
    }
    for row in rows.keys() {
        if !home_row_ok(row) {
            return Err(fail(
                join(FIELD, row),
                Expected::String,
                Got::Invalid,
                format!("each name in {FIELD} must be a row such as library:5f2c"),
            ));
        }
        boolean(rows, FIELD, row)?;
    }
    Ok(())
}

/// A row of Home: its kind, a colon and its id.
fn home_row_ok(row: &str) -> bool {
    row.split_once(':').is_some_and(|(kind, id)| {
        ROW_KINDS.contains(&kind) && (1..=MAX_ID).contains(&id.len()) && id_ok(id)
    })
}

fn calendar(map: &Map<String, Value>) -> Check {
    top(map, &["enabled", "view", "weekStart", "specials"])?;
    boolean(map, "", "enabled")?;
    one_of(map, "", "view", CALENDAR_VIEWS)?;
    one_of(map, "", "weekStart", WEEK_STARTS)?;
    boolean(map, "", "specials")
}

/// `pinned` holds what the user pinned on the Discover page, in their order.
/// Which languages, genres and studios there are is for that page to know.
fn discover(map: &Map<String, Value>) -> Check {
    top(map, &["pinned", "view"])?;
    one_of(map, "", "view", DISCOVER_VIEWS)?;
    let Some(pinned) = map.get("pinned") else {
        return Ok(());
    };
    let pinned = list(pinned, "pinned", MAX_TOPICS)?;
    for (i, pin) in pinned.iter().enumerate() {
        let path = format!("pinned[{i}]");
        let pin_map = object(
            pin,
            &path,
            &["type", "genre", "studio", "language", "era", "rating"],
        )?;
        if !pin_map.contains_key("type") {
            return Err(fail(
                join(&path, "type"),
                Expected::OneOf,
                Got::Missing,
                format!("{path} needs a type"),
            ));
        }
        one_of(pin_map, &path, "type", DISCOVER_TYPES)?;
        let is_year = |year: &str| {
            let plain = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
            plain && (year.starts_with("19") || year.starts_with("20"))
        };
        let is_era = |id: &str| {
            let season = id.split_once('-');
            let decade = id.strip_suffix("0s").map(|decade| format!("{decade}0"));
            let is_day = |day: &str| {
                let at = Timestamp::parse_rfc3339(&format!("{day}T00:00:00Z"));
                let is_real = at.is_some_and(|at| at.rfc3339().starts_with(day));
                is_real && day.get(..4).is_some_and(is_year)
            };
            if let Some((first, last)) = id.split_once("..") {
                return is_day(first) && is_day(last) && first <= last;
            }
            ["latest", "before-1980"].contains(&id)
                || is_year(id)
                || decade.is_some_and(|first| is_year(&first) && *first >= *"1980")
                || season.is_some_and(|(s, y)| DISCOVER_SEASONS.contains(&s) && is_year(y))
        };
        text(pin_map, &path, "era", 22, "the id of an era", is_era)?;
        whole(pin_map, &path, "rating", 6, 8)?;
        let is_code = |code: &str| code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase());
        text(pin_map, &path, "language", 2, "an ISO 639-1 code", is_code)?;
        let is_slug = |id: &str| {
            let plain = |b: u8| b.is_ascii_lowercase() || b == b'-';
            !id.is_empty() && id.bytes().all(plain)
        };
        text(pin_map, &path, "genre", 40, "the id of a genre", is_slug)?;
        let is_studio = |id: &str| {
            let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
            !id.is_empty() && id.bytes().all(plain)
        };
        text(
            pin_map,
            &path,
            "studio",
            40,
            "the id of a studio",
            is_studio,
        )?;
        if pinned[..i].contains(pin) {
            return Err(fail(
                path.clone(),
                Expected::Object,
                Got::Invalid,
                format!("{path} is pinned twice"),
            ));
        }
    }
    Ok(())
}

/// `show` holds the badges that are on, in their order: each one once.
fn badges(map: &Map<String, Value>) -> Check {
    top(map, &["enabled", "show", "corner", "look", "ratingIn"])?;
    boolean(map, "", "enabled")?;
    if let Some(places) = sub(map, "", "ratingIn", &["discover", "home"])? {
        boolean(places, "ratingIn", "discover")?;
        boolean(places, "ratingIn", "home")?;
    }
    one_of(map, "", "corner", BADGE_CORNERS)?;
    one_of(map, "", "look", BADGE_LOOKS)?;
    let Some(show) = map.get("show") else {
        return Ok(());
    };
    let show = list(show, "show", BADGES.len())?;
    for (i, badge) in show.iter().enumerate() {
        let field = format!("show[{i}]");
        if !badge.as_str().is_some_and(|name| BADGES.contains(&name)) {
            return Err(Invalid::new(field.clone(), Expected::OneOf, Got::Unknown)
                .allowed(BADGES.iter().copied())
                .error(
                    crate::codes::INVALID_PREFERENCE,
                    format!("{field} is not a badge"),
                ));
        }
        if show[..i].contains(badge) {
            return Err(fail(
                field.clone(),
                Expected::OneOf,
                Got::Invalid,
                format!("{field} is in the list twice"),
            ));
        }
    }
    Ok(())
}

fn recent_searches(map: &Map<String, Value>) -> Check {
    top(map, &["items"])?;
    let Some(items) = map.get("items") else {
        return Ok(());
    };
    for (i, item) in list(items, "items", MAX_RECENT)?.iter().enumerate() {
        let field = format!("items[{i}]");
        let Some(query) = item.as_str() else {
            return Err(fail(
                field.clone(),
                Expected::String,
                Got::Invalid,
                format!("{field} must be text"),
            ));
        };
        if query.chars().count() > MAX_QUERY_CHARS {
            return Err(Invalid::new(field.clone(), Expected::String, Got::TooLong)
                .range(1, MAX_QUERY_CHARS)
                .error(
                    crate::codes::INVALID_PREFERENCE,
                    format!("{field} is longer than {MAX_QUERY_CHARS} characters"),
                ));
        }
        if query.trim().is_empty() {
            return Err(fail(
                field.clone(),
                Expected::String,
                Got::Missing,
                format!("{field} must not be blank"),
            ));
        }
    }
    Ok(())
}

fn admin_portal(map: &Map<String, Value>) -> Check {
    top(
        map,
        &["refreshSeconds", "showAdvancedSettings", "dashboard"],
    )?;
    boolean(map, "", "showAdvancedSettings")?;
    if let Some(widgets) = map.get("dashboard") {
        for (i, widget) in list(widgets, "dashboard", MAX_WIDGETS)?.iter().enumerate() {
            dashboard_widget(widget, &format!("dashboard[{i}]"))?;
        }
    }
    one_of_i64(
        map,
        "",
        "refreshSeconds",
        REFRESH_SECONDS,
        &["0", "5", "15", "60"],
        "refreshSeconds must be 0, 5, 15 or 60",
    )
}

/// One widget of the Dashboard: what it is, its size, and its own choice (a
/// range) when it has one.
fn dashboard_widget(value: &Value, path: &str) -> Check {
    let widget = object(value, path, &["id", "size", "option"])?;
    for (name, max, required) in [
        ("id", MAX_WIDGET_NAME, true),
        ("size", MAX_WIDGET_NAME, true),
        ("option", MAX_ID, false),
    ] {
        let Some(value) = widget.get(name) else {
            if !required {
                continue;
            }
            let field = join(path, name);
            return Err(fail(
                field.clone(),
                Expected::String,
                Got::Missing,
                format!("{field} is required"),
            ));
        };
        if !value
            .as_str()
            .is_some_and(|text| (1..=max).contains(&text.len()) && id_ok(text))
        {
            let field = join(path, name);
            return Err(fail(
                field.clone(),
                Expected::String,
                Got::Invalid,
                format!("{field} must be letters, digits, - and _, at most {max}"),
            ));
        }
    }
    Ok(())
}
