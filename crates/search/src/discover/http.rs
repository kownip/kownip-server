//! `GET /api/v1/discover`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::extract::State;
use axum::response::Response;
use http::StatusCode;
use moss_platform::api::{self, Failure};
use moss_platform::identity::{self, CurrentUser};
use serde::Serialize;

use super::build::SHORTEST_ROW;
use super::{Reader, Reason, RowKind, Work};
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
    because: Vec<String>,
    items: Vec<ItemJson>,
}

#[derive(Debug, Clone, Serialize)]
struct ItemJson {
    #[serde(flatten)]
    hit: HitJson,
    #[serde(rename = "match", skip_serializing_if = "Option::is_none")]
    fit: Option<MatchJson>,
}

#[derive(Debug, Clone, Serialize)]
struct MatchJson {
    percent: i64,
    because: Vec<String>,
}

#[derive(Debug, Serialize)]
struct DiscoverJson {
    status: Status,
    built_at: Option<String>,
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
            scope: Scope { all, libraries },
            beyond_libraries: online.is_some_and(|online| online.policy_for(user).is_ok()),
        })
    }

    /// Has the page made of every user who has none or an old one, so that it
    /// is there when they open it. A user whose page cannot be started does not
    /// keep the others from theirs.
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
        for user in users {
            let reader = match self.reader(&user).await {
                Ok(reader) => reader,
                Err(error) => {
                    tracing::warn!(user = %user.id, %error, "discover: cannot read what a user sees");
                    continue;
                }
            };
            if let Err(error) = discover.refresh(&reader, user.shown_name()).await {
                tracing::warn!(user = %user.id, %error, "discover: cannot start a page");
            }
        }
    }
}

/// Answers the stored page of the caller, and has it made when there is none or
/// it is old.
pub(crate) async fn discover(
    State(h): State<Arc<Handler>>,
    CurrentUser(user): CurrentUser,
) -> Result<Response, Failure> {
    let Some(discover) = &h.discover else {
        return Err(api::no_endpoint().into());
    };
    let reader = h.reader(&user).await.map_err(Failure::Internal)?;
    let (scope, beyond_libraries) = (reader.scope.clone(), reader.beyond_libraries);

    let stored = discover.stored(&user.id).await.map_err(Failure::internal)?;
    let old = match &stored {
        Some((page, at)) => discover
            .is_old(&reader, page, *at)
            .await
            .map_err(Failure::internal)?,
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
            (id, ItemJson { hit, fit })
        })
        .collect();
    let rows: Vec<RowJson> = page
        .rows
        .into_iter()
        .map(|row| RowJson {
            items: row
                .titles
                .iter()
                .filter_map(|id| items.get(id).cloned())
                .collect(),
            id: row.id,
            kind: row.kind,
            title: row.title,
            because: Reason::names(row.because, &scope),
        })
        .filter(|row| row.items.len() >= SHORTEST_ROW)
        .collect();
    // Empty because TMDB did not answer, not because there is nothing to show.
    let status = match status {
        Status::Ready if rows.is_empty() && !page.complete => Status::Failed,
        status => status,
    };
    let page = DiscoverJson {
        status,
        built_at: Some(at.rfc3339()),
        rows,
    };
    Ok(api::write_json(StatusCode::OK, &page))
}
