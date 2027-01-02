//! TVDB as a metadata provider: search, movie and series details, seasons and
//! their episodes. TVDB v4 has no "append to response", so a title is one
//! `extended` call (with translations) and a season is a slice of the
//! series' episode list.

use async_trait::async_trait;

use super::lang::{code2, english_name};
use super::wire::{Artwork, Character, Envelope, Extended, Hit};
use super::{absolute_image, Client, TvdbEpisode};
use crate::tmdb::query_escape;
use crate::{
    normalize_title, Alias, Candidate, EpisodeInfo, Error, ImageRef, MovieInfo, PosterResolver,
    Provider, Query, Result, SeasonInfo, SeriesInfo, SeriesProvider,
};
use moss_catalog::Credit;

/// TVDB artwork type ids: series, then movie.
const SERIES_POSTER: i64 = 2;
const SERIES_BACKGROUND: i64 = 3;
const SERIES_LOGO: i64 = 23;
const MOVIE_POSTER: i64 = 14;
const MOVIE_BACKGROUND: i64 = 15;
const MOVIE_LOGO: i64 = 25;

/// The id of a title, or `NotFound` for one TVDB cannot have.
fn valid_id(kind: &str, external_id: &str) -> Result<()> {
    match external_id.parse::<u64>() {
        Ok(id) if id != 0 => Ok(()),
        _ => Err(Error::not_found(format!(
            "tvdb: invalid {kind} id {external_id:?}: metadata: not found"
        ))),
    }
}

impl Client {
    /// `/search` for one kind, as candidates in TVDB's order.
    async fn search(&self, kind: &str, q: &Query) -> Result<Vec<Candidate>> {
        if q.title.trim().is_empty() {
            return Ok(Vec::new());
        }
        // No year filter: TVDB's is exact, and the matcher accepts a year off
        // by one.
        let path = format!("/search?query={}&type={kind}", query_escape(q.title.trim()));
        let body = self.get(&path).await?;
        let parsed: Envelope<Vec<Hit>> = serde_json::from_slice(&body)
            .map_err(|e| Error::message(format!("tvdb: decode search: {e}")))?;
        let lang = self.language_code();
        Ok(parsed
            .data
            .unwrap_or_default()
            .into_iter()
            .filter(|hit| !hit.tvdb_id.is_empty())
            .map(|hit| candidate(hit, &lang, &q.title))
            .collect())
    }

    async fn extended(&self, path_kind: &str, external_id: &str) -> Result<Extended> {
        let body = self
            .get(&format!(
                "/{path_kind}/{external_id}/extended?meta=translations"
            ))
            .await?;
        let parsed: Envelope<Extended> = serde_json::from_slice(&body)
            .map_err(|e| Error::message(format!("tvdb: decode {path_kind} {external_id}: {e}")))?;
        match parsed.data {
            Some(data) => Ok(data),
            None => Err(Error::not_found(format!(
                "tvdb: {path_kind} {external_id}: not found"
            ))),
        }
    }
}

/// A search hit as a candidate. The title is the name the person is most
/// likely searching with: one of TVDB's names that equals the query when
/// there is one, else the name in the configured language.
fn candidate(hit: Hit, lang: &str, query: &str) -> Candidate {
    let preferred = hit
        .translations
        .get(lang)
        .or_else(|| hit.translations.get("eng"))
        .cloned()
        .unwrap_or_else(|| hit.name.clone());
    let want = normalize_title(query);
    let title = std::iter::once(&preferred)
        .chain(std::iter::once(&hit.name))
        .chain(hit.translations.values())
        .chain(hit.aliases.iter())
        .find(|name| normalize_title(name) == want)
        .unwrap_or(&preferred)
        .clone();
    let overview = hit
        .overviews
        .get(lang)
        .or_else(|| hit.overviews.get("eng"))
        .cloned()
        .unwrap_or_else(|| hit.overview.clone());
    let year = hit
        .year
        .parse::<i64>()
        .ok()
        .filter(|y| *y > 0)
        .unwrap_or_else(|| year_of(&hit.first_air_time));
    Candidate {
        external_id: hit.tvdb_id,
        title,
        year,
        popularity: 0.0,
        original_title: hit.name,
        original_language: code2(&hit.primary_language),
        date: hit.first_air_time,
        overview,
        poster_path: absolute_image(&hit.image_url),
    }
}

fn year_of(date: &str) -> i64 {
    date.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0)
}

/// A name or overview in the first of `langs` that has one.
fn first_translation<'a>(
    items: impl Iterator<Item = (&'a str, &'a str)> + Clone,
    langs: &[&str],
) -> Option<String> {
    langs.iter().find_map(|lang| {
        items
            .clone()
            .find(|(l, text)| l == lang && !text.is_empty())
            .map(|(_, text)| text.to_string())
    })
}

/// The title in the configured language, then English, else TVDB's own name.
fn pick_title(e: &Extended, lang: &str) -> String {
    let names = e
        .translations
        .names
        .iter()
        .map(|t| (t.language.as_str(), t.name.as_str()));
    first_translation(names, &[lang, "eng"]).unwrap_or_else(|| e.name.clone())
}

/// The overview in the configured language, then English, then the title's
/// original language, then whatever TVDB has.
fn pick_overview(e: &Extended, lang: &str) -> String {
    let all: Vec<(&str, &str)> = e
        .translations
        .overviews
        .iter()
        .map(|o| (o.language.as_str(), o.overview.as_str()))
        .collect();
    first_translation(
        all.iter().copied(),
        &[lang, "eng", e.original_language.as_str()],
    )
    .or_else(|| (!e.overview.is_empty()).then(|| e.overview.clone()))
    .or_else(|| all.first().map(|(_, text)| (*text).to_string()))
    .unwrap_or_default()
}

/// Other-language names: the translations, then TVDB's aliases.
fn aliases(e: &Extended, title: &str) -> Vec<Alias> {
    let mut seen = std::collections::HashSet::new();
    seen.insert(title.to_string());
    let mut out = Vec::new();
    let listed = e
        .translations
        .names
        .iter()
        .map(|t| (t.language.as_str(), t.name.as_str()))
        .chain(
            e.aliases
                .iter()
                .map(|a| (a.language.as_str(), a.name.as_str())),
        )
        .chain(
            e.translations
                .aliases
                .iter()
                .map(|a| (a.language.as_str(), a.name.as_str())),
        );
    for (language, name) in listed {
        if name.is_empty() || !seen.insert(format!("{language}#{name}")) || name == title {
            continue;
        }
        out.push(Alias {
            language: code2(language),
            title: name.to_string(),
            ..Alias::default()
        });
    }
    out
}

/// Images of one artwork type: the configured language first (textless first
/// when `textless_first`), then the rest, each by TVDB's score.
fn image_refs(arts: &[Artwork], kind: i64, lang: &str, textless_first: bool) -> Vec<ImageRef> {
    let rank = |a: &Artwork| -> i32 {
        match a.language.as_deref() {
            None | Some("") => i32::from(!textless_first),
            Some(l) if l == lang => i32::from(textless_first),
            Some(_) => 2,
        }
    };
    let mut chosen: Vec<&Artwork> = arts
        .iter()
        .filter(|a| a.kind == kind && !a.image.is_empty())
        .collect();
    chosen.sort_by(|a, b| {
        rank(a).cmp(&rank(b)).then(
            b.score
                .unwrap_or(0.0)
                .partial_cmp(&a.score.unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal),
        )
    });
    chosen
        .into_iter()
        .map(|a| ImageRef {
            url: absolute_image(&a.image),
            width: a.width,
            height: a.height,
            language: a.language.as_deref().map(code2).unwrap_or_default(),
            votes: 0,
        })
        .collect()
}

/// Cast and crew. TVDB lists a person once per role.
fn credits(characters: &[Character]) -> Vec<Credit> {
    let mut out = Vec::new();
    for c in characters {
        if c.people_id <= 0 || c.person_name.is_empty() {
            continue;
        }
        let cast = matches!(
            c.people_type.as_str(),
            "Actor" | "Guest Star" | "Musical Guest" | "Host"
        );
        let department = match c.people_type.as_str() {
            "Director" => "Directing",
            "Writer" => "Writing",
            "Producer" | "Executive Producer" => "Production",
            "Actor" | "Guest Star" | "Musical Guest" | "Host" => "Acting",
            other => other,
        };
        out.push(Credit {
            provider: "tvdb".to_string(),
            provider_id: c.people_id.to_string(),
            credit_id: c.id.clone(),
            name: c.person_name.clone(),
            original_name: c.person_name.clone(),
            known_for_department: if cast {
                "Acting".to_string()
            } else {
                String::new()
            },
            profile_url: absolute_image(&c.person_image),
            kind: if cast { "cast" } else { "crew" }.to_string(),
            character: if cast { c.name.clone() } else { String::new() },
            department: department.to_string(),
            job: if cast {
                String::new()
            } else {
                c.people_type.clone()
            },
            order: cast.then_some(c.sort).flatten(),
            ..Credit::default()
        });
    }
    out
}

/// The rating TVDB lists for the configured country, or nothing.
fn content_rating(e: &Extended, country: &str) -> String {
    e.content_ratings
        .iter()
        .find(|r| r.country.eq_ignore_ascii_case(country) && !r.name.is_empty())
        .map(|r| r.name.clone())
        .unwrap_or_default()
}

/// The ids TVDB lists for the same title elsewhere.
fn other_ids(e: &Extended) -> std::collections::BTreeMap<String, String> {
    let mut ids = std::collections::BTreeMap::new();
    for remote in &e.remote_ids {
        let key = match remote.source.to_lowercase().as_str() {
            "imdb" => "imdb",
            "themoviedb.com" => "tmdb",
            "wikidata" => "wikidata",
            _ => continue,
        };
        if !remote.id.is_empty() {
            ids.entry(key.to_string())
                .or_insert_with(|| remote.id.clone());
        }
    }
    ids
}

fn homepage(e: &Extended) -> String {
    e.remote_ids
        .iter()
        .find(|r| r.source.eq_ignore_ascii_case("official website"))
        .map(|r| r.id.clone())
        .unwrap_or_default()
}

fn keywords(e: &Extended) -> Vec<String> {
    e.tags
        .iter()
        .chain(e.tag_options.iter())
        .filter(|t| !t.name.is_empty())
        .map(|t| t.name.clone())
        .collect()
}

/// Company names by role. A series lists them in one array tagged with a role,
/// a movie in an object keyed by role.
struct Companies {
    networks: Vec<String>,
    production: Vec<String>,
}

fn companies(e: &Extended) -> Companies {
    let mut out = Companies {
        networks: Vec::new(),
        production: Vec::new(),
    };
    let mut add = |role: &str, name: &str| {
        let list = match role.to_lowercase().as_str() {
            "network" => &mut out.networks,
            "production company" | "production" | "studio" => &mut out.production,
            _ => return,
        };
        if !name.is_empty() && !list.iter().any(|n| n == name) {
            list.push(name.to_string());
        }
    };
    match &e.companies {
        serde_json::Value::Array(items) => {
            for item in items {
                let role = item["companyType"]["companyTypeName"]
                    .as_str()
                    .unwrap_or("");
                add(role, item["name"].as_str().unwrap_or(""));
            }
        }
        serde_json::Value::Object(map) => {
            for (role, items) in map {
                for item in items.as_array().into_iter().flatten() {
                    add(role, item["name"].as_str().unwrap_or(""));
                }
            }
        }
        _ => {}
    }
    if let Some(network) = &e.original_network {
        add("network", &network.name);
    }
    out
}

#[async_trait]
impl Provider for Client {
    fn name(&self) -> &str {
        "tvdb"
    }

    async fn search_movie(&self, q: &Query) -> Result<Vec<Candidate>> {
        self.search("movie", q).await
    }

    async fn movie(&self, external_id: &str) -> Result<MovieInfo> {
        valid_id("movie", external_id)?;
        let e = self.extended("movies", external_id).await?;
        let lang = self.language_code();
        let title = pick_title(&e, &lang);
        let release_date = e
            .first_release
            .as_ref()
            .map(|r| r.date.clone())
            .filter(|d| !d.is_empty())
            .or_else(|| e.releases.first().map(|r| r.date.clone()))
            .unwrap_or_default();
        let year = e
            .year
            .parse::<i64>()
            .ok()
            .filter(|y| *y > 0)
            .unwrap_or_else(|| year_of(&release_date));
        let companies = companies(&e);
        Ok(MovieInfo {
            credits: e.characters.as_deref().map(credits),
            provider: "tvdb".to_string(),
            external_id: if e.id.is_empty() {
                external_id.to_string()
            } else {
                e.id.clone()
            },
            other_ids: other_ids(&e),
            aliases: aliases(&e, &title),
            title,
            original_title: e.name.clone(),
            original_language: code2(&e.original_language),
            year,
            release_date,
            runtime_s: e.runtime * 60,
            status: e
                .status
                .as_ref()
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            overview: pick_overview(&e, &lang),
            homepage: homepage(&e),
            content_rating: content_rating(&e, &self.country_code()),
            genres: e.genres.iter().map(|g| g.name.clone()).collect(),
            keywords: keywords(&e),
            production_companies: companies.production,
            production_countries: e
                .production_countries
                .iter()
                .map(|c| c.name.clone())
                .filter(|n| !n.is_empty())
                .collect(),
            spoken_languages: e
                .spoken_languages
                .iter()
                .map(|l| english_name(l).unwrap_or(l.as_str()).to_string())
                .collect(),
            posters: image_refs(&e.artworks, MOVIE_POSTER, &lang, false),
            backdrops: image_refs(&e.artworks, MOVIE_BACKGROUND, &lang, true),
            logos: image_refs(&e.artworks, MOVIE_LOGO, &lang, false),
            ..MovieInfo::default()
        })
    }

    fn as_series(&self) -> Option<&dyn SeriesProvider> {
        Some(self)
    }

    fn as_poster_resolver(&self) -> Option<&dyn PosterResolver> {
        Some(self)
    }
}

#[async_trait]
impl SeriesProvider for Client {
    async fn search_series(&self, q: &Query) -> Result<Vec<Candidate>> {
        self.search("series", q).await
    }

    async fn series(&self, external_id: &str) -> Result<SeriesInfo> {
        valid_id("series", external_id)?;
        let e = self.extended("series", external_id).await?;
        let lang = self.language_code();
        let title = pick_title(&e, &lang);
        let year = e
            .year
            .parse::<i64>()
            .ok()
            .filter(|y| *y > 0)
            .unwrap_or_else(|| year_of(&e.first_aired));
        let companies = companies(&e);
        let id = if e.id.is_empty() {
            external_id.to_string()
        } else {
            e.id.clone()
        };
        // Aired order only: it is the numbering libraries use.
        let seasons = e
            .seasons
            .iter()
            .filter(|s| s.kind.as_ref().is_some_and(|k| k.kind == "official"))
            .map(|s| SeasonInfo {
                provider: "tvdb".to_string(),
                series_id: id.clone(),
                number: s.number,
                posters: if s.image.is_empty() {
                    Vec::new()
                } else {
                    vec![ImageRef {
                        url: absolute_image(&s.image),
                        ..ImageRef::default()
                    }]
                },
                ..SeasonInfo::default()
            })
            .collect();
        Ok(SeriesInfo {
            credits: e.characters.as_deref().map(credits),
            provider: "tvdb".to_string(),
            external_id: id,
            other_ids: other_ids(&e),
            aliases: aliases(&e, &title),
            title,
            original_title: e.name.clone(),
            original_language: code2(&e.original_language),
            year,
            first_air_date: e.first_aired.clone(),
            status: e
                .status
                .as_ref()
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            overview: pick_overview(&e, &lang),
            homepage: homepage(&e),
            content_rating: content_rating(&e, &self.country_code()),
            genres: e.genres.iter().map(|g| g.name.clone()).collect(),
            keywords: keywords(&e),
            production_companies: companies.production,
            networks: companies.networks,
            spoken_languages: if e.original_language.is_empty() {
                Vec::new()
            } else {
                vec![english_name(&e.original_language)
                    .unwrap_or(e.original_language.as_str())
                    .to_string()]
            },
            posters: image_refs(&e.artworks, SERIES_POSTER, &lang, false),
            backdrops: image_refs(&e.artworks, SERIES_BACKGROUND, &lang, true),
            logos: image_refs(&e.artworks, SERIES_LOGO, &lang, false),
            seasons,
            ..SeriesInfo::default()
        })
    }

    async fn season(&self, external_id: &str, season_number: i64) -> Result<SeasonInfo> {
        valid_id("series", external_id)?;
        let all = self.all_episodes(external_id).await?;
        let mut episodes: Vec<&TvdbEpisode> = all
            .iter()
            .filter(|e| e.season_number == season_number)
            .collect();
        if episodes.is_empty() {
            return Err(Error::not_found(format!(
                "tvdb: series {external_id} season {season_number}: not found"
            )));
        }
        episodes.sort_by_key(|e| e.number);
        let air_date = episodes
            .iter()
            .map(|e| e.aired.as_str())
            .filter(|d| !d.is_empty())
            .min()
            .unwrap_or_default()
            .to_string();
        Ok(SeasonInfo {
            provider: "tvdb".to_string(),
            series_id: external_id.to_string(),
            number: season_number,
            air_date,
            episodes: episodes
                .into_iter()
                .map(|e| EpisodeInfo {
                    external_id: e.id.to_string(),
                    season_number: e.season_number,
                    number: e.number,
                    absolute_number: e.absolute_number,
                    title: e.name.clone(),
                    overview: e.overview.clone(),
                    air_date: e.aired.clone(),
                    runtime_s: e.runtime * 60,
                    stills: if e.image.is_empty() {
                        Vec::new()
                    } else {
                        vec![ImageRef {
                            url: absolute_image(&e.image),
                            ..ImageRef::default()
                        }]
                    },
                    // TVDB has one size: lists and the details share it.
                    large_stills: Vec::new(),
                })
                .collect(),
            ..SeasonInfo::default()
        })
    }
}

#[async_trait]
impl PosterResolver for Client {
    async fn poster_url(&self, path: &str) -> Result<String> {
        Ok(absolute_image(path))
    }
}
