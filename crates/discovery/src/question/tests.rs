use super::*;
use std::time::Duration;

const ID: &str = "0123456789abcdef0123456789abcdef";
const NONCE: &str = "00112233445566778899aabbccddeeff";

fn question() -> Vec<u8> {
    let mut text = format!(r#"{{"q":"kownip","v":1,"n":"{NONCE}"}}"#).into_bytes();
    text.resize(QUESTION_LEN, b' ');
    text
}

fn answer(name: &str) -> Answer {
    Answer::new(&Identity::new(ID, name, 23976, false))
}

fn ask(from: &str) -> Option<String> {
    let now = Instant::now();
    reply(
        &answer("Home"),
        &mut Limiter::new(TOGETHER, now),
        &question(),
        from.parse().expect("address"),
        now,
    )
}

#[test]
fn a_question_is_answered_in_the_agreed_form() {
    assert_eq!(
        answer("Living room").to(&question()).expect("answer"),
        format!(
            r#"{{"a":"kownip","v":1,"n":"{NONCE}","id":"{ID}","name":"Living room","port":23976,"https":false}}"#
        )
    );
}

#[test]
fn only_senders_on_a_private_network_get_an_answer() {
    for near in [
        "127.0.0.1:4000",
        "10.1.2.3:4000",
        "172.31.0.9:4000",
        "192.168.1.20:4000",
        "169.254.9.9:4000",
        "[::1]:4000",
        "[fd12:3456::1]:4000",
        "[fe80::1]:4000",
        "[::ffff:192.168.1.20]:4000",
    ] {
        assert!(ask(near).is_some(), "{near}");
    }
    for far in [
        "203.0.113.9:4000",
        "8.8.8.8:4000",
        "172.32.0.1:4000",
        "100.64.0.1:4000",
        "0.0.0.0:4000",
        "255.255.255.255:4000",
        "224.0.0.251:4000",
        "[2001:db8::1]:4000",
        "[::]:4000",
        "[ff02::1]:4000",
        "[::ffff:8.8.8.8]:4000",
        // Addresses that carry a private one.
        "[::192.168.1.20]:4000",
        "[64:ff9b::c0a8:114]:4000",
        "[2002:c0a8:0114::1]:4000",
        // No port to answer to.
        "192.168.1.20:0",
    ] {
        assert!(ask(far).is_none(), "{far}");
    }
}

#[test]
fn an_answer_is_never_longer_than_its_question() {
    for name in [
        String::new(),
        "a".repeat(1000),
        "\"".repeat(1000),
        "\\".repeat(1000),
        "é".repeat(1000),
        "\u{1f3e0}".repeat(1000),
    ] {
        let answer = answer(&name);
        let text = answer.to(&question()).expect("answer");
        assert!(text.len() <= QUESTION_LEN, "{}", text.len());
        serde_json::from_str::<serde_json::Value>(&text).expect("json");
        for len in 0..QUESTION_LEN {
            if let Some(text) = answer.to(&question()[..len]) {
                assert!(text.len() <= len);
            }
        }
    }
}

#[test]
fn anything_else_gets_no_answer() {
    let answer = answer("Home");
    let own = answer.to(&question()).expect("answer");
    let mut long = question();
    long.push(b' ');
    let fill = |text: &str| format!("{text:<QUESTION_LEN$}").into_bytes();
    for packet in [
        Vec::new(),
        vec![b' '; QUESTION_LEN],
        vec![0; QUESTION_LEN],
        vec![b'{'; QUESTION_LEN],
        long,
        // An answer is not a question.
        fill(&own),
        fill(&format!(r#"{{"q":"other","v":1,"n":"{NONCE}"}}"#)),
        fill(&format!(r#"{{"q":"kownip","v":2,"n":"{NONCE}"}}"#)),
        fill(&format!(r#"{{"q":"kownip","v":1,"n":"{}"}}"#, &NONCE[1..])),
        fill(&format!(r#"{{"q":"kownip","v":1,"n":"{NONCE}0"}}"#)),
        fill(&format!(
            r#"{{"q":"kownip","v":1,"n":"{}\""}}"#,
            &NONCE[..30]
        )),
        fill(r#"{"q":"kownip","v":1}"#),
        fill(&format!(r#"{{"q":"kownip","v":1,"n":"{NONCE}"}} x"#)),
    ] {
        assert_eq!(
            answer.to(&packet),
            None,
            "{}",
            String::from_utf8_lossy(&packet)
        );
    }
}

#[test]
fn an_address_that_asks_too_often_waits() {
    let start = Instant::now();
    let mut limiter = Limiter::new(TOGETHER, start);
    let answer = answer("Home");
    let mut ask = |from: &str, at: Duration| {
        let from = from.parse().expect("address");
        reply(&answer, &mut limiter, &question(), from, start + at).is_some()
    };
    let answered = (0..100)
        .filter(|n| ask(&format!("192.168.1.20:{}", 4000 + n), Duration::ZERO))
        .count();
    assert_eq!(answered, 10, "all ports of an address share its limit");
    assert!(!ask("[::ffff:192.168.1.20]:4000", Duration::ZERO));
    assert!(ask("192.168.1.21:4000", Duration::ZERO));
    assert!(ask("192.168.1.20:4000", Duration::from_secs(1)));
}

/// A question with random bytes changed, cut or added never panics, and what
/// is answered is never longer.
#[test]
fn broken_questions_do_not_panic() {
    let answer = answer("Home");
    let mut random = crate::tests::Random::new(1);
    for _ in 0..200_000 {
        let packet = random.broken(&question());
        if let Some(text) = answer.to(&packet) {
            assert!(text.len() <= packet.len());
        }
    }
}

/// 200 questions a second with false private senders, and 1,000.
#[test]
fn false_senders_do_not_drown_the_real_ones() {
    for flood in [200u32, 1_000, 4_000] {
        let start = Instant::now();
        let mut limiter = Limiter::new(TOGETHER, start);
        let answer = answer("Home");
        let mut ask = |from: String, at: Duration| {
            let from = from.parse().expect("address");
            reply(&answer, &mut limiter, &question(), from, start + at).is_some()
        };
        let mut answered = 0;
        for n in 0..flood * 3 {
            let at = Duration::from_secs(3) * n / (flood * 3);
            ask(format!("10.{}.{}.1:4000", n / 256, n % 256), at);
            // Three phones, each four times a second.
            if n % (flood / 12).max(1) == 0 {
                answered += u32::from(ask(format!("192.168.1.{}:4000", n % 3), at));
            }
        }
        assert!(answered >= 36, "{answered} at {flood} a second");
    }
}

/// A server on one address does not get what is sent to all: another socket
/// hears it, and the answer still comes from the server's address.
#[tokio::test]
async fn a_question_to_all_is_answered_from_the_servers_address() {
    let bind = || async { UdpSocket::bind("127.0.0.1:0").await.expect("bind") };
    let (own, ear, app) = (bind().await, bind().await, bind().await);
    let addr = |socket: &UdpSocket| socket.local_addr().expect("address");
    let (server, all) = (addr(&own), addr(&ear));
    let desk = std::sync::Arc::new(Desk::new(own, &Identity::new(ID, "Home", 23976, false)));
    let stop = CancellationToken::new();
    let task = |net: &str| {
        let (desk, stop, net) = (desk.clone(), stop.clone(), net.parse().expect("net"));
        (desk, stop, net)
    };

    let mut buf = [0u8; QUESTION_LEN];
    {
        let (desk, stop, net) = task("127.0.0.0/8");
        let serve = desk.serve_broadcasts(&ear, net, &stop);
        let asked = async {
            app.send_to(&question(), all).await.expect("send");
            app.recv_from(&mut buf).await.expect("an answer")
        };
        tokio::select! {
            () = serve => panic!("ended"),
            (_, from) = asked => assert_eq!(from, server),
        }
    }
    // A sender of another network, whose question a router passed on.
    let (desk, stop, net) = task("10.0.0.0/8");
    let serve = desk.serve_broadcasts(&ear, net, &stop);
    let asked = async {
        app.send_to(&question(), all).await.expect("send");
        tokio::time::timeout(Duration::from_millis(300), app.recv_from(&mut buf)).await
    };
    tokio::select! {
        () = serve => panic!("ended"),
        got = asked => assert!(got.is_err()),
    }
}
