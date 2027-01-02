//! The search for titles online, and requests for them.

use serde_json::{json, Value};

use super::market::Shop;
use super::{delete, get, patch, post, put, Gate, Report};

const REQUEST: &str = "/api/v1/requests/{id}";

/// The stored id of `title`, found online.
async fn online(g: &Gate, title: &str, kind: &str) -> String {
    let query: String = url::form_urlencoded::byte_serialize(title.as_bytes()).collect();
    let found = g
        .send(
            get("/api/v1/search/online").q(&format!("q={query}&kind={kind}")),
            200,
        )
        .await;
    let items = found.json["items"].as_array().cloned().unwrap_or_default();
    let hit = items
        .iter()
        .find(|i| i["title"] == title && i["discovery"] == true);
    hit.unwrap_or_else(|| panic!("{title} is not in {items:?}"))["id"]
        .as_str()
        .expect("id")
        .to_string()
}

pub(super) async fn run() -> Report {
    let s = Shop::open().await;
    let (w, g) = (&s.w, &s.w.g);
    let film = online(g, "Ocean's Eleven", "movie").await;
    let other = online(g, "Dune: Part Two", "movie").await;
    let show = online(g, "Game of Thrones", "series").await;
    g.send(get("/api/v1/search/online").q("q=batman&year=1989"), 200)
        .await;
    g.send(get("/api/v1/search/online"), 400).await;

    g.send(get("/api/v1/metadata/{id}").p("id", &show), 200)
        .await;
    for title in [&film, &show] {
        g.send(get("/api/v1/metadata/{id}/details").p("id", title), 200)
            .await;
        g.send(get("/api/v1/metadata/{id}/similar").p("id", title), 200)
            .await;
    }
    let season = get("/api/v1/metadata/{id}/seasons/{number}").p("number", "1");
    g.send(season.clone().p("id", &show), 200).await;
    g.send(season.p("id", &film), 404).await;
    g.send(post("/api/v1/metadata/{id}/refresh").p("id", &show), 409)
        .await;
    let tagged = super::market::indexer("Tagged", &s.market);
    g.send(post("/api/v1/admin/indexers").json(tagged), 201)
        .await;
    let options = get("/api/v1/requests/options");
    g.send(options.clone().q(&format!("metadata_id={film}")), 200)
        .await;
    g.send(options.clone().q(&format!("metadata_id={show}")), 200)
        .await;
    g.send(options.q("metadata_id=nope"), 400).await;

    let everyone = json!({"user_ids": [g.env.user_id("viewer").await]});
    for library in [&w.films, &w.shows] {
        let access = put("/api/v1/admin/libraries/{id}/access").p("id", library);
        g.send(access.json(everyone.clone()), 200).await;
    }

    // A user's request waits; an administrator decides.
    let ask = async |body: Value| {
        g.send(post("/api/v1/requests").viewer().json(body), 201)
            .await
    };
    let wanted = ask(json!({"metadata_id": film})).await;
    let again = json!({"metadata_id": film});
    g.send(post("/api/v1/requests").viewer().json(again), 409)
        .await;
    let advanced = json!({"metadata_id": other, "profile_id": s.profile});
    g.send(post("/api/v1/requests").viewer().json(advanced), 403)
        .await;
    g.send(
        post("/api/v1/requests")
            .viewer()
            .json(json!({"metadata_id": "nope"})),
        400,
    )
    .await;
    for kind in [
        moss_catalog::IMAGE_POSTER,
        moss_catalog::IMAGE_BACKDROP,
        moss_catalog::IMAGE_LOGO,
    ] {
        w.art(moss_catalog::OWNER_METADATA, &film, kind).await;
    }
    let id = wanted.s("id");
    for template in [
        "/images/requests/{id}/poster",
        "/images/requests/{id}/backdrop",
        "/images/requests/{id}/logo",
    ] {
        g.send(get(template).p("id", &id).viewer(), 200).await;
        g.send(get(template).p("id", &id).q("w=0"), 400).await;
    }
    g.send(get(REQUEST).p("id", &id).viewer(), 200).await;
    g.send(get("/api/v1/requests").viewer(), 200).await;
    // The viewer's requests are what "others" asked for, to the administrator.
    g.send(get("/api/v1/requests"), 200).await;
    g.send(
        get("/api/v1/requests").q("all=true&state=pending&limit=5"),
        200,
    )
    .await;
    let who = g.send(get("/api/v1/admin/users").q("limit=1"), 200).await;
    let one = who.json["items"][0]["id"].as_str().unwrap().to_string();
    let filtered = g
        .send(
            get("/api/v1/requests").q(&format!("all=true&state=pending&limit=5&user_id={one}")),
            200,
        )
        .await;
    assert!(filtered.json["total"].is_i64(), "{}", filtered.json);
    g.send(get("/api/v1/requests").q("state=odd"), 400).await;
    let approve = post("/api/v1/admin/requests/{id}/approve");
    g.send(approve.clone().p("id", &id), 200).await;
    g.send(approve.p("id", &id), 409).await;
    let search = post("/api/v1/admin/requests/{id}/search");
    g.send(search.clone().p("id", &id), 200).await;

    let seasons = ask(json!({"metadata_id": show, "seasons": [1, 2]})).await;
    assert!(seasons.json["also_created"].is_array(), "{}", seasons.json);
    g.send(
        post("/api/v1/requests")
            .viewer()
            .json(json!({"metadata_id": show, "season": 1})),
        200,
    )
    .await;
    let decline = post("/api/v1/admin/requests/{id}/decline").p("id", seasons.s("id"));
    g.send(decline.clone().json(json!({"why": "no"})), 400)
        .await;
    g.send(decline.clone().json(json!({"reason": "Not this one"})), 200)
        .await;
    g.send(decline.json(json!({})), 409).await;
    ask(json!({"metadata_id": show, "season": 1, "episodes": [1]})).await;
    g.send(search.p("id", seasons.s("id")), 409).await;

    // An administrator picks everything.
    let everything = json!({"metadata_id": other, "library_id": w.films, "profile_id": s.profile,
        "client_id": s.client, "tags": ["fast"], "folder": "Dune 2", "search": false,
        "minimum_availability": "released"});
    let own = g
        .send(post("/api/v1/requests").json(everything), 201)
        .await
        .s("id");
    g.send(delete(REQUEST).p("id", &own), 200).await;
    g.send(delete(REQUEST).p("id", &own), 409).await;
    g.send(get("/api/v1/requests").q("all=true"), 200).await;

    let off = json!({"KOWNIP_SEARCH_ONLINE_FOR_USERS": "false"});
    g.send(patch("/api/v1/admin/config").json(off), 200).await;
    g.send(get("/api/v1/search/online").q("q=dune").viewer(), 403)
        .await;
    for of_provider in [
        get("/api/v1/metadata/{id}/details"),
        get("/api/v1/metadata/{id}/seasons/{number}").p("number", "1"),
        get("/api/v1/metadata/{id}/similar"),
    ] {
        g.send(of_provider.p("id", &show).viewer(), 403).await;
    }
    s.w.g.report()
}
