//! The Go tests of `internal/accounts/preferences`, ported.

use super::*;
use moss_platform::api::Failure;
use moss_platform::db::dbtest;

fn new_store(db: &dbtest::TestDb) -> Store {
    Store::new(db.db().clone(), None)
}

fn user() -> moss_platform::identity::User {
    moss_platform::identity::User {
        id: "u1".to_string(),
        ..moss_platform::identity::User::default()
    }
}

async fn body(response: axum::response::Response) -> (u16, serde_json::Value) {
    use http_body_util::BodyExt as _;
    let status = response.status().as_u16();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, value)
}

fn code(value: &serde_json::Value) -> &str {
    value
        .get("error")
        .and_then(|e| e.get("code"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
}

#[tokio::test]
async fn handler_refusals() {
    let db = dbtest::open_test_db().await;
    let handler = Handler::new(new_store(&db));
    let u1 = user();
    let big = format!(r#"{{"version":1,"pad":"{}"}}"#, "x".repeat(9 << 10));
    let cases: Vec<(&str, &str, &str, String, u16, &str)> = vec![
        (
            "unknown key on GET",
            "GET",
            "nope",
            String::new(),
            404,
            "unknown_preference",
        ),
        (
            "unknown key on PUT",
            "PUT",
            "nope",
            r#"{"value":{"version":1}}"#.to_string(),
            404,
            "unknown_preference",
        ),
        (
            "unknown key on DELETE",
            "DELETE",
            "nope",
            String::new(),
            404,
            "unknown_preference",
        ),
        (
            "missing value",
            "PUT",
            "subtitle-style",
            "{}".to_string(),
            400,
            "invalid_preference",
        ),
        (
            "value not an object",
            "PUT",
            "subtitle-style",
            r#"{"value":"hi"}"#.to_string(),
            400,
            "invalid_preference",
        ),
        (
            "value is null",
            "PUT",
            "subtitle-style",
            r#"{"value":null}"#.to_string(),
            400,
            "invalid_preference",
        ),
        (
            "no version",
            "PUT",
            "subtitle-style",
            r#"{"value":{"size":5}}"#.to_string(),
            400,
            "invalid_preference",
        ),
        (
            "version zero",
            "PUT",
            "subtitle-style",
            r#"{"value":{"version":0}}"#.to_string(),
            400,
            "invalid_preference",
        ),
        (
            "version not whole",
            "PUT",
            "subtitle-style",
            r#"{"value":{"version":1.5}}"#.to_string(),
            400,
            "invalid_preference",
        ),
        (
            "version is text",
            "PUT",
            "subtitle-style",
            r#"{"value":{"version":"1"}}"#.to_string(),
            400,
            "invalid_preference",
        ),
        (
            "too large",
            "PUT",
            "subtitle-style",
            format!(r#"{{"value":{big}}}"#),
            400,
            "invalid_preference",
        ),
        (
            "unknown field in body",
            "PUT",
            "subtitle-style",
            r#"{"value":{"version":1},"extra":1}"#.to_string(),
            400,
            "invalid_json",
        ),
        (
            "malformed JSON",
            "PUT",
            "subtitle-style",
            r#"{"value":"#.to_string(),
            400,
            "invalid_json",
        ),
    ];
    for (name, method, key, payload, want_status, want_code) in cases {
        let result = match method {
            "GET" => handler.get(&u1, key).await,
            "DELETE" => handler.delete(&u1, key).await,
            _ => handler.put(&u1, key, payload.into_bytes()).await,
        };
        let (status, value) = match result {
            Ok(response) => body(response).await,
            Err(failure) => body(failure.into_response_for_test()).await,
        };
        assert_eq!((status, code(&value)), (want_status, want_code), "{name}");
    }
    assert!(matches!(
        handler.store().get("u1", "subtitle-style").await,
        Err(Error::NotFound)
    ));
}

/// Turns a [`Failure`] into the response a handler would have sent, so the
/// tests read status and body the same way for both outcomes.
trait IntoResponseForTest {
    fn into_response_for_test(self) -> axum::response::Response;
}

impl IntoResponseForTest for Failure {
    fn into_response_for_test(self) -> axum::response::Response {
        moss_platform::api::finish(Err(self))
    }
}

// --- what is saved is what comes back ----------------------------------------

use proptest::prelude::*;

/// One JSON string as a client can write it: any character, as itself or as an escape.
fn json_string() -> impl Strategy<Value = String> {
    let piece = (any::<char>(), any::<bool>()).prop_map(|(c, escape)| match c {
        '"' | '\\' => format!("\\{c}"),
        '/' if escape => "\\/".to_string(),
        c if escape || (c as u32) < 0x20 => c
            .encode_utf16(&mut [0; 2])
            .iter()
            .map(|unit| format!("\\u{unit:04x}"))
            .collect(),
        c => c.to_string(),
    });
    proptest::collection::vec(piece, 0..12).prop_map(|pieces| format!("\"{}\"", pieces.concat()))
}

/// Any JSON text: numbers in every form, white space between the parts.
fn json_text() -> impl Strategy<Value = String> {
    let leaf = prop_oneof![
        Just("null".to_string()),
        Just("true".to_string()),
        "-?(0|[1-9][0-9]{0,24})(\\.[0-9]{1,24})?([eE][+-]?[0-9]{1,2})?",
        json_string(),
    ];
    let space = || "[ \t\r\n]{0,3}";
    leaf.prop_recursive(3, 24, 4, move |inner| {
        let item = (space(), inner.clone(), space()).prop_map(|(a, v, b)| format!("{a}{v}{b}"));
        let field = (space(), json_string(), space(), inner, space())
            .prop_map(|(a, k, b, v, c)| format!("{a}{k}{b}:{v}{c}"));
        prop_oneof![
            proptest::collection::vec(item, 0..4).prop_map(|v| format!("[{}]", v.join(","))),
            proptest::collection::vec(field, 0..4).prop_map(|v| format!("{{{}}}", v.join(","))),
        ]
    })
}

/// The text of `value` in a preference answer.
async fn stored_text(response: axum::response::Response) -> String {
    use http_body_util::BodyExt as _;
    #[derive(serde::Deserialize)]
    struct Answer {
        value: Box<RawValue>,
    }
    let bytes = response.into_body().collect().await.expect("body");
    let answer: Answer = serde_json::from_slice(&bytes.to_bytes()).expect("a preference answer");
    answer.value.get().to_string()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

#[test]
fn any_json_comes_back_byte_for_byte() {
    let rt = runtime();
    let db = rt.block_on(dbtest::open_test_db());
    let store = new_store(&db);
    proptest!(ProptestConfig::with_cases(256), |(text in json_text())| {
        let read: PutBody = decode(format!(r#"{{"value":{text}}}"#).into_bytes()).expect("valid JSON");
        // `null` is no document: the route refuses it.
        let Some(value) = read.value else {
            prop_assert_eq!(text, "null");
            return Ok(());
        };
        prop_assert_eq!(value.get(), &text);
        let back = rt.block_on(async {
            store.put("u1", "k", value.get()).await.expect("put");
            stored_text(answer(store.get("u1", "k").await.expect("get")).expect("answer")).await
        });
        prop_assert_eq!(back, text);
    });
}

#[test]
fn recent_searches_come_back_as_they_were_typed_after_every_save() {
    let rt = runtime();
    let db = rt.block_on(dbtest::open_test_db());
    let handler = Handler::new(new_store(&db));
    let typed = proptest::collection::vec(
        "\\PC{1,40}".prop_filter("blank", |q| !q.trim().is_empty()),
        1..8,
    );
    proptest!(ProptestConfig::with_cases(128), |(mut items in typed)| {
        items.push("amélie 日本 🎬".to_string());
        // A client saves the list it read, so an error of one save would grow with the next.
        for _ in 0..3 {
            let body = serde_json::json!({"value": {"version": 1, "items": items}});
            let (answer, text) = rt.block_on(async {
                let answer = handler.put(&user(), "recent-searches", body.to_string().into_bytes()).await.expect("put");
                let stored = handler.get(&user(), "recent-searches").await.expect("get");
                (stored_text(answer).await, stored_text(stored).await)
            });
            prop_assert_eq!(&answer, &text);
            let back: serde_json::Value = serde_json::from_str(&text).expect("JSON");
            prop_assert_eq!(&back["items"], &serde_json::json!(items));
            items = serde_json::from_value(back["items"].clone()).expect("items");
        }
    });
}

#[test]
fn setting_labels_are_in_title_case() {
    moss_platform::title_case::assert_title_case(REGISTRY.iter().map(|s| s.label));
}
