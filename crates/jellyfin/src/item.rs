//! Jellyfin's `BaseItemDto`, `UserItemDataDto` and `QueryResult`, and how a
//! moss library, movie, series, season or episode becomes one.
//!
//! List fields an item always carries (`ImageTags`, `BackdropImageTags`,
//! `Genres`) are written as `[]` or `{}` when empty. The detail fields a list
//! asks for in `Fields` are written when asked, and as `[]` when empty.

use std::collections::BTreeMap;

use moss_catalog::reads::{Art, Credits, FileDetail};
use moss_catalog::{Library, Movie, Series, KIND_SHOWS};
use moss_playback::progress::{Entry, EpisodeCounts};
use serde::Serialize;

use crate::dto;
use crate::media::{self, MediaSource, MediaStream, TICKS_PER_MS};
use crate::query::Fields;

/// Jellyfin's `QueryResult`: one page of a list.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct QueryResult<T> {
    pub items: Vec<T>,
    pub total_record_count: i64,
    pub start_index: i64,
}

impl<T> QueryResult<T> {
    /// No items.
    pub fn empty() -> QueryResult<T> {
        QueryResult {
            items: Vec::new(),
            total_record_count: 0,
            start_index: 0,
        }
    }
}

/// Jellyfin's `UserItemDataDto`. moss has no favorites, so `IsFavorite` is
/// always false.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct UserData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub played_percentage: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unplayed_item_count: Option<i64>,
    pub playback_position_ticks: i64,
    pub play_count: i64,
    pub is_favorite: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_played_date: Option<String>,
    pub played: bool,
    pub key: String,
    pub item_id: String,
}

impl UserData {
    /// Nothing played yet.
    pub fn none(item_id: &str) -> UserData {
        UserData {
            key: item_id.to_string(),
            item_id: item_id.to_string(),
            ..UserData::default()
        }
    }

    /// The state of a movie or episode with the stored progress `entry`.
    pub fn of_entry(item_id: &str, entry: Option<&Entry>) -> UserData {
        let mut data = UserData::none(item_id);
        let Some(entry) = entry else {
            return data;
        };
        data.played = entry.watched;
        data.play_count = i64::from(entry.watched);
        if !entry.finished() && entry.position_ms > 0 {
            data.playback_position_ticks = entry.position_ms * TICKS_PER_MS;
            if entry.duration_ms > 0 {
                let percent = entry.position_ms as f64 * 100.0 / entry.duration_ms as f64;
                data.played_percentage = Some(percent.min(100.0)).filter(|p| *p > 0.0);
            }
        }
        if entry.watched || entry.position_ms > 0 {
            data.last_played_date = Some(dto::date(entry.updated_at));
        }
        data
    }

    /// The state of a series or season whose episodes with a file are
    /// counted in `counts`.
    pub fn of_counts(item_id: &str, counts: Option<&EpisodeCounts>) -> UserData {
        let mut data = UserData::none(item_id);
        let counts = counts.copied().unwrap_or_default();
        let unplayed = (counts.episodes - counts.watched).max(0);
        data.unplayed_item_count = Some(unplayed);
        data.played = counts.episodes > 0 && unplayed == 0;
        if counts.episodes > 0 && counts.watched > 0 {
            data.played_percentage = Some(counts.watched as f64 * 100.0 / counts.episodes as f64);
        }
        data
    }
}

/// One person of the cast or crew.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Person {
    pub name: String,
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    #[serde(rename = "Type")]
    pub kind: String,
}

/// Jellyfin's `BaseItemDto`, with the fields kownip fills.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct BaseItem {
    pub name: String,
    pub server_id: String,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_created: Option<String>,
    pub can_delete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub can_download: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub premiere_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub official_rating: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub community_rating: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_time_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub production_year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taglines: Option<Vec<String>>,
    pub genres: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_ids: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub people: Option<Vec<Person>>,
    pub is_folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(rename = "Type")]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collection_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_preferences_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_access: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_data: Option<UserData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recursive_item_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub season_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series_primary_image_tag: Option<String>,
    pub image_tags: BTreeMap<&'static str, String>,
    pub backdrop_image_tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_backdrop_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_backdrop_image_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_logo_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_logo_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_subtitles: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_sources: Option<Vec<MediaSource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_streams: Option<Vec<MediaStream>>,
}

/// The image ids of a title, as Jellyfin's tags.
#[derive(Debug, Clone, Default)]
pub struct Tags {
    pub primary: Option<String>,
    pub backdrop: Option<String>,
    pub logo: Option<String>,
}

impl Tags {
    /// The tags of a title's art.
    pub fn of(art: &Art) -> Tags {
        Tags {
            primary: art.poster.as_ref().map(|i| i.id.clone()),
            backdrop: art.backdrop.as_ref().map(|i| i.id.clone()),
            logo: art.logo.as_ref().map(|i| i.id.clone()),
        }
    }

    fn apply(&self, item: &mut BaseItem) {
        if let Some(tag) = &self.primary {
            item.image_tags.insert("Primary", tag.clone());
        }
        if let Some(tag) = &self.logo {
            item.image_tags.insert("Logo", tag.clone());
        }
        item.backdrop_image_tags = self.backdrop.iter().cloned().collect();
    }
}

/// What every item of one answer shares.
pub struct Shape<'a> {
    /// This server's id.
    pub server_id: &'a str,
    /// The detail fields asked for.
    pub fields: &'a Fields,
    /// The caller's token, which the subtitle URLs of the media sources
    /// carry.
    pub token: &'a str,
}

/// `CollectionType` of a library.
pub fn collection_type(library: &Library) -> &'static str {
    if library.kind == KIND_SHOWS {
        "tvshows"
    } else {
        "movies"
    }
}

/// A library as the `CollectionFolder` the apps browse.
pub fn library(shape: &Shape<'_>, library: &Library) -> BaseItem {
    BaseItem {
        name: library.name.clone(),
        server_id: shape.server_id.to_string(),
        id: library.id.clone(),
        etag: Some(dto::dashless(&library.id)),
        date_created: Some(dto::date(library.created_at)),
        sort_name: Some(library.name.to_lowercase()),
        is_folder: true,
        kind: "CollectionFolder",
        collection_type: Some(collection_type(library)),
        display_preferences_id: Some(dto::dashless(&library.id)),
        location_type: Some("FileSystem"),
        play_access: Some("Full"),
        user_data: Some(UserData::none(&library.id)),
        ..BaseItem::default()
    }
}

/// The year of an ISO 8601 date, when it has one.
fn year_of(date: &str) -> Option<i64> {
    date.get(..4)
        .and_then(|y| y.parse().ok())
        .filter(|y| *y > 0)
}

/// An ISO 8601 date as Jellyfin writes a date.
fn premiere(date: &str) -> Option<String> {
    let day = chrono::NaiveDate::parse_from_str(date.get(..10)?, "%Y-%m-%d").ok()?;
    Some(format!("{}T00:00:00.0000000Z", day.format("%Y-%m-%d")))
}

/// The community rating of a title: TMDB's score, else the first one.
fn community_rating(ratings: &str) -> Option<f64> {
    let values: Vec<serde_json::Value> = serde_json::from_str(ratings).ok()?;
    let score = |v: &serde_json::Value| v.get("value").and_then(|v| v.as_f64());
    values
        .iter()
        .find(|v| v.get("source").and_then(|s| s.as_str()) == Some("tmdb"))
        .and_then(score)
        .or_else(|| values.iter().find_map(score))
        .filter(|v| *v > 0.0)
        .map(|v| (v * 10.0).round() / 10.0)
}

fn text(value: &str) -> Option<String> {
    Some(value.to_string()).filter(|v| !v.is_empty())
}

/// A movie row: what a list shows.
pub fn movie(shape: &Shape<'_>, movie: &Movie, tags: &Tags, user_data: UserData) -> BaseItem {
    let mut item = BaseItem {
        name: movie.title.clone(),
        server_id: shape.server_id.to_string(),
        id: movie.id.clone(),
        etag: Some(movie.updated_at.0.to_string()),
        date_created: Some(dto::date(movie.added_at)),
        premiere_date: premiere(&movie.release_date),
        official_rating: text(&movie.content_rating),
        community_rating: community_rating(&movie.ratings),
        run_time_ticks: (movie.runtime_s > 0).then(|| movie.runtime_s * 1000 * TICKS_PER_MS),
        production_year: Some(movie.year)
            .filter(|y| *y > 0)
            .or_else(|| year_of(&movie.release_date)),
        genres: movie.genres.clone(),
        is_folder: false,
        parent_id: Some(movie.library_id.clone()),
        kind: "Movie",
        location_type: Some("FileSystem"),
        media_type: Some("Video"),
        play_access: Some("Full"),
        user_data: Some(user_data),
        ..BaseItem::default()
    };
    if shape.fields.has("Overview") {
        item.overview = Some(movie.overview.clone());
    }
    if shape.fields.has("SortName") {
        item.sort_name = Some(sort_name(&movie.sort_title, &movie.title));
    }
    if shape.fields.has("Taglines") {
        item.taglines = Some(text(&movie.tagline).into_iter().collect());
    }
    tags.apply(&mut item);
    item
}

/// A series row: what a list shows. `counts` counts its episodes with a
/// file.
pub fn series(
    shape: &Shape<'_>,
    series: &Series,
    tags: &Tags,
    counts: Option<&EpisodeCounts>,
) -> BaseItem {
    let mut item = BaseItem {
        name: series.title.clone(),
        server_id: shape.server_id.to_string(),
        id: series.id.clone(),
        etag: Some(series.updated_at.0.to_string()),
        date_created: Some(dto::date(series.added_at)),
        premiere_date: premiere(&series.first_air_date),
        official_rating: text(&series.content_rating),
        community_rating: community_rating(&series.ratings),
        production_year: Some(series.year)
            .filter(|y| *y > 0)
            .or_else(|| year_of(&series.first_air_date)),
        genres: series.genres.clone(),
        is_folder: true,
        parent_id: Some(series.library_id.clone()),
        kind: "Series",
        display_preferences_id: Some(dto::dashless(&series.id)),
        location_type: Some("FileSystem"),
        play_access: Some("Full"),
        user_data: Some(UserData::of_counts(&series.id, counts)),
        child_count: Some(counts.map_or(0, |c| c.seasons)),
        recursive_item_count: Some(counts.map_or(0, |c| c.episodes)),
        ..BaseItem::default()
    };
    if shape.fields.has("Overview") {
        item.overview = Some(series.overview.clone());
    }
    if shape.fields.has("SortName") {
        item.sort_name = Some(sort_name(&series.sort_title, &series.title));
    }
    if shape.fields.has("Taglines") {
        item.taglines = Some(text(&series.tagline).into_iter().collect());
    }
    tags.apply(&mut item);
    item
}

fn sort_name(sort_title: &str, title: &str) -> String {
    if sort_title.is_empty() {
        title.to_lowercase()
    } else {
        sort_title.to_lowercase()
    }
}

/// What a series gives its seasons and episodes.
#[derive(Debug, Clone, Default)]
pub struct Parent {
    pub id: String,
    pub name: String,
    pub tags: Tags,
}

impl Parent {
    fn apply(&self, item: &mut BaseItem) {
        item.series_id = Some(self.id.clone());
        item.series_name = Some(self.name.clone());
        item.series_primary_image_tag = self.tags.primary.clone();
        if let Some(backdrop) = &self.tags.backdrop {
            item.parent_backdrop_item_id = Some(self.id.clone());
            item.parent_backdrop_image_tags = Some(vec![backdrop.clone()]);
        }
        if let Some(logo) = &self.tags.logo {
            item.parent_logo_item_id = Some(self.id.clone());
            item.parent_logo_image_tag = Some(logo.clone());
        }
    }
}

/// A stored season.
pub struct SeasonView<'a> {
    pub id: &'a str,
    pub number: i64,
    pub title: &'a str,
    pub overview: &'a str,
    pub air_date: &'a str,
    pub poster: Option<String>,
}

/// A season of `parent`; `counts` counts its episodes with a file.
pub fn season(
    shape: &Shape<'_>,
    parent: &Parent,
    season: &SeasonView<'_>,
    counts: Option<&EpisodeCounts>,
) -> BaseItem {
    let name = if season.title.is_empty() {
        season_name(season.number)
    } else {
        season.title.to_string()
    };
    let episodes = counts.map_or(0, |c| c.episodes);
    let mut item = BaseItem {
        sort_name: shape
            .fields
            .has("SortName")
            .then(|| format!("{:04}", season.number)),
        name,
        server_id: shape.server_id.to_string(),
        id: season.id.to_string(),
        premiere_date: premiere(season.air_date),
        production_year: year_of(season.air_date),
        index_number: Some(season.number),
        is_folder: true,
        parent_id: Some(parent.id.clone()),
        kind: "Season",
        display_preferences_id: Some(dto::dashless(season.id)),
        location_type: Some("FileSystem"),
        play_access: Some("Full"),
        user_data: Some(UserData::of_counts(season.id, counts)),
        child_count: Some(episodes),
        recursive_item_count: Some(episodes),
        ..BaseItem::default()
    };
    if shape.fields.has("Overview") {
        item.overview = Some(season.overview.to_string());
    }
    parent.apply(&mut item);
    if let Some(poster) = &season.poster {
        item.image_tags.insert("Primary", poster.clone());
    }
    item
}

/// The name of season `number` with no title of its own.
pub fn season_name(number: i64) -> String {
    if number == 0 {
        "Specials".to_string()
    } else {
        format!("Season {number}")
    }
}

/// A stored episode.
pub struct EpisodeView<'a> {
    pub id: &'a str,
    pub season_id: &'a str,
    pub season_number: i64,
    pub season_name: String,
    pub number: i64,
    pub title: &'a str,
    pub overview: &'a str,
    pub air_date: &'a str,
    pub runtime_s: i64,
    pub added_at: Option<moss_platform::timestamp::Timestamp>,
    pub still: Option<String>,
    pub files: &'a [FileDetail],
}

/// An episode of `parent`.
pub fn episode(
    shape: &Shape<'_>,
    parent: &Parent,
    episode: &EpisodeView<'_>,
    user_data: UserData,
) -> BaseItem {
    let mut item = BaseItem {
        name: episode.title.to_string(),
        server_id: shape.server_id.to_string(),
        id: episode.id.to_string(),
        date_created: episode.added_at.map(dto::date),
        premiere_date: premiere(episode.air_date),
        production_year: year_of(episode.air_date),
        run_time_ticks: (episode.runtime_s > 0).then(|| episode.runtime_s * 1000 * TICKS_PER_MS),
        index_number: Some(episode.number),
        parent_index_number: Some(episode.season_number),
        is_folder: false,
        parent_id: Some(episode.season_id.to_string()),
        kind: "Episode",
        location_type: Some("FileSystem"),
        media_type: Some("Video"),
        play_access: Some("Full"),
        user_data: Some(user_data),
        season_id: Some(episode.season_id.to_string()),
        season_name: Some(episode.season_name.clone()),
        ..BaseItem::default()
    };
    if shape.fields.has("Overview") {
        item.overview = Some(episode.overview.to_string());
    }
    if shape.fields.has("SortName") {
        item.sort_name = Some(format!(
            "{:03} - {:04} - {}",
            episode.season_number, episode.number, episode.title
        ));
    }
    parent.apply(&mut item);
    if let Some(still) = &episode.still {
        item.image_tags.insert("Primary", still.clone());
    }
    files(shape, &mut item, episode.files);
    item
}

/// Adds what the files of a movie or episode give: the runtime, the
/// container and, when asked, the sources and streams.
pub fn files(shape: &Shape<'_>, item: &mut BaseItem, files: &[FileDetail]) {
    let playable: Vec<&FileDetail> = files.iter().filter(|f| f.playable()).collect();
    if let Some(first) = playable.first() {
        if first.file.duration_ms > 0 {
            item.run_time_ticks = Some(first.file.duration_ms * TICKS_PER_MS);
        }
        item.can_download = Some(true);
        item.container = Some(media::container(first));
        item.video_type = Some("VideoFile");
        let streams = media::media_streams(first);
        item.has_subtitles = Some(streams.iter().any(|s| s.kind == "Subtitle"));
        if let Some(video) = streams.iter().find(|s| s.kind == "Video") {
            item.width = video.width;
            item.height = video.height;
        }
        if shape.fields.has("MediaStreams") {
            item.media_streams = Some(streams);
        }
    }
    if shape.fields.has("MediaSources") {
        let mut sources = media::media_sources(files);
        for source in &mut sources {
            source.deliver_subtitles(&item.id, shape.token, |codec| {
                media::subtitle_format(codec, None)
            });
        }
        item.media_sources = Some(sources);
    }
    if shape.fields.has("MediaStreams") && item.media_streams.is_none() {
        item.media_streams = Some(Vec::new());
    }
}

/// Adds the provider ids, when asked.
pub fn provider_ids(shape: &Shape<'_>, item: &mut BaseItem, ids: &BTreeMap<String, String>) {
    if !shape.fields.has("ProviderIds") {
        return;
    }
    let mut out = BTreeMap::new();
    for (provider, id) in ids {
        let name = match provider.to_ascii_lowercase().as_str() {
            "tmdb" => "Tmdb",
            "imdb" => "Imdb",
            "tvdb" => "Tvdb",
            _ => continue,
        };
        out.insert(name.to_string(), id.clone());
    }
    item.provider_ids = Some(out);
}

/// Adds the cast and crew, when asked.
pub fn people(shape: &Shape<'_>, item: &mut BaseItem, credits: &Credits) {
    if !shape.fields.has("People") {
        return;
    }
    let mut out = Vec::new();
    for stored in &credits.cast {
        out.push(Person {
            name: stored.credit.name.clone(),
            id: crate::dto::dashless(&stored.person_id),
            role: stored.credit.character.clone(),
            kind: "Actor".to_string(),
        });
    }
    for stored in &credits.crew {
        let credit = &stored.credit;
        let kind = match credit.job.as_str() {
            "Director" => "Director",
            "Producer" | "Executive Producer" => "Producer",
            "Screenplay" | "Writer" | "Story" | "Novel" | "Teleplay" => "Writer",
            _ => continue,
        };
        out.push(Person {
            name: credit.name.clone(),
            id: crate::dto::dashless(&stored.person_id),
            role: credit.job.clone(),
            kind: kind.to_string(),
        });
    }
    item.people = Some(out);
}
