//! The trailers of a title: TMDB knows their names and their YouTube ids.

use serde::Deserialize;

use super::null_string;
use crate::Trailer;

/// The most trailers a title lists.
const MOST: usize = 6;

/// The `videos` block of a movie or a series.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Videos {
    results: Vec<Video>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Video {
    #[serde(deserialize_with = "null_string")]
    iso_639_1: String,
    #[serde(deserialize_with = "null_string")]
    key: String,
    #[serde(deserialize_with = "null_string")]
    name: String,
    #[serde(deserialize_with = "null_string")]
    site: String,
    #[serde(rename = "type", deserialize_with = "null_string")]
    kind: String,
    official: bool,
    #[serde(deserialize_with = "null_string")]
    published_at: String,
}

/// What to ask for as `include_video_language`: many titles have a trailer
/// only in English.
pub(super) fn languages(language: &str) -> String {
    match language {
        "en" => "en,null".to_string(),
        other => format!("{other},en,null"),
    }
}

/// A YouTube id, which a client puts into an address.
fn is_id(key: &str) -> bool {
    (6..=20).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The trailers and teasers on YouTube: trailers before teasers, those in
/// `language` first, then the official ones, then those called a trailer
/// (TMDB files promotion reels under trailers too), then the newest.
pub(super) fn trailers(videos: &Videos, language: &str) -> Vec<Trailer> {
    let mut found: Vec<&Video> = videos
        .results
        .iter()
        .filter(|v| v.site == "YouTube" && is_id(&v.key))
        .filter(|v| v.kind == "Trailer" || v.kind == "Teaser")
        .collect();
    found.sort_by(|a, b| {
        let rank = |v: &Video| {
            let named = v.name.to_lowercase().contains("trailer");
            (
                v.kind != "Trailer",
                v.iso_639_1 != language,
                !v.official,
                !named,
            )
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.published_at.cmp(&a.published_at))
    });
    found
        .into_iter()
        .take(MOST)
        .map(|v| Trailer {
            name: match v.name.trim() {
                "" => v.kind.clone(),
                name => name.to_string(),
            },
            youtube_id: v.key.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_trailer_is_first_and_only_youtube_counts() {
        let videos: Videos = serde_json::from_value(serde_json::json!({"results": [
            {"iso_639_1": "en", "key": "teaser-001", "name": "Teaser", "site": "YouTube", "type": "Teaser", "official": true},
            {"iso_639_1": "en", "key": "english-01", "name": "Old Trailer", "site": "YouTube", "type": "Trailer", "official": true, "published_at": "2020"},
            {"iso_639_1": "en", "key": "english-02", "name": "New Trailer", "site": "YouTube", "type": "Trailer", "official": true, "published_at": "2024"},
            {"iso_639_1": "en", "key": "promotion1", "name": "Reel", "site": "YouTube", "type": "Trailer", "official": true, "published_at": "2025"},
            {"iso_639_1": "fr", "key": "french-001", "name": null, "site": "YouTube", "type": "Trailer", "official": false},
            {"iso_639_1": "fr", "key": "12345678", "name": "Vimeo", "site": "Vimeo", "type": "Trailer"},
            {"iso_639_1": "fr", "key": "x\"><script>", "name": "Bad", "site": "YouTube", "type": "Trailer"},
            {"iso_639_1": "fr", "key": "behind-001", "name": "Set", "site": "YouTube", "type": "Behind the Scenes"}
        ]}))
        .unwrap();
        let ids: Vec<String> = trailers(&videos, "fr")
            .into_iter()
            .map(|t| t.youtube_id)
            .collect();
        assert_eq!(
            ids,
            [
                "french-001",
                "english-02",
                "english-01",
                "promotion1",
                "teaser-001"
            ]
        );
        assert_eq!(trailers(&videos, "fr")[0].name, "Trailer");
    }
}
