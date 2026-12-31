use super::*;
use std::time::Duration;

const ID: &str = "0123456789abcdef0123456789abcdef";

/// Pseudo-random packets, the same in every run.
pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % n.max(1)
    }

    /// `packet` with up to 8 bytes changed, sometimes cut or made longer.
    pub(crate) fn broken(&mut self, packet: &[u8]) -> Vec<u8> {
        let mut out = packet.to_vec();
        for _ in 0..self.below(9) {
            let at = self.below(out.len());
            out[at] = self.below(256) as u8;
        }
        match self.below(4) {
            0 => out.truncate(self.below(packet.len() + 1)),
            1 => out.extend((0..self.below(40)).map(|n| n as u8)),
            _ => {}
        }
        out
    }
}

fn question() -> Vec<u8> {
    let mut text = br#"{"q":"kownip","v":1,"n":"00112233445566778899aabbccddeeff"}"#.to_vec();
    text.resize(QUESTION_LEN, b' ');
    text
}

fn http(addr: &str) -> Http {
    Http {
        addr: addr.parse().expect("address"),
        https_only: None,
    }
}

fn discovery(on: bool) -> Discovery {
    // Port 0 of the web server: the system picks a free one.
    Discovery::new(ID.into(), "Home".into(), Settings { on, port: 0 })
}

/// Sends `packet` to `to` and returns the answer, if one comes.
async fn ask(to: SocketAddr, packet: &[u8]) -> Option<serde_json::Value> {
    let app = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    app.send_to(packet, to).await.expect("send");
    let mut buf = [0u8; 1024];
    let got = tokio::time::timeout(Duration::from_millis(1500), app.recv_from(&mut buf));
    let (len, from) = got.await.ok()?.expect("receive");
    assert_eq!(from, to);
    Some(serde_json::from_slice(&buf[..len]).expect("json"))
}

#[tokio::test]
async fn the_port_follows_the_setting_the_name_and_the_end() {
    let discovery = discovery(false);
    discovery.apply().await;
    assert_eq!(discovery.question_addr().await, None, "no web server yet");
    discovery.open(http("127.0.0.1:0")).await;
    assert_eq!(discovery.question_addr().await, None, "off");

    discovery.set_settings(|s| s.on = true);
    discovery.apply().await;
    let addr = discovery.question_addr().await.expect("open");
    assert!(addr.ip().is_loopback());
    let answer = ask(addr, &question()).await.expect("answer");
    assert_eq!(answer["id"], ID);
    assert_eq!(answer["name"], "Home");
    assert_eq!(answer["n"], "00112233445566778899aabbccddeeff");

    discovery.set_name("Cinema");
    discovery.apply().await;
    let addr = discovery.question_addr().await.expect("open");
    assert_eq!(
        ask(addr, &question()).await.expect("answer")["name"],
        "Cinema"
    );

    discovery.close().await;
    assert_eq!(discovery.question_addr().await, None);
    UdpSocket::bind(addr).await.expect("the port is free again");
    discovery.apply().await;
    assert_eq!(discovery.question_addr().await, None, "closed for good");
}

#[tokio::test]
async fn broken_packets_do_not_end_it() {
    let discovery = discovery(true);
    discovery.open(http("127.0.0.1:0")).await;
    let addr = discovery.question_addr().await.expect("open");
    let sender = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let mut random = Random::new(3);
    for _ in 0..5000 {
        let _ = sender.try_send_to(&random.broken(&question()), addr);
    }
    for _ in 0..3 {
        // The flood counts for this address: the limit is over soon.
        tokio::time::sleep(Duration::from_secs(1)).await;
        if ask(addr, &question()).await.is_some() {
            return;
        }
    }
    panic!("no answer after the flood");
}

#[tokio::test]
async fn a_port_in_use_stops_nothing() {
    let taken = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let port = taken.local_addr().expect("addr").port();
    let discovery = Discovery::new(ID.into(), String::new(), Settings { on: true, port });
    discovery.open(http("127.0.0.1:8080")).await;
    assert_eq!(discovery.question_addr().await, None);
    drop(taken);
    // Off and on again tries anew.
    discovery.set_settings(|s| s.on = false);
    discovery.apply().await;
    discovery.set_settings(|s| s.on = true);
    discovery.apply().await;
    assert_eq!(
        discovery.question_addr().await.map(|a| a.port()),
        Some(port)
    );
    discovery.close().await;
}

#[test]
fn the_plan_follows_the_web_server() {
    let plan = |http: Http, port: u16| {
        let discovery = Discovery::new(ID.into(), String::new(), Settings { on: true, port });
        discovery.state().http = Some(http);
        discovery.plan().expect("on")
    };
    let all = plan(http("0.0.0.0:23976"), 0);
    assert_eq!(all.question, "0.0.0.0:23976".parse().expect("address"));
    assert_eq!((all.identity.port, all.identity.https), (23976, false));
    assert!(all.mdns.is_some());
    let other = plan(http("0.0.0.0:8080"), 23976);
    assert_eq!((other.question.port(), other.identity.port), (23976, 8080));
    // The HTTP port sends its clients to HTTPS: the apps go there at once.
    let https = plan(
        Http {
            https_only: Some(8443),
            ..http("0.0.0.0:23976")
        },
        0,
    );
    assert_eq!(https.question.port(), 23976);
    assert_eq!((https.identity.port, https.identity.https), (8443, true));
    // A server for this computer only is not shown to the network.
    let near = plan(http("127.0.0.1:8080"), 0);
    assert!(near.mdns.is_none() && near.question.ip().is_loopback());
}

#[test]
fn a_server_on_one_address_also_listens_where_broadcasts_arrive() {
    let interface = |nets: &[&str]| interfaces::Interface {
        name: "eth0".into(),
        nets: nets.iter().map(|n| n.parse().expect("net")).collect(),
        v6: Vec::new(),
    };
    let house = [interface(&["10.0.0.2/8"]), interface(&["192.168.1.10/24"])];
    let ears = |on: &str| -> Vec<String> {
        ears(on.parse().expect("address"), &house)
            .into_iter()
            .map(|(ear, net)| format!("{ear} from {}", net.trunc()))
            .collect()
    };
    assert_eq!(
        ears("192.168.1.10:23976"),
        [
            "192.168.1.255:23976 from 192.168.1.0/24",
            "255.255.255.255:23976 from 192.168.1.0/24"
        ]
    );
    // A socket on all addresses gets them itself.
    for on in [
        "0.0.0.0:23976",
        "[::]:23976",
        "[fd00::7]:23976",
        "127.0.0.1:23976",
    ] {
        assert!(ears(on).is_empty(), "{on}");
    }
}

/// The clock stands still but for the waits, so this takes no time.
#[tokio::test(start_paused = true)]
async fn a_socket_that_only_fails_is_given_up() {
    let error = std::io::Error::other("broken");
    let mut faults = Faults::default();
    let start = tokio::time::Instant::now();
    let mut waits = 0;
    while faults.go_on("a test", &error).await {
        waits += 1;
        assert!(waits < 1000, "it never ends");
    }
    assert_eq!(waits, 99);
    let per_wait = start.elapsed() / waits;
    assert!(
        per_wait >= std::time::Duration::from_millis(100),
        "it spins"
    );
    // A packet in between shows that the socket still works.
    let mut faults = Faults::default();
    for _ in 0..1000 {
        assert!(faults.go_on("a test", &error).await);
        faults.clear();
    }
}
