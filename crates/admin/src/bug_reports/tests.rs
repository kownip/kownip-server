//! Bug report tests: the files (whole after a crash, two writers, one broken
//! ticket, images nobody holds), and the routes with the shapes that kow reads
//! (`kow/apps/app/src/bug-reports/wire.ts`).

use std::path::PathBuf;

use ::http::{header, HeaderMap, Method, StatusCode};
use axum::body::Body;
use axum::extract::Request;
use axum::middleware::{from_fn, Next};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use moss_platform::api::{self, Failure};
use moss_platform::identity::{with_user, User};

use super::store::NEW;
use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nthe pixels";
const BASE: &str = "/api/v1/admin/bug-reports";

fn ann() -> Person {
    Person {
        id: "ann1".to_string(),
        name: "Ann".to_string(),
    }
}

fn text(text: &str, edited_at: i64) -> DraftText {
    DraftText {
        text: text.to_string(),
        context: Context {
            page: "/title/7".to_string(),
            ..Context::default()
        },
        editor: "form-1".to_string(),
        edited_at,
    }
}

struct Files {
    data: tempfile::TempDir,
    store: Store,
}

fn files() -> Files {
    let data = tempfile::tempdir().expect("temp dir");
    let store = Store::open(data.path());
    Files { data, store }
}

impl Files {
    fn path(&self, rest: &str) -> PathBuf {
        self.data.path().join("bug-reports").join(rest)
    }

    /// A ticket with one image, sent from a draft.
    fn ticket(&self) -> (Ticket, String) {
        self.store
            .save_draft(&ann(), NEW, text("The menu is cut off\non my phone", 1))
            .expect("save");
        let (image, draft) = self.store.add_image(&ann(), NEW, PNG).expect("image");
        let (ticket, new) = self
            .store
            .create_from_draft(&ann(), &draft.id)
            .expect("create");
        assert!(new);
        (ticket, image)
    }
}

// --- the files -----------------------------------------------------------

#[test]
fn a_draft_becomes_a_ticket_with_its_images() {
    let f = files();
    let (ticket, image) = f.ticket();
    assert_eq!(ticket.number, 1);
    assert_eq!(ticket.title, "The menu is cut off");
    assert_eq!(ticket.context.page, "/title/7");
    assert_eq!(ticket.messages[0].images, [image.as_str()]);
    assert_eq!(f.store.image(&ticket.id, &image).expect("image").1, PNG);
    assert_eq!(f.store.draft(&ann(), NEW).expect("draft"), None);
    assert!(!f.path("drafts/ann1/new").exists());
    // What is on disk is what was answered.
    assert_eq!(f.store.get(&ticket.id).expect("get"), ticket);
}

#[test]
fn a_draft_that_is_sent_twice_makes_one_ticket() {
    let f = files();
    f.store
        .save_draft(&ann(), NEW, text("Once", 1))
        .expect("save");
    let draft = f
        .store
        .draft(&ann(), NEW)
        .expect("draft")
        .expect("a draft")
        .id;
    let sent: Vec<bool> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| f.store.create_from_draft(&ann(), &draft).expect("send").1))
            .collect();
        threads
            .into_iter()
            .map(|t| t.join().expect("thread"))
            .collect()
    });
    assert_eq!(sent.iter().filter(|new| **new).count(), 1);
    assert_eq!(f.store.list().expect("list").len(), 1);

    // The same for a reply.
    let saved = f
        .store
        .save_draft(&ann(), &draft, text("More", 1))
        .expect("save")
        .expect("a draft");
    for _ in 0..2 {
        let ticket = f
            .store
            .reply_from_draft(&ann(), &draft, &saved.id)
            .expect("reply");
        assert_eq!(ticket.messages.len(), 2);
    }
}

#[test]
fn a_crash_between_the_ticket_and_its_draft_loses_and_doubles_nothing() {
    let f = files();
    let (ticket, image) = f.ticket();
    // As if the draft had not been removed yet.
    let dir = f.path("drafts/ann1/new");
    std::fs::create_dir_all(&dir).expect("dir");
    let draft = Draft {
        id: ticket.id.clone(),
        text: "The menu is cut off".to_string(),
        images: vec![image.clone()],
        context: Context::default(),
        editor: String::new(),
        edited_at: 1,
    };
    std::fs::write(
        dir.join("draft.json"),
        serde_json::to_vec(&draft).expect("json"),
    )
    .expect("write");
    let (again, new) = f
        .store
        .create_from_draft(&ann(), &ticket.id)
        .expect("send again");
    assert!(!new);
    assert_eq!(again, ticket);
    assert!(!dir.exists());
    assert!(f.path(&format!("{}/{image}", ticket.id)).exists());
}

#[test]
fn two_writers_lose_no_message() {
    let f = files();
    let (ticket, _) = f.ticket();
    // Two stores over one folder, as two listeners have.
    let other = Store::open(f.data.path());
    std::thread::scope(|scope| {
        for store in [&f.store, &other] {
            scope.spawn(|| {
                for n in 0..20 {
                    store
                        .reply(&ann(), &ticket.id, &format!("message {n}"))
                        .expect("reply");
                }
            });
        }
    });
    assert_eq!(
        f.store.get(&ticket.id).expect("get").messages.len(),
        1 + 2 * 20
    );
}

#[test]
fn numbers_go_up_and_are_not_used_again() {
    let f = files();
    let first = f
        .store
        .create(&ann(), "One", Context::default())
        .expect("1");
    let second = f
        .store
        .create(&ann(), "Two", Context::default())
        .expect("2");
    assert_eq!((first.number, second.number), (1, 2));
    f.store.delete(&second.id).expect("delete");
    let third = f
        .store
        .create(&ann(), "Three", Context::default())
        .expect("3");
    assert_eq!(third.number, 3);
    let numbers: Vec<u64> = f
        .store
        .list()
        .expect("list")
        .iter()
        .map(|t| t.number)
        .collect();
    assert_eq!(numbers, [3, 1]);
}

#[test]
fn a_broken_ticket_is_left_out_and_its_files_are_kept() {
    let f = files();
    let (broken, image) = f.ticket();
    let good = f
        .store
        .create(&ann(), "Another", Context::default())
        .expect("create");
    std::fs::write(f.path(&format!("{}/ticket.json", broken.id)), "{ half").expect("break");
    let listed = f.store.list().expect("the list still loads");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, good.id);
    // The clean-up at start does not take what it cannot read for garbage.
    Store::open(f.data.path());
    assert!(f.path(&format!("{}/{image}", broken.id)).exists());
    // It can still be deleted.
    f.store.delete(&broken.id).expect("delete");
    assert!(!f.path(&broken.id).exists());
}

#[test]
fn images_that_nobody_holds_are_removed() {
    let f = files();
    let (ticket, held) = f.ticket();
    let orphan = format!("{}.png", "a".repeat(32));
    let half = f.path(&format!("{}/ticket.json.tmp", ticket.id));
    std::fs::write(f.path(&format!("{}/{orphan}", ticket.id)), PNG).expect("orphan");
    std::fs::write(&half, "{").expect("half a write");
    // A send that stopped before its ticket was written.
    let unsent = f.path(&"b".repeat(32));
    std::fs::create_dir_all(&unsent).expect("dir");
    std::fs::write(unsent.join(&orphan), PNG).expect("image");
    let (kept, _) = f.store.add_image(&ann(), NEW, PNG).expect("image");
    std::fs::write(f.path(&format!("drafts/ann1/new/{orphan}")), PNG).expect("orphan");

    Store::open(f.data.path());
    assert!(f.path(&format!("{}/{held}", ticket.id)).exists());
    assert!(!f.path(&format!("{}/{orphan}", ticket.id)).exists());
    assert!(!half.exists());
    assert!(!unsent.exists());
    assert!(f.path(&format!("drafts/ann1/new/{kept}")).exists());
    assert!(!f.path(&format!("drafts/ann1/new/{orphan}")).exists());
}

#[test]
fn a_removed_image_goes_and_an_empty_draft_goes_with_it() {
    let f = files();
    let (first, _) = f.store.add_image(&ann(), NEW, PNG).expect("image");
    let (second, _) = f.store.add_image(&ann(), NEW, PNG).expect("image");
    let draft = f
        .store
        .remove_image(&ann(), NEW, &first)
        .expect("remove")
        .expect("a draft");
    assert_eq!(draft.images, [second.as_str()]);
    assert!(!f.path(&format!("drafts/ann1/new/{first}")).exists());
    assert_eq!(
        f.store.remove_image(&ann(), NEW, &second).expect("remove"),
        None
    );
    assert!(!f.path("drafts/ann1/new").exists());
}

#[test]
fn an_older_save_of_the_same_form_does_not_win() {
    let f = files();
    f.store
        .save_draft(&ann(), NEW, text("The whole text", 20))
        .expect("save");
    let kept = f
        .store
        .save_draft(&ann(), NEW, text("The who", 10))
        .expect("save")
        .expect("a draft");
    assert_eq!(kept.text, "The whole text");
    // Another form (another device) is not compared by its clock.
    let other = DraftText {
        editor: "form-2".to_string(),
        ..text("From the phone", 5)
    };
    let kept = f
        .store
        .save_draft(&ann(), NEW, other)
        .expect("save")
        .expect("a draft");
    assert_eq!(kept.text, "From the phone");
}

#[test]
fn deleting_a_ticket_deletes_the_replies_that_were_not_sent() {
    let f = files();
    let (ticket, _) = f.ticket();
    f.store
        .add_image(&ann(), &ticket.id, PNG)
        .expect("reply draft");
    f.store.delete(&ticket.id).expect("delete");
    assert!(!f.path(&ticket.id).exists());
    assert!(!f.path(&format!("drafts/ann1/{}", ticket.id)).exists());
    assert!(f.store.draft(&ann(), &ticket.id).is_err());
}

#[test]
fn a_full_store_takes_no_more_and_keeps_the_draft() {
    let f = files();
    let store = f.store.clone().with_max_bytes(600);
    store
        .save_draft(&ann(), NEW, text("Text fits", 1))
        .expect("save");
    let big = [PNG, &[0; 600]].concat();
    let refused = store.add_image(&ann(), NEW, &big).expect_err("full");
    let Failure::Api(error) = refused else {
        panic!("not an API error")
    };
    assert_eq!(error.code, "issues_full");
    assert_eq!(
        store.draft(&ann(), NEW).expect("draft").expect("kept").text,
        "Text fits"
    );
}

#[test]
fn titles_are_the_first_line_cut() {
    assert_eq!(title_of("\n  \n Broken \nmore"), "Broken");
    assert_eq!(title_of(""), "Screenshot");
    let cut = title_of(&"é".repeat(MAX_TITLE_CHARS + 1));
    assert_eq!(cut.chars().count(), MAX_TITLE_CHARS);
    assert!(cut.ends_with('…'));
}

// --- the routes ----------------------------------------------------------

struct Api {
    files: Files,
    router: axum::Router,
}

fn api() -> Api {
    let files = files();
    let mut mux = api::Mux::new();
    http::Handler::with_store(files.store.clone()).routes(&mut mux);
    let router = mux
        .router()
        .layer(from_fn(|mut request: Request, next: Next| async move {
            with_user(
                request.extensions_mut(),
                User {
                    id: "ann1".to_string(),
                    username: "ann".to_string(),
                    display_name: "Ann".to_string(),
                    is_admin: true,
                },
            );
            next.run(request).await
        }));
    Api { files, router }
}

impl Api {
    async fn raw(
        &self,
        method: Method,
        path: &str,
        kind: &str,
        body: Vec<u8>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let request = Request::builder()
            .method(method)
            .uri(format!("{BASE}{path}"))
            .header(header::CONTENT_TYPE, kind)
            .body(Body::from(body))
            .expect("request");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("response");
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.expect("body").to_bytes().to_vec();
        (parts.status, parts.headers, bytes)
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let (status, _, bytes) = self
            .raw(method, path, "application/json", body.into_bytes())
            .await;
        (
            status.as_u16(),
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn upload(&self, slot: &str, bytes: &[u8]) -> (u16, Value) {
        let path = format!("/drafts/{slot}/images");
        let (status, _, body) = self
            .raw(Method::POST, &path, "image/png", bytes.to_vec())
            .await;
        (
            status.as_u16(),
            serde_json::from_slice(&body).unwrap_or(Value::Null),
        )
    }
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or_default()
}

/// The field names of an object, sorted: what `wire.ts` declares.
fn fields(value: &Value) -> Vec<&str> {
    let mut names: Vec<&str> = value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    names.sort_unstable();
    names
}

#[tokio::test]
async fn a_report_from_the_first_letter_to_done() {
    let api = api();
    assert_eq!(
        api.call(Method::GET, "/drafts/new", None).await,
        (200, json!({ "draft": null }))
    );
    let context = json!({ "page": "/", "version": "0.1.0", "window": "390x844", "browser": "X" });
    let (status, saved) = api
        .call(
            Method::PUT,
            "/drafts/new",
            Some(json!({ "text": "Broken", "context": context, "editor": "e", "edited_at": 5 })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        fields(&saved["draft"]),
        ["context", "edited_at", "editor", "id", "images", "text"]
    );
    let (status, uploaded) = api.upload("new", PNG).await;
    assert_eq!(status, 201);
    assert_eq!(fields(&uploaded), ["draft", "image"]);
    assert_eq!(uploaded["draft"]["text"], "Broken");
    let image = uploaded["image"].as_str().expect("name").to_string();

    let send = json!({ "draft": uploaded["draft"]["id"] });
    let (status, ticket) = api.call(Method::POST, "", Some(send.clone())).await;
    assert_eq!(status, 201);
    assert_eq!(
        fields(&ticket),
        [
            "context",
            "created_at",
            "id",
            "messages",
            "number",
            "reporter",
            "status",
            "title",
            "updated_at"
        ]
    );
    assert_eq!(
        fields(&ticket["messages"][0]),
        ["at", "author", "id", "images", "text"]
    );
    assert_eq!(ticket["reporter"], json!({ "id": "ann1", "name": "Ann" }));
    assert_eq!(ticket["context"], context);
    assert_eq!(ticket["status"], "open");
    // A second press of Send.
    let (status, again) = api.call(Method::POST, "", Some(send)).await;
    assert_eq!((status, &again), (200, &ticket));

    let id = ticket["id"].as_str().expect("id").to_string();
    let (status, headers, bytes) = api
        .raw(
            Method::GET,
            &format!("/{id}/images/{image}"),
            "text/plain",
            Vec::new(),
        )
        .await;
    assert_eq!((status.as_u16(), bytes.as_slice()), (200, PNG));
    assert_eq!(headers[header::CONTENT_TYPE], "image/png");
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert!(headers[header::CACHE_CONTROL]
        .to_str()
        .expect("text")
        .starts_with("private"));

    let (status, replied) = api
        .call(
            Method::POST,
            &format!("/{id}/messages"),
            Some(json!({ "text": "Fixed in 1a2b3c" })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(replied["messages"][1]["text"], "Fixed in 1a2b3c");
    let (status, done) = api
        .call(
            Method::PATCH,
            &format!("/{id}"),
            Some(json!({ "status": "done", "title": " Menu " })),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        (&done["status"], &done["title"]),
        (&json!("done"), &json!("Menu"))
    );

    let (_, open) = api.call(Method::GET, "?status=open", None).await;
    assert_eq!(open, json!({ "items": [], "open": 0, "done": 1 }));
    let (_, all) = api.call(Method::GET, "", None).await;
    assert_eq!(
        fields(&all["items"][0]),
        [
            "context",
            "created_at",
            "id",
            "image",
            "messages",
            "number",
            "reporter",
            "status",
            "title",
            "updated_at"
        ]
    );
    assert_eq!(all["items"][0]["messages"], 2);
    assert_eq!(all["items"][0]["image"], image);

    assert_eq!(
        api.call(Method::DELETE, &format!("/{id}"), None).await.0,
        204
    );
    assert_eq!(api.call(Method::GET, &format!("/{id}"), None).await.0, 404);
}

#[tokio::test]
async fn a_path_out_of_the_folder_is_not_found() {
    let api = api();
    let (ticket, image) = api.files.ticket();
    std::fs::write(api.files.data.path().join("secret.key"), "secret").expect("write");
    let id = &ticket.id;
    let upper = id.to_uppercase();
    for path in [
        "/x1".to_string(),
        format!("/{upper}"),
        "/..%2f..".to_string(),
        "/drafts".to_string(),
        format!("/{id}%2fticket.json"),
        format!("/{id}/images/ticket.json"),
        format!("/{id}/images/..%2f..%2fsecret.key"),
        format!("/{id}/images/{}", image.replace(".png", ".svg")),
        format!("/..%2fbug-reports/images/{image}"),
        "/drafts/..%2f..".to_string(),
        format!("/drafts/{}", "a".repeat(32)),
        "/drafts/new/images/..%2fdraft.json".to_string(),
        "/drafts/new/images/draft.json".to_string(),
    ] {
        let (status, body) = api.call(Method::GET, &path, None).await;
        assert_eq!((status, code(&body)), (404, "not_found"), "{path}");
    }
    for path in ["/..%2f..", "/drafts", "/drafts/..%2f..", "/x1"] {
        let (status, _) = api.call(Method::DELETE, path, None).await;
        assert_eq!(status, 404, "{path}");
    }
    assert!(api.files.data.path().join("secret.key").exists());
    assert!(api.files.path(id).exists());
}

#[tokio::test]
async fn only_real_images_of_a_sane_size_are_taken() {
    let api = api();
    for bytes in [
        b"<svg xmlns='http://www.w3.org/2000/svg'/>".as_slice(),
        b"<html><script>alert(1)</script>",
        b"RIFF\0\0\0\0WAVE",
        b"",
    ] {
        let (status, body) = api.upload("new", bytes).await;
        assert_eq!((status, code(&body)), (415, "unsupported_media_type"));
    }
    let large = [PNG, &vec![0; MAX_IMAGE_BYTES]].concat();
    let (status, body) = api.upload("new", &large).await;
    assert_eq!((status, code(&body)), (413, "body_too_large"));
    assert!(
        !api.files.path("drafts").exists(),
        "a refusal stores nothing"
    );

    for (bytes, ending) in [
        (b"\xff\xd8\xff\xe0jpeg".as_slice(), ".jpg"),
        (b"GIF89a....", ".gif"),
        (b"RIFF\x10\0\0\0WEBPVP8 ", ".webp"),
    ] {
        let (status, body) = api.upload("new", bytes).await;
        assert_eq!(status, 201);
        assert!(body["image"].as_str().expect("name").ends_with(ending));
    }
    for _ in 3..MAX_IMAGES {
        assert_eq!(api.upload("new", PNG).await.0, 201);
    }
    let (status, body) = api.upload("new", PNG).await;
    assert_eq!((status, code(&body)), (400, "invalid_note"));
}

#[tokio::test]
async fn bad_texts_and_states_are_refused() {
    let api = api();
    let long = "x".repeat(MAX_TEXT_CHARS + 1);
    for (body, want) in [
        (json!({ "text": " " }), "invalid_note"),
        (json!({}), "invalid_note"),
        (json!({ "text": long }), "invalid_note"),
        (
            json!({ "text": "x", "context": { "page": "x".repeat(MAX_CONTEXT_CHARS + 1) } }),
            "invalid_client",
        ),
        (json!({ "txt": "x" }), "invalid_json"),
    ] {
        let (status, answer) = api.call(Method::POST, "", Some(body)).await;
        assert_eq!((status, code(&answer)), (400, want));
    }
    let (status, answer) = api
        .call(Method::POST, "", Some(json!({ "draft": "a".repeat(32) })))
        .await;
    assert_eq!((status, code(&answer)), (404, "not_found"));

    let (ticket, _) = api.files.ticket();
    let path = format!("/{}", ticket.id);
    for (body, want) in [
        (json!({ "status": "fixed" }), "invalid_state"),
        (json!({ "title": "" }), "invalid_title"),
        (json!({}), "invalid_title"),
    ] {
        let (status, answer) = api.call(Method::PATCH, &path, Some(body)).await;
        assert_eq!((status, code(&answer)), (400, want));
    }
    let (status, answer) = api.call(Method::GET, "?status=old", None).await;
    assert_eq!((status, code(&answer)), (400, "invalid_state"));
}
