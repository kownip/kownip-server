//! `GET /api/v1/discover`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::response::Response;
use http::StatusCode;
use moss_metadata::tmdb::Showcase;
use moss_platform::api::{self, Failure, Query as QueryString};
use moss_platform::identity::{self, CurrentUser};
use moss_platform::timestamp::Timestamp;
use serde::Serialize;

use super::build::{days_before, LEAST_VOTES, SHORTEST_ROW};
use super::studio::Studio;
use super::topic::{Era, EraChoice, Language, Topic, Type, RATINGS};
use super::{taste, Discover, Reader, Reason, RowKind, Work, LOOKS};
use crate::http::HitJson;
use crate::{Handler, Scope};

/// A lower match is not answered: it is no reason to watch a title.
const LEAST_MATCH: i64 = 50;

/// How the page stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Ready,
    Building,
    Failed,
}

#[derive(Debug, Serialize)]
struct RowJson {
    id: String,
    kind: RowKind,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    topic: Option<Topic>,
    because: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    best: Option<String>,
    items: Vec<ItemJson>,
}

#[derive(Debug, Clone, Serialize)]
struct ItemJson {
    #[serde(flatten)]
    hit: HitJson,
    #[serde(rename = "match", skip_serializing_if = "Option::is_none")]
    fit: Option<MatchJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    showcase: Option<ShowcaseJson>,
    /// What decides which title of a row is the best.
    #[serde(skip)]
    quality: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
struct RatingJson {
    source: &'static str,
    value: f64,
    votes: i64,
}

#[derive(Debug, Clone, Serialize)]
struct ShowcaseJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<RatingJson>,
    #[serde(skip_serializing_if = "String::is_empty")]
    poster_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    backdrop_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    logo_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    tagline: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    overview: String,
    genres: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_s: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    seasons: Option<i64>,
}

impl From<Showcase> for ShowcaseJson {
    fn from(of: Showcase) -> Self {
        let known = |n: i64| (n > 0).then_some(n);
        ShowcaseJson {
            // A few votes say little.
            rating: (of.votes >= LEAST_VOTES).then_some(RatingJson {
                source: "tmdb",
                value: of.vote_average,
                votes: of.votes,
            }),
            poster_url: of.poster_url,
            backdrop_url: of.backdrop_url,
            logo_url: of.logo_url,
            tagline: of.tagline,
            overview: of.overview,
            genres: of.genres,
            runtime_s: known(of.runtime_s),
            seasons: known(of.seasons),
        }
    }
}

/// The id of the best rated item. Each counts as if 200 more people had given
/// it a middling vote, so a few high votes do not win.
fn best(items: &[ItemJson]) -> Option<String> {
    let rated = items.iter().filter_map(|item| Some((item.quality?, item)));
    // The first of equals: the title nearest what the user watches.
    let (_, item) = rated.rev().max_by(|(a, _), (b, _)| a.total_cmp(b))?;
    Some(item.hit.id.clone())
}

#[derive(Debug, Clone, Serialize)]
struct MatchJson {
    percent: i64,
    because: Vec<String>,
}

/// A genre of a type.
#[derive(Debug, Serialize)]
struct GenreJson {
    id: String,
    name: &'static str,
}

/// The genres someone can choose from on the pages of a type.
fn genres(of: Type) -> Vec<GenreJson> {
    let choices = of.choices().into_iter();
    choices
        .map(|genre| GenreJson {
            id: genre.genre_id(),
            name: genre.heading(),
        })
        .collect()
}

#[derive(Debug, Serialize)]
struct DiscoverJson {
    status: Status,
    built_at: Option<String>,
    genres: Vec<GenreJson>,
    studios: Vec<&'static Studio>,
    languages: Vec<&'static Language>,
    eras: Vec<EraChoice>,
    rows: Vec<RowJson>,
}

impl Handler {
    /// What `user` may see on their page.
    async fn reader(&self, user: &identity::User) -> Result<Reader, identity::Error> {
        let (all, libraries) =
            identity::visible_libraries(Some(user), self.access.as_deref()).await?;
        // As in search: a title no library holds is shown where it can be
        // requested, to those who may look for one.
        let online = self.online.as_ref();
        Ok(Reader {
            user_id: user.id.clone(),
            topic: None,
            scope: Scope { all, libraries },
            beyond_libraries: online.is_some_and(|online| online.policy_for(user).is_ok()),
        })
    }

    /// Has the page made that has waited longest of those that are missing or
    /// old, so that it is there when its user opens it. With very many users it is
    /// more than one, so that each page has its turn in a day. A user whose page
    /// cannot be started does not keep the others from theirs.
    pub async fn make_old_pages(&self) {
        let Some(discover) = &self.discover else {
            return;
        };
        let users = match discover.users().await {
            Ok(users) => users,
            Err(error) => {
                tracing::warn!(%error, "discover: cannot read the users");
                return;
            }
        };
        let (mut pages, mut old) = (0_usize, Vec::new());
        for user in users {
            let mut reader = match self.reader(&user).await {
                Ok(reader) => reader,
                Err(error) => {
                    tracing::warn!(user = %user.id, %error, "discover: cannot read what a user sees");
                    continue;
                }
            };
            // Of one genre, language or era, a page is made when someone opens it.
            let topics = Type::ALL.map(|of| Some(Topic::of(of)));
            for topic in std::iter::once(None).chain(topics) {
                reader.topic = topic;
                pages += 1;
                match discover.waits_since(&reader).await {
                    Ok(Some(since)) => {
                        old.push((since, reader.clone(), user.shown_name().to_string()));
                    }
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!(user = %user.id, %error, "discover: cannot read a page");
                    }
                }
            }
        }
        old.sort_by_key(|(since, ..)| *since);
        for (_, reader, name) in old.into_iter().take(pages.div_ceil(LOOKS)) {
            if let Err(error) = discover.start(&reader, &name, false).await {
                tracing::warn!(user = %reader.user_id, %error, "discover: cannot start a page");
            }
        }
    }
}

/// The eras someone can choose from now.
fn eras() -> Vec<EraChoice> {
    Era::choices(&days_before(Timestamp::now(), 0))
}

/// The topic that `request` asks for.
fn topic(request: &Request) -> Result<Option<Topic>, Failure> {
    let values = QueryString::parse(request.uri().query().unwrap_or_default())?;
    let given = |name: &str| values.get(name).filter(|value| !value.is_empty());
    let refused = |field: &'static str, allowed: Vec<String>| {
        let message = format!("{field} must be one of {}", allowed.join(", "));
        api::Invalid::new(field, api::Expected::OneOf, api::Got::Unknown)
            .allowed(allowed)
            .error(api::codes::INVALID_KIND, message)
    };
    let narrows = ["genre", "studio", "language", "era", "rating"];
    let of = match given("type") {
        Some(name) => Type::ALL.into_iter().find(|of| of.id() == name),
        None if narrows.iter().all(|name| given(name).is_none()) => return Ok(None),
        None => None,
    };
    let Some(of) = of else {
        let ids = Type::ALL.map(|of| of.id().to_string());
        return Err(refused("type", ids.to_vec()).into());
    };
    let mut topic = Topic::of(of);
    if let Some(id) = given("genre") {
        let in_it = topic.in_genre(id);
        topic = in_it.ok_or_else(|| refused("genre", of.genre_ids()))?;
    }
    if let Some(id) = given("studio") {
        let studios = topic.studios();
        let ids = studios.iter().map(|s| s.id.to_string()).collect();
        let in_it = topic.in_studio(id);
        topic = in_it.ok_or_else(|| refused("studio", ids))?;
    }
    if let Some(code) = given("language") {
        let languages = topic.languages();
        let codes = languages.iter().map(|l| l.code.to_string()).collect();
        let in_it = topic.in_language(code);
        topic = in_it.ok_or_else(|| refused("language", codes))?;
    }
    if let Some(id) = given("era") {
        let ids = || eras().into_iter().map(|era| era.id).collect();
        let in_it = topic.in_era(id);
        topic = in_it.ok_or_else(|| refused("era", ids()))?;
    }
    if let Some(least) = given("rating") {
        let in_it = topic.in_rating(least);
        let allowed = || RATINGS.map(|least| least.to_string()).to_vec();
        topic = in_it.ok_or_else(|| refused("rating", allowed()))?;
    }
    Ok(Some(topic))
}

/// Answers the stored page of the caller, and has it made when there is none or
/// it is old.
pub(crate) async fn discover(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
    request: Request,
) -> Result<Response, Failure> {
    let topic = topic(&request)?;
    let studios = topic.as_ref().map_or_else(Vec::new, Topic::studios);
    let languages = topic.as_ref().map_or_else(Vec::new, Topic::languages);
    let genres = topic.as_ref().map_or_else(Vec::new, |t| genres(t.of));
    let Some(discover) = &h.discover else {
        return Err(api::no_endpoint().into());
    };
    let mut reader = h.reader(&user).await.map_err(Failure::Internal)?;
    reader.topic = topic;
    let (scope, beyond_libraries) = (reader.scope.clone(), reader.beyond_libraries);

    let stored = discover.stored(&reader).await.map_err(Failure::internal)?;
    let old = match &stored {
        Some((page, at)) => Discover::is_old(&reader, page, *at),
        None => true,
    };
    let status = if old {
        let started = discover.start(&reader, user.shown_name(), stored.is_none());
        match started.await.map_err(Failure::internal)? {
            Work::Running => Status::Building,
            Work::Failed => Status::Failed,
        }
    } else {
        Status::Ready
    };
    let Some((mut page, at)) = stored else {
        let none = DiscoverJson {
            status,
            built_at: None,
            genres,
            studios,
            languages,
            eras: eras(),
            rows: Vec::new(),
        };
        return Ok(api::write_json(StatusCode::OK, &none));
    };

    let mut ids: Vec<String> = Vec::new();
    let mut asked = HashSet::new();
    for id in page.rows.iter().flat_map(|row| &row.titles) {
        if asked.insert(id) {
            ids.push(id.clone());
        }
    }
    let mut found = h
        .index
        .hits_by_title(&ids, &scope)
        .await
        .map_err(Failure::internal)?;
    found.retain(|(_, hit)| beyond_libraries || !hit.discovery);
    let (ids, hits): (Vec<_>, Vec<_>) = found.into_iter().unzip();
    let items: HashMap<String, ItemJson> = ids
        .into_iter()
        .zip(h.hits_json(&user.id, &hits).await?)
        .map(|(id, hit)| {
            let fit = page.matches.remove(&id);
            let fit = fit.filter(|fit| fit.percent >= LEAST_MATCH);
            let fit = fit.map(|fit| MatchJson {
                percent: fit.percent,
                because: Reason::names(fit.because, &scope),
            });
            let showcase = page.showcases.remove(&id).map(ShowcaseJson::from);
            let rating = showcase.as_ref().and_then(|of| of.rating.as_ref());
            let quality = rating.map(|rating| taste::quality(rating.value, rating.votes));
            let item = ItemJson {
                hit,
                fit,
                showcase,
                quality,
            };
            (id, item)
        })
        .collect();
    let rows: Vec<RowJson> = page
        .rows
        .into_iter()
        .map(|row| {
            let titles = row.titles.iter();
            let items: Vec<ItemJson> = titles.filter_map(|id| items.get(id).cloned()).collect();
            RowJson {
                best: best(&items),
                items,
                id: row.id,
                kind: row.kind,
                title: row.title,
                topic: row.topic,
                because: Reason::names(row.because, &scope),
            }
        })
        .filter(|row| {
            // A genre with two titles is still that genre.
            let least = if row.kind == RowKind::Group {
                1
            } else {
                SHORTEST_ROW
            };
            row.items.len() >= least
        })
        .collect();
    // Empty because TMDB did not answer, not because there is nothing to show.
    let status = match status {
        Status::Ready if rows.is_empty() && !page.complete => Status::Failed,
        status => status,
    };
    let page = DiscoverJson {
        status,
        built_at: Some(at.rfc3339()),
        genres,
        studios,
        languages,
        eras: eras(),
        rows,
    };
    Ok(api::write_json(StatusCode::OK, &page))
}
