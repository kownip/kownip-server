//! Files for other apps: access keys, the `/x/` URLs, the WebDAV share and the
//! `.strm` export; and the Usenet downloads of other apps.

use base64::Engine as _;
use serde_json::{json, Value};

use super::world::World;
use super::{delete, get, patch, post, put, Gate, Report, Req};
use moss_download::usenet_testkit::{mkv, nzb_of, posted};
use moss_files::{jobs::strm, keys};
use moss_platform::secrets::Secret;

async fn set(g: &Gate, settings: Value) {
    g.send(patch("/api/v1/admin/config").json(settings), 200)
        .await;
}

pub(super) async fn run() -> Report {
    let w = World::build().await;
    let g = &w.g;
    let keys = "/api/v1/admin/access-keys";
    let admin = g.env.user_id("admin").await;
    let key = g
        .send(
            post(keys).json(json!({"name": "Infuse", "user_id": admin})),
            201,
        )
        .await;
    g.send(post(keys).json(json!({"name": "", "user_id": admin})), 400)
        .await;
    let stale = g.stale_admin("stale").await;
    let refused = g
        .send(
            post(keys)
                .token(&stale)
                .json(json!({"name": "Infuse", "user_id": admin})),
            403,
        )
        .await;
    assert_eq!(refused.json["error"]["code"], "recent_sign_in_required");
    let (id, secret) = (key.s("id"), key.s("secret"));

    let mac_key = keys::MacKey::of(&Secret::new(secret.clone()));
    let x = |file: &str| {
        let mac = keys::mac(&mac_key, file);
        get("/x/{key}/{mac}/{file}/{name}")
            .anon()
            .p("key", &id)
            .p("mac", mac)
            .p("file", file)
            .p("name", "a.mkv")
    };
    let whole = g.send(x(&w.batman_file), 200).await;
    g.send(x(&w.batman_file).header("range", "bytes=0-3"), 206)
        .await;
    g.send(x(&w.batman_file).header("range", "bytes=999999-"), 416)
        .await;
    g.send(
        x(&w.batman_file).header("if-none-match", &whole.header("etag")),
        304,
    )
    .await;
    g.send(x(super::UNKNOWN), 404).await;
    g.send(x(&w.dune_file), 503).await;
    let wrong = get("/x/{key}/{mac}/{file}/{name}")
        .anon()
        .p("key", &id)
        .p("mac", "wrong");
    g.send(wrong.p("file", &w.batman_file).p("name", "a.mkv"), 401)
        .await;
    g.send(get(keys), 200).await;

    let basic = base64::engine::general_purpose::STANDARD.encode(format!("infuse:{secret}"));
    let dav = |path: &str| -> Req {
        get("/dav/library/{path}")
            .anon()
            .p("path", path)
            .header("authorization", &format!("Basic {basic}"))
    };
    let film = "Films/Batman (1989)/Batman (1989).mkv";
    g.send(dav(film), 404).await;
    set(g, json!({"KOWNIP_EXPORT_WEBDAV_ENABLED": "true"})).await;
    let whole = g.send(dav(film), 200).await;
    g.send(dav(film).header("range", "bytes=0-3"), 206).await;
    g.send(dav(film).header("range", "bytes=999999-"), 416)
        .await;
    g.send(
        dav(film).header("if-none-match", &whole.header("etag")),
        304,
    )
    .await;
    g.send(dav("Films/nothing.mkv"), 404).await;
    g.send(dav("Films"), 405).await;
    g.send(dav("Films").wire("DELETE"), 405).await;
    g.send(dav("Films").wire("PROPFIND").header("depth", "1"), 207)
        .await;
    g.send(dav("Films").wire("PROPFIND"), 403).await;
    g.send(dav("Films").wire("PROPFIND").header("depth", "two"), 400)
        .await;
    g.send(get("/dav/library/{path}").anon().p("path", film), 401)
        .await;

    let rebuild = post("/api/v1/admin/exports/strm/rebuild");
    g.send(rebuild.clone(), 409).await;
    let run = post("/api/v1/admin/schedules/{id}/run").p("id", "export.strm");
    g.send(run.clone(), 409).await;
    let folder = g.env.scratch_dir("strm");
    let on = [
        (strm::DIR_KEY, folder.display().to_string()),
        (strm::KEY_KEY, id.clone()),
        (strm::BASE_URL_KEY, "http://127.0.0.1:8080".to_string()),
        (strm::ENABLED_KEY, "true".to_string()),
    ];
    set(
        g,
        on.into_iter()
            .map(|(k, v)| (k.to_string(), v.into()))
            .collect::<serde_json::Map<_, _>>()
            .into(),
    )
    .await;
    g.send(rebuild, 202).await;
    g.send(run, 202).await;
    g.send(get("/api/v1/admin/schedules"), 200).await;
    set(g, json!({strm::ENABLED_KEY: "false"})).await;
    g.send(delete("/api/v1/admin/access-keys/{id}").p("id", &id), 204)
        .await;
    g.send(get(keys), 200).await;
    w.g.report()
}

/// The SABnzbd API and the upload of an NZB to the share: each has its own
/// switch, which is live.
pub(super) async fn usenet() -> Report {
    let g = Gate::with(crate::app::Deps::default(), |cfg| {
        cfg.export_sabnzbd_categories = "tv,movies,music".into();
    })
    .await;
    let keys = "/api/v1/admin/access-keys";
    let admin = g.env.user_id("admin").await;
    let new = json!({"name": "Sonarr", "user_id": admin});
    let secret = g.send(post(keys).json(new), 201).await.s("secret");
    let basic = base64::engine::general_purpose::STANDARD.encode(format!("sonarr:{secret}"));
    let nzb = nzb_of(&[posted("gate", "movie.mkv", &mkv(20_000), 1_700_000_000)]);
    let sab = |query: &str| {
        get("/sabnzbd/api")
            .anon()
            .q(&format!("{query}&apikey={secret}&output=json"))
    };
    let upload = |path: &str| {
        put("/dav/nzbs/{path}")
            .anon()
            .p("path", path)
            .header("authorization", &format!("Basic {basic}"))
            .file(&nzb)
    };

    g.send(sab("mode=version"), 404).await;
    g.send(upload("tv/Movie.nzb"), 404).await;
    set(&g, json!({"KOWNIP_EXPORT_SABNZBD_ENABLED": "true"})).await;
    set(&g, json!({"KOWNIP_EXPORT_WEBDAV_ENABLED": "true"})).await;
    g.send(sab("mode=queue").wire("DELETE"), 405).await;
    let categories = g.send(sab("mode=get_cats"), 200).await.json;
    assert_eq!(
        categories["categories"],
        json!(["*", "tv", "movies", "music"])
    );
    set(&g, json!({"KOWNIP_EXPORT_SABNZBD_CATEGORIES": "tv, anime"})).await;
    let categories = g.send(sab("mode=get_cats"), 200).await.json;
    assert_eq!(categories["categories"], json!(["*", "tv", "anime"]));

    g.send(upload("tv/Movie.nzb"), 503).await;
    // A client whose account nothing answers for.
    let port = kownip_mocks::http::closed_port().await;
    let client = json!({"name": "News", "kind": "usenet", "mode": "download",
        "accounts": [{"name": "Main", "host": "127.0.0.1", "port": port, "username": "u",
            "password": "p", "connections": 1}]});
    g.send(post("/api/v1/admin/download-clients").json(client), 201)
        .await;
    g.send(upload("tv/Movie.nzb"), 201).await;
    g.send(upload("tv/Movie.nzb"), 409).await;
    g.send(upload("music/Movie.nzb"), 409).await;
    g.send(upload("tv/Other.nzb").file(b"text"), 422).await;
    g.send(upload("tv/Other.txt"), 405).await;
    g.send(
        upload("tv/Other.nzb").header("content-range", "bytes 0-1/2"),
        400,
    )
    .await;
    let mut unsigned = upload("tv/Other.nzb");
    unsigned.headers.clear();
    g.send(unsigned, 401).await;

    for mode in ["queue", "history", "fullstatus", "get_config"] {
        g.send(sab(&format!("mode={mode}")), 200).await;
    }
    let ids = |answer: &Value, of: &str| -> Vec<String> {
        let slots = answer[of]["slots"].as_array().expect("slots").iter();
        slots
            .map(|slot| slot["filename"].to_string() + &slot["name"].to_string())
            .collect()
    };
    let queue = g.send(sab("mode=queue"), 200).await.json;
    let history = g.send(sab("mode=history"), 200).await.json;
    let found = ids(&queue, "queue").len() + ids(&history, "history").len();
    assert_eq!(found, 1, "{queue} {history}");

    set(&g, json!({"KOWNIP_EXPORT_SABNZBD_ENABLED": "false"})).await;
    g.send(sab("mode=version"), 404).await;
    g.report()
}
