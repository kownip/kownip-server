//! TMDB's lists, and what it says of each title on a page, kept in
//! `discover_lists` so that pages and users share them.

use std::collections::HashMap;
use std::future::Future;

use futures_util::stream::{self, StreamExt as _};
use moss_metadata::tmdb::{Filter, Listed, Showcase};
use moss_metadata::Kind;
use moss_platform::timestamp::{Duration, Timestamp, DAY};
use serde::de::DeserializeOwned;
use serde::Serialize;

use super::build::days_before;
use super::{Discover, LIST_KEPT};
use crate::Result;

/// The lists asked for at the same time.
const TOGETHER: usize = 8;
/// How long what TMDB says of a title is used.
const SHOWCASE_AGE: Duration = Duration(7 * DAY.0);

/// One list of TMDB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ask {
    /// What TMDB recommends beside a title.
    Like(Kind, i64),
    /// The titles of a filter, the most popular or the best rated.
    Popular(Kind, Filter),
}

impl Ask {
    /// Its key in `discover_lists`. `since` moves every day and is not in it:
    /// yesterday's list stands in when TMDB does not answer today.
    pub(super) fn key(&self) -> String {
        let name = |kind: &Kind| match kind {
            Kind::Movie => "movie",
            Kind::Series => "tv",
        };
        match self {
            Ask::Like(kind, id) => format!("like/{}/{id}", name(kind)),
            Ask::Popular(kind, f) => format!(
                "{}/{}/g{:?}/x{:?}/k{:?}/l{}/s{}/r{}/v{}/c{:?}/n{:?}/p{}{}{}{}{}",
                if f.best_rated { "rated" } else { "popular" },
                name(kind),
                f.genres,
                f.without_genres,
                f.keywords,
                f.language,
                f.service.unwrap_or(0),
                !f.since.is_empty(),
                f.min_votes,
                f.companies,
                f.networks,
                f.page,
                f.from,
                f.until,
                f.aired_until,
                f.min_rating.map_or_else(String::new, |r| format!("/m{r}")),
            ),
        }
    }

    /// How long its answer is used. What a service has changes fastest, and what
    /// comes out now or later.
    fn max_age(&self, now: Timestamp) -> Duration {
        let today = days_before(now, 0);
        match self {
            Ask::Popular(_, filter)
                if filter.service.is_some()
                    || filter.until >= today
                    || filter.aired_until >= today =>
            {
                DAY
            }
            _ => Duration(7 * DAY.0),
        }
    }
}

impl Discover {
    /// The answers to `asks` by key, and whether all of them are there. A list
    /// that TMDB does not answer now is the stored one, however old, and else
    /// missing. Without a TMDB key there are no lists, and none is missing.
    pub(super) async fn lists(
        &self,
        asks: Vec<Ask>,
        now: Timestamp,
    ) -> Result<(HashMap<String, Vec<Listed>>, bool)> {
        let mut by_key: HashMap<String, Ask> = HashMap::new();
        for ask in asks {
            by_key.entry(ask.key()).or_insert(ask);
        }
        let mut answers = stream::iter(by_key)
            .map(|(key, ask)| async move {
                let answer = self.list(&key, &ask, now).await;
                (key, answer)
            })
            .buffer_unordered(TOGETHER);
        let (mut found, mut complete) = (HashMap::new(), true);
        while let Some((key, answer)) = answers.next().await {
            let (items, current) = answer?;
            complete &= current;
            if let Some(items) = items {
                found.insert(key, items);
            }
        }
        Ok((found, complete))
    }

    async fn list(
        &self,
        key: &str,
        ask: &Ask,
        now: Timestamp,
    ) -> Result<(Option<Vec<Listed>>, bool)> {
        self.kept(key, ask.max_age(now), now, async {
            match ask {
                Ask::Like(kind, id) => self.tmdb.recommendations(*kind, *id).await,
                Ask::Popular(kind, filter) => self.tmdb.popular(*kind, filter).await,
            }
        })
        .await
    }

    /// What the tiles of `titles` show, by title (whether it is a series, and
    /// its TMDB id), and whether TMDB answered for all of them.
    pub(super) async fn showcases(
        &self,
        titles: Vec<(bool, i64)>,
        now: Timestamp,
    ) -> Result<(HashMap<(bool, i64), Showcase>, bool)> {
        let mut answers = stream::iter(titles)
            .map(|(series, id)| async move {
                let (kind, name) = if series {
                    (Kind::Series, "tv")
                } else {
                    (Kind::Movie, "movie")
                };
                let key = format!("showcase/{name}/{id}");
                let asked = self.tmdb.showcase(kind, id);
                (
                    (series, id),
                    self.kept(&key, SHOWCASE_AGE, now, asked).await,
                )
            })
            .buffer_unordered(TOGETHER);
        let (mut found, mut complete) = (HashMap::new(), true);
        while let Some((title, answer)) = answers.next().await {
            let (showcase, current) = answer?;
            complete &= current;
            if let Some(showcase) = showcase {
                found.insert(title, showcase);
            }
        }
        Ok((found, complete))
    }

    /// The stored answer `key` while it is younger than `max_age`, else the one
    /// that `asked` gets, which is stored. Also whether it is as new as it
    /// should be.
    async fn kept<T: Default + Serialize + DeserializeOwned>(
        &self,
        key: &str,
        max_age: Duration,
        now: Timestamp,
        asked: impl Future<Output = moss_metadata::Result<T>>,
    ) -> Result<(Option<T>, bool)> {
        let row = self
            .db
            .query("SELECT fetched_at, items FROM discover_lists WHERE list_key = ?")
            .bind(key)
            .fetch_optional(&self.db)
            .await?;
        let mut stored = None;
        if let Some(row) = row {
            let (at, items): (i64, String) = (row.get("fetched_at")?, row.get("items")?);
            stored = serde_json::from_str::<T>(&items).ok();
            if stored.is_some() && at > now.sub(max_age).0 {
                return Ok((stored, true));
            }
        }
        self.pace().await;
        let answer = match asked.await {
            Ok(answer) => answer,
            Err(e) if e.is_not_configured() => return Ok((None, true)),
            // TMDB no longer has the title.
            Err(moss_metadata::Error::NotFound(_)) => T::default(),
            Err(e) => {
                tracing::warn!(list = key, error = %e, "search: cannot fetch a TMDB list");
                return Ok((stored, false));
            }
        };
        let text = serde_json::to_string(&answer).map_err(|e| crate::context("store a list", e))?;
        self.db
            .query(
                "INSERT INTO discover_lists (list_key, fetched_at, items) VALUES (?, ?, ?) \
                 ON CONFLICT (list_key) DO UPDATE SET \
                 fetched_at = excluded.fetched_at, items = excluded.items",
            )
            .bind(key)
            .bind(now.0)
            .bind(text)
            .execute(&self.db)
            .await?;
        Ok((Some(answer), true))
    }

    /// Deletes the lists nothing has asked for lately.
    pub(super) async fn drop_old_lists(&self, now: Timestamp) -> Result<()> {
        self.db
            .query("DELETE FROM discover_lists WHERE fetched_at < ?")
            .bind(now.sub(LIST_KEPT).0)
            .execute(&self.db)
            .await?;
        // Nobody has opened the page of this topic in that time.
        self.db
            .query("DELETE FROM discover_pages WHERE built_at < ?")
            .bind(now.sub(LIST_KEPT).0)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}
