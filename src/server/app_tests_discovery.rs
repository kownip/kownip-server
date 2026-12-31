//! The answers for searching apps through the whole app: the settings and the
//! server's name change them at once. Loopback only.

use http::Method;
use serde_json::{json, Value};

use super::app_tests::new_env;

const CONFIG: &str = "/api/v1/admin/config";

async fn ask(to: std::net::SocketAddr) -> Value {
    let app = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let question = format!(
        "{:<512}",
        r#"{"q":"kownip","v":1,"n":"00112233445566778899aabbccddeeff"}"#
    );
    app.send_to(question.as_bytes(), to).await.expect("send");
    let mut buf = [0u8; 512];
    let len = tokio::time::timeout(std::time::Duration::from_secs(10), app.recv(&mut buf))
        .await
        .expect("an answer")
        .expect("receive");
    serde_json::from_slice(&buf[..len]).expect("json")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn searching_apps_hear_what_the_settings_say() {
    let env = new_env().await;
    let discovery = &env.app.discovery;
    discovery
        .open(moss_discovery::Http {
            addr: "127.0.0.1:0".parse().expect("address"),
            https_only: None,
        })
        .await;
    assert_eq!(discovery.question_addr().await, None, "off in tests");

    let patch = |body: Value| env.call(Method::PATCH, CONFIG, Some(body));
    let (status, _, _) = patch(json!({"KOWNIP_LOCAL_DISCOVERY": "true"})).await;
    assert_eq!(status, 200);
    discovery.apply().await;
    let addr = discovery.question_addr().await.expect("on");
    let (_, server, _) = env.call(Method::GET, "/api/v1/server", None).await;
    let answer = ask(addr).await;
    assert_eq!(answer["id"], server["id"]);
    assert_eq!(answer["id"].as_str().map(str::len), Some(32));

    let (status, _, _) = patch(json!({"KOWNIP_SERVER_NAME": "Cinema"})).await;
    assert_eq!(status, 200);
    discovery.apply().await;
    let addr = discovery.question_addr().await.expect("on");
    assert_eq!(ask(addr).await["name"], "Cinema");

    let (status, _, _) = patch(json!({"KOWNIP_LOCAL_DISCOVERY": "false"})).await;
    assert_eq!(status, 200);
    discovery.apply().await;
    assert_eq!(discovery.question_addr().await, None);
}
