use axum::body::Body;
use http::{header, HeaderValue, Method, Request};
use serde_json::json;

use super::*;
use crate::server::app_tests::new_env_with;
use crate::server::tests::{test_server_with, TestResponse, TestServer};

const HOUSE: &str = "http://192.168.1.10:23976";
const PUBLIC: &str = "https://media.example.com/tv";
const ADDRESSES: &str = "/api/v1/server/addresses";
const PROOF: &str = "/api/v1/server/proof";
const CHALLENGE: &str = "a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebf";

fn url(text: &str) -> PublicUrl {
    PublicUrl::parse(text).expect("url")
}

async fn server() -> TestServer {
    test_server_with(false, Some(url(PUBLIC))).await
}

fn proof_request(challenge: &str, address: &str) -> Request<Body> {
    let body = json!({ "challenge": challenge, "address": address }).to_string();
    Request::builder()
        .method(Method::POST)
        .uri(PROOF)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .expect("request")
}

/// Asks for a proof as an app at `client` does, behind this computer's proxy.
async fn ask(server: &TestServer, client: &str, challenge: &str, address: &str) -> TestResponse {
    let request = proof_request(challenge, address);
    server
        .send_from("127.0.0.1:5000", Some(client), request)
        .await
}

#[tokio::test]
async fn only_a_signed_in_person_hears_the_addresses_and_the_key() {
    let server = server().await;
    let refused = server.get(ADDRESSES, None).await;
    assert_eq!(refused.status, 401);
    let text = refused.json().to_string();
    assert!(!text.contains("192.168.1.10") && !text.contains("public_key"));
    assert_eq!(server.get(ADDRESSES, Some("wrong")).await.status, 401);

    server.create_user("carol", false).await;
    let token = server.token("carol").await;
    let answer = server.get(ADDRESSES, Some(&token)).await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");
    let body = answer.json();
    assert_eq!(body["id"], "0123456789abcdef0123456789abcdef");
    assert_eq!(body["public_key"].as_str().map(str::len), Some(64));
    assert_eq!(
        body["addresses"],
        json!([
            { "url": PUBLIC, "kind": "public" },
            { "url": HOUSE, "kind": "local" },
        ])
    );
}

#[tokio::test]
async fn a_proof_holds_with_the_key_from_the_sign_in() {
    let server = server().await;
    server.create_user("carol", false).await;
    let token = server.token("carol").await;
    let known = server.get(ADDRESSES, Some(&token)).await.json();

    let answer = ask(&server, "192.168.1.20", CHALLENGE, HOUSE).await;
    assert_eq!(answer.status, 200);
    assert_eq!(answer.headers[header::CACHE_CONTROL], "no-store");
    let body = answer.json();
    // The public key comes only with the sign-in.
    assert_eq!(body.as_object().map(|fields| fields.len()), Some(1));

    let unhex = |text: &serde_json::Value| hex::decode(text.as_str().expect("text")).expect("hex");
    let mut signed = b"kownip-server-proof-v1\0".to_vec();
    signed.extend(hex::decode(CHALLENGE).expect("hex"));
    signed.extend(HOUSE.as_bytes());
    signed.extend(known["id"].as_str().expect("id").as_bytes());
    aws_lc_rs::signature::UnparsedPublicKey::new(
        &aws_lc_rs::signature::ED25519,
        unhex(&known["public_key"]),
    )
    .verify(&signed, &unhex(&body["signature"]))
    .expect("the proof holds");
}

#[tokio::test]
async fn a_wrong_question_gets_no_proof() {
    let server = server().await;
    let long = format!("https://media.example.com/{}", "a".repeat(512));
    for (n, (challenge, address, field)) in [
        ("", HOUSE, "challenge"),
        ("a0a1", HOUSE, "challenge"),
        (&"zz".repeat(32), HOUSE, "challenge"),
        (&CHALLENGE.repeat(2), HOUSE, "challenge"),
        (CHALLENGE, "", "address"),
        (CHALLENGE, "192.168.1.10:23976", "address"),
        (CHALLENGE, "ftp://192.168.1.10", "address"),
        (CHALLENGE, "http://me@192.168.1.10", "address"),
        (CHALLENGE, " http://192.168.1.10", "address"),
        (CHALLENGE, "http://192.168.1.10/\n", "address"),
        (CHALLENGE, &long, "address"),
    ]
    .into_iter()
    .enumerate()
    {
        let answer = ask(&server, &format!("192.168.1.{n}"), challenge, address).await;
        assert_eq!(answer.status, 400, "{challenge} {address}");
        assert_eq!(answer.error_code(), "invalid_proof_request");
        assert_eq!(answer.json()["error"]["details"]["field"], field);
    }
}

/// A machine with the server's house address in another network passes the
/// question on over the internet: the server sees where it comes from.
#[tokio::test]
async fn a_house_address_is_not_proven_to_the_internet() {
    let server = server().await;
    for (n, (client, address, status)) in [
        ("203.0.113.7", HOUSE, 403),
        ("2001:db8::7", HOUSE, 403),
        ("203.0.113.7", "http://[fd00::7]:23976", 403),
        ("203.0.113.7", "http://3232235786:23976", 403),
        ("203.0.113.7", "http://[::ffff:192.168.1.10]:23976", 403),
        ("203.0.113.7", PUBLIC, 200),
        ("192.168.1.20", HOUSE, 200),
        ("fd00::20", "http://[fd00::7]:23976", 200),
        ("100.100.1.2", HOUSE, 200),
        // Names that mean another machine in each house.
        ("203.0.113.7", "http://nas.local", 403),
        ("203.0.113.7", "http://NAS.Local.:23976", 403),
        ("203.0.113.7", "http://nas%2elocal", 403),
        ("203.0.113.7", "http://nas:23976", 403),
        ("203.0.113.7", "https://nas.", 403),
        ("203.0.113.7", "http://kownip.lan", 403),
        ("203.0.113.7", "http://kownip.home", 403),
        ("203.0.113.7", "http://kownip.internal", 403),
        ("203.0.113.7", "http://kownip.home.arpa", 403),
        ("203.0.113.7", "http://kownip.localhost", 403),
        ("203.0.113.7", "http://localhost:23976", 403),
        ("203.0.113.7", "http://kownip.localdomain", 403),
        ("203.0.113.7", "http://kownip.fritz.box", 403),
        ("203.0.113.7", "http://192.168.1.10.:23976", 403),
        ("192.168.1.20", "http://nas.local", 200),
        ("100.100.1.2", "https://nas", 200),
        ("203.0.113.7", "https://local.example.com", 200),
        ("203.0.113.7", "https://notlocal.lan.example", 200),
        // An address of a provider's or a VPN's shared network.
        ("203.0.113.7", "http://100.64.0.1:23976", 403),
        ("203.0.113.7", "http://100.127.255.254:23976", 403),
        ("203.0.113.7", "http://100.128.0.1:23976", 200),
        ("100.100.1.2", "http://100.64.0.1:23976", 200),
    ]
    .into_iter()
    .enumerate()
    {
        // Each from another address: one gets only a few proofs a second.
        let client = client.replace("203.0.113.7", &format!("203.0.113.{n}"));
        let answer = ask(&server, &client, CHALLENGE, address).await;
        assert_eq!(answer.status, status, "{client} {address}");
        if status == 403 {
            assert_eq!(answer.error_code(), "proof_refused");
        }
    }
}

/// A proxy that is not in the list still names the sender, and one that is may
/// name it in a way the server does not read elsewhere.
#[tokio::test]
async fn a_house_address_is_not_proven_through_a_proxy_to_the_internet() {
    let server = server().await;
    let (xff, forwarded) = ("x-forwarded-for", "forwarded");
    let (real, cloudflare, akamai) = ("x-real-ip", "cf-connecting-ip", "true-client-ip");
    for (peer, headers, address, status) in [
        ("172.18.0.5:5000", vec![(xff, "203.0.113.7")], HOUSE, 403),
        ("172.18.0.5:5000", vec![(xff, "2001:db8::7")], HOUSE, 403),
        (
            "172.18.0.5:5000",
            vec![(xff, "203.0.113.7:443")],
            HOUSE,
            403,
        ),
        // What the sender wrote itself does not hide what the proxy added.
        (
            "172.18.0.5:5000",
            vec![(xff, "192.168.1.20, 203.0.113.7")],
            HOUSE,
            403,
        ),
        (
            "172.18.0.5:5000",
            vec![(xff, "192.168.1.20"), (xff, "203.0.113.7")],
            HOUSE,
            403,
        ),
        ("172.18.0.5:5000", vec![(xff, "unknown")], HOUSE, 403),
        // Bytes that are not text do not hide the rest.
        (
            "172.18.0.5:5000",
            vec![(xff, "\u{e9}, 203.0.113.7")],
            HOUSE,
            403,
        ),
        ("172.18.0.5:5000", vec![(xff, "\u{e9}")], HOUSE, 403),
        (
            "172.18.0.5:5000",
            vec![(forwarded, "for=192.168.1.20;for=203.0.113.7")],
            HOUSE,
            403,
        ),
        ("172.18.0.5:5000", vec![(real, "203.0.113.7")], HOUSE, 403),
        (
            "172.18.0.5:5000",
            vec![(cloudflare, "203.0.113.7")],
            HOUSE,
            403,
        ),
        ("172.18.0.5:5000", vec![(akamai, "203.0.113.7")], HOUSE, 403),
        (
            "127.0.0.1:5000",
            vec![(xff, "192.168.1.20"), (real, "203.0.113.7")],
            HOUSE,
            403,
        ),
        (
            "172.18.0.5:5000",
            vec![(forwarded, "proto=http;For=203.0.113.7")],
            HOUSE,
            403,
        ),
        (
            "172.18.0.5:5000",
            vec![(forwarded, r#"for="[2001:db8::7]:4711""#)],
            HOUSE,
            403,
        ),
        (
            "172.18.0.5:5000",
            vec![(forwarded, "for=192.168.1.20, for=203.0.113.7")],
            HOUSE,
            403,
        ),
        (
            "172.18.0.5:5000",
            vec![(forwarded, "for=_hidden")],
            HOUSE,
            403,
        ),
        (
            "172.18.0.5:5000",
            vec![(forwarded, "proto=http")],
            HOUSE,
            403,
        ),
        // A listed proxy.
        ("127.0.0.1:5000", vec![(xff, "unknown")], HOUSE, 403),
        (
            "127.0.0.1:5000",
            vec![(xff, "192.168.1.20"), (forwarded, "for=203.0.113.7")],
            HOUSE,
            403,
        ),
        // Everyday use: the public name from outside and from the house.
        ("127.0.0.1:5000", vec![(xff, "203.0.113.7")], PUBLIC, 200),
        ("172.18.0.5:5000", vec![(xff, "203.0.113.7")], PUBLIC, 200),
        ("127.0.0.1:5000", vec![(xff, "192.168.1.20")], PUBLIC, 200),
        ("172.18.0.5:5000", vec![(xff, "192.168.1.20")], PUBLIC, 200),
        ("172.18.0.5:5000", vec![(real, "203.0.113.7")], PUBLIC, 200),
        // An empty header names nobody.
        (
            "172.18.0.5:5000",
            vec![
                (xff, ""),
                (forwarded, ""),
                (real, " "),
                (cloudflare, ""),
                (akamai, ""),
            ],
            HOUSE,
            200,
        ),
        ("172.18.0.5:5000", vec![(real, "192.168.1.20")], HOUSE, 200),
        // The house itself: directly, and through a proxy in it.
        ("192.168.1.20:5000", vec![], HOUSE, 200),
        ("127.0.0.1:5000", vec![(xff, "192.168.1.20")], HOUSE, 200),
        ("172.18.0.5:5000", vec![(xff, "192.168.1.20")], HOUSE, 200),
        (
            "172.18.0.5:5000",
            vec![(xff, "192.168.1.20:4711")],
            HOUSE,
            200,
        ),
        ("172.18.0.5:5000", vec![(xff, "fd00::20")], HOUSE, 200),
        (
            "172.18.0.5:5000",
            vec![(forwarded, r#"for="[fd00::20]";proto=http, for=10.0.0.3"#)],
            HOUSE,
            200,
        ),
    ] {
        let mut request = proof_request(CHALLENGE, address);
        for (name, value) in &headers {
            request.headers_mut().append(
                *name,
                HeaderValue::from_bytes(value.as_bytes()).expect("header"),
            );
        }
        let answer = server.send_from(peer, None, request).await;
        assert_eq!(answer.status, status, "{peer} {headers:?} {address}");
    }
}

/// A phone at home often comes over its public IPv6 address. It is at home when
/// the server's own address is of the same network.
#[tokio::test]
async fn a_public_ipv6_address_of_the_house_is_inside() {
    let server = server().await;
    let xff = "x-forwarded-for";
    let (own, name) = ("[2001:db8:1:2::10]:23976", "http://nas.local:23976");
    for (local, peer, hops, status) in [
        (Some(own), "[2001:db8:1:2:aaaa::20]:5000", None, 200),
        (Some(own), "[2001:db8:1:3::20]:5000", None, 403),
        (Some(own), "203.0.113.7:5000", None, 403),
        (None, "[2001:db8:1:2::20]:5000", None, 403),
        // The address of the connection is the proxy's; the hops decide too.
        (
            Some(own),
            "[2001:db8:1:2::5]:5000",
            Some("2001:db8:1:2::20"),
            200,
        ),
        (
            Some(own),
            "[2001:db8:1:2::5]:5000",
            Some("2001:db8:9::20"),
            403,
        ),
        (
            Some(own),
            "[2001:db8:1:2::5]:5000",
            Some("2001:db8:1:2::20, 2001:db8:9::20"),
            403,
        ),
        (
            Some("[::1]:23976"),
            "[::1]:5000",
            Some("2001:db8:1:2::20"),
            403,
        ),
        (Some("[fd00::10]:23976"), "[fd00::20]:5000", None, 200),
        // IPv4 has no such network: neighbours of a provider are strangers.
        (Some("203.0.113.5:23976"), "203.0.113.7:5000", None, 403),
        (
            Some("[::ffff:203.0.113.5]:23976"),
            "[::ffff:203.0.113.7]:5000",
            None,
            403,
        ),
    ] {
        let mut request = proof_request(CHALLENGE, name);
        if let Some(local) = local {
            let local = LocalAddr(local.parse().expect("address"));
            request.extensions_mut().insert(local);
        }
        if let Some(hops) = hops {
            let hops = hops.parse().expect("header");
            request.headers_mut().insert(xff, hops);
        }
        let answer = server.send_from(peer, None, request).await;
        assert_eq!(answer.status, status, "{peer} {hops:?} to {local:?}");
    }
    // They share one network, so they also share the higher limit.
    let house = House {
        net: Some([0x2001, 0xdb8, 1, 2]),
    };
    let limit = |ip: &str| house.proofs_per_second(ip.parse().expect("ip"));
    assert_eq!(limit("2001:db8:1:2::"), 5_000);
    assert_eq!(limit("2001:db8:1:3::"), 10);
}

/// Behind a proxy that is not in the list, or Docker's gateway, all have one
/// address: a stranger must not use up what the others need.
#[tokio::test]
async fn a_shared_address_gets_many_proofs() {
    let server = server().await;
    for client in ["172.17.0.1", "100.64.0.7", "fd00::1"] {
        for n in 0..100 {
            let answer = ask(&server, client, CHALLENGE, PUBLIC).await;
            assert_eq!(answer.status, 200, "{client}, proof {n}");
        }
    }
    // But not any number, and a stranger with an address of its own far fewer.
    let limit = |ip: &str| House { net: None }.proofs_per_second(ip.parse().expect("ip"));
    assert_eq!((limit("172.17.0.1"), limit("203.0.113.7")), (5_000, 10));
}

#[tokio::test]
async fn one_address_gets_only_so_many_proofs() {
    let server = server().await;
    let mut limited = 0;
    // One home changes its IPv6 address as it likes.
    for n in 0..60 {
        let answer = ask(&server, &format!("2001:db8::{n:x}"), CHALLENGE, PUBLIC).await;
        if answer.status == 429 {
            assert_eq!(answer.error_code(), "rate_limited");
            assert!(answer.headers.contains_key(header::RETRY_AFTER));
            limited += 1;
        }
    }
    assert!(limited > 0);
    let other = ask(&server, "198.51.100.9", CHALLENGE, PUBLIC).await;
    assert_eq!(other.status, 200, "another address is not held back");
}

/// Finding and proving never stop the start of the server.
#[tokio::test]
async fn a_server_without_its_key_starts_and_proves_nothing() {
    let folder = tempfile::tempdir().expect("folder");
    let path = folder.path().join("moss.db").to_string_lossy().into_owned();
    let db = moss_platform::db::open("sqlite", &path)
        .await
        .expect("open");
    db.migrate().await.expect("migrate");
    // The database takes everything but the key.
    db.query(
        "CREATE TRIGGER no_key BEFORE INSERT ON server_values WHEN NEW.key = 'server_key' \
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(&db)
    .await
    .expect("trigger");
    db.close().await;

    let env = new_env_with(|cfg| cfg.db_dsn = path).await;
    let (status, _, _) = env.call(Method::GET, "/api/v1/server", None).await;
    assert_eq!(status, 200);
    let (status, body, _) = env.call(Method::GET, ADDRESSES, None).await;
    assert_eq!((status, &body["error"]["code"]), (500, &json!("internal")));
    let asked = json!({ "challenge": CHALLENGE, "address": PUBLIC });
    let (status, body, _) = env.call(Method::POST, PROOF, Some(asked)).await;
    assert_eq!((status, &body["error"]["code"]), (500, &json!("internal")));
    // The cause was told at the start: each request has its own line only.
    let log = env.logs.captured();
    let lines = log.lines().filter(|line| line.contains(PROOF)).count();
    assert_eq!(lines, 1, "{log}");
}

#[test]
fn a_set_address_is_public_only_over_https() {
    let kinds = |set: &str| -> Vec<(String, &'static str)> {
        ways(Some(&url(set)), vec![HOUSE.to_string()])
            .into_iter()
            .map(|way| (way.url, way.kind))
            .collect()
    };
    let house = (HOUSE.to_string(), "local");
    let with = |set: &str, kind| vec![(set.to_string(), kind), house.clone()];
    assert_eq!(
        kinds("https://media.example.com"),
        with("https://media.example.com", "public")
    );
    assert_eq!(
        kinds("https://203.0.113.5"),
        with("https://203.0.113.5", "public")
    );
    assert_eq!(kinds("http://10.0.0.5"), with("http://10.0.0.5", "local"));
    assert_eq!(kinds("https://10.0.0.5"), with("https://10.0.0.5", "local"));
    // Not worth a try, or not safe, from another device.
    for set in [
        HOUSE,
        "http://media.example.com",
        "http://localhost:5174",
        "https://localhost",
        "http://127.0.0.1:8080",
        "http://[::1]:8080",
    ] {
        assert_eq!(kinds(set), std::slice::from_ref(&house), "{set}");
    }
}
