//! An answer that begins while its segment is still being converted.

use super::*;
use http_body_util::BodyExt as _;

fn answer(status: u16, body: &str) -> VodResponse {
    VodResponse {
        status,
        body: body.into(),
        ..VodResponse::default()
    }
}

/// vod, which says twice that the conversion goes on, and then answers.
async fn slow(status: u16) -> Response {
    serve_early(VodRequest::default(), move |request| async move {
        let on_wait = request.on_wait.clone().unwrap();
        on_wait(answer(200, "a"));
        tokio::task::yield_now().await;
        on_wait(answer(200, "b"));
        answer(status, "end")
    })
    .await
}

#[tokio::test]
async fn a_slow_segment_arrives_in_pieces() {
    let response = slow(200).await;
    assert_eq!(response.status(), 200);
    assert!(!response.headers().contains_key(header::CONTENT_LENGTH));
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body, "abend");
}

/// The status is out by then, so the player must see that the answer is cut.
#[tokio::test]
async fn a_conversion_that_fails_late_cuts_the_answer() {
    let mut body = slow(503).await.into_body();
    for piece in ["a", "b"] {
        let frame = body.frame().await.unwrap().unwrap();
        assert_eq!(frame.into_data().unwrap(), piece);
    }
    assert!(body.frame().await.unwrap().is_err());
}

#[tokio::test]
async fn an_answer_in_time_keeps_its_status_and_length() {
    let response = serve_early(VodRequest::default(), |_| async { answer(503, "busy") }).await;
    assert_eq!(response.status(), 503);
    assert_eq!(response.headers()[header::CONTENT_LENGTH], "4");
}

/// A client that goes away ends its request in vod, which stops the wait.
#[tokio::test]
async fn a_client_that_leaves_ends_the_request() {
    let (open, mut gone) = mpsc::channel::<()>(1);
    let response = serve_early(VodRequest::default(), |request| async move {
        let _open = open;
        request.on_wait.unwrap()(answer(200, "a"));
        std::future::pending().await
    })
    .await;
    assert!(gone
        .try_recv()
        .is_err_and(|e| e == mpsc::error::TryRecvError::Empty));
    drop(response);
    assert_eq!(gone.recv().await, None);
}

#[test]
fn only_a_whole_get_over_http_1_1_can_begin_early() {
    let request = |method: &str, version, range: bool| {
        let mut request = http::Request::builder().method(method).version(version);
        if range {
            request = request.header(header::RANGE, "bytes=0-1");
        }
        can_begin_early(&request.body(Body::empty()).unwrap())
    };
    assert!(request("GET", http::Version::HTTP_11, false));
    assert!(request("GET", http::Version::HTTP_2, false));
    assert!(!request("GET", http::Version::HTTP_10, false));
    assert!(!request("HEAD", http::Version::HTTP_11, false));
    assert!(!request("GET", http::Version::HTTP_11, true));
}
