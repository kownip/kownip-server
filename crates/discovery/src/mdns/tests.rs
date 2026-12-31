//! The sockets, on the loopback interface only and on a port of their own:
//! nothing leaves this computer.

use super::*;

const ID: &str = "0123456789abcdef0123456789abcdef";

fn free_port() -> u16 {
    std::net::UdpSocket::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

fn question(kind: u8) -> Vec<u8> {
    let mut out = vec![0, 9, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    out.extend_from_slice(b"\x07_kownip\x04_tcp\x05local\x00\x00");
    out.extend_from_slice(&[kind, 0, 1]);
    out
}

/// Waits for a packet on `socket` that is an answer; asks again while the
/// server is not open yet.
async fn answer(socket: &tokio::net::UdpSocket, ask: impl Fn()) -> Option<(Vec<u8>, SocketAddr)> {
    let mut buf = [0u8; 1500];
    for _ in 0..20 {
        ask();
        let wait = tokio::time::sleep(Duration::from_millis(250));
        tokio::pin!(wait);
        loop {
            tokio::select! {
                () = &mut wait => break,
                got = socket.recv_from(&mut buf) => {
                    let (len, from) = got.expect("receive");
                    if buf[2] & 0x80 != 0 {
                        return Some((buf[..len].to_vec(), from));
                    }
                }
            }
        }
    }
    None
}

#[tokio::test]
async fn the_group_and_a_simple_resolver_get_answers_and_a_goodbye() {
    let port = free_port();
    let stop = CancellationToken::new();
    let identity = Identity::new(ID, "Living room", 23976, false);
    let server = tokio::spawn(serve(Place::loopback(port), identity, stop.clone()));
    let own = Ipv4Addr::LOCALHOST;
    let group = SocketAddrV4::new(GROUP, port);

    let app = listen(own, port).expect("app socket");
    let (packet, from) = answer(&app, || {
        send(own, port, group, &question(12)).expect("ask");
    })
    .await
    .expect("an answer to the group");
    assert_eq!(from, SocketAddr::from((own, port)));
    assert_eq!(packet[..4], [0, 0, 0x84, 0]);
    let holds = |text: &[u8]| packet.windows(text.len()).any(|w| w == text);
    assert!(holds(b"name=Living room"));
    assert!(holds(&[0, 4, 127, 0, 0, 1]), "its own address");

    // From another port: an answer to the sender alone, with its id.
    let simple = Socket::new(Domain::IPV4, Type::DGRAM, None).expect("socket");
    simple.set_multicast_if_v4(&own).expect("interface");
    simple
        .bind(&SocketAddrV4::new(own, 0).into())
        .expect("bind");
    simple.set_nonblocking(true).expect("nonblocking");
    let simple = tokio::net::UdpSocket::from_std(simple.into()).expect("tokio");
    let (packet, _) = answer(&simple, || {
        simple.try_send_to(&question(12), group.into()).ok();
    })
    .await
    .expect("an answer to the sender");
    assert_eq!(packet[..6], [0, 9, 0x84, 0, 0, 1]);

    stop.cancel();
    server.await.expect("the end");
    let (packet, _) = answer(&app, || {}).await.expect("a goodbye");
    let ptr = 12 + 20;
    assert_eq!(
        packet[ptr..ptr + 8],
        [0, 12, 0, 1, 0, 0, 0, 0],
        "no time left"
    );
}

#[tokio::test]
async fn the_system_may_have_the_port_too() {
    let port = free_port();
    let system = shared_socket().expect("socket");
    system
        .bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())
        .expect("bind");
    let own = Ipv4Addr::LOCALHOST;
    let ours = listen(own, port).expect("beside it");
    // What is sent to this computer alone stays the system's.
    let sender = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind");
    sender
        .send_to(b"for the system", (own, port))
        .expect("send");
    let system = tokio::net::UdpSocket::from_std(system.into()).expect("tokio");
    let mut buf = [0u8; 32];
    let got = tokio::time::timeout(Duration::from_secs(5), system.recv(&mut buf)).await;
    assert_eq!(got.expect("in time").expect("receive"), 14);
    assert!(ours.try_recv(&mut buf).is_err());
}

#[test]
fn a_place_names_the_addresses_the_web_server_answers_on() {
    let interface = Interface {
        name: "eth0".into(),
        nets: vec!["192.168.1.10/24".parse().expect("net")],
        v6: vec!["fd00::7".parse().expect("ip")],
    };
    let addrs = |http: &str| Place::network(http.parse().expect("ip")).addrs(&interface);
    let (v4, v6): (IpAddr, IpAddr) = (
        "192.168.1.10".parse().expect("ip"),
        "fd00::7".parse().expect("ip"),
    );
    assert_eq!(addrs("0.0.0.0"), [v4]);
    assert_eq!(addrs("::"), [v4, v6]);
    assert_eq!(addrs("192.168.1.10"), [v4]);
    assert_eq!(addrs("fd00::7"), [v6]);
    assert!(addrs("10.0.0.1").is_empty(), "another interface");
}

fn interface(name: &str, nets: &[&str], v6: &[&str]) -> Interface {
    Interface {
        name: name.into(),
        nets: nets.iter().map(|n| n.parse().expect("net")).collect(),
        v6: v6.iter().map(|ip| ip.parse().expect("ip")).collect(),
    }
}

#[test]
fn only_a_sender_on_the_link_gets_an_answer() {
    let start = Instant::now();
    let nets = ["192.168.1.10/24", "8.8.8.1/24"].map(|n| n.parse().expect("net"));
    let who = |from: &str| Gate::new(PORT, start).who(&nets, from.parse().expect("from"), start);
    assert_eq!(who("192.168.1.20:5353"), Some(To::Group));
    let simple = "192.168.1.20:4000";
    assert_eq!(who(simple), Some(To::Sender(simple.parse().expect("from"))));
    for from in [
        // Another private network, and an address that is not private.
        "192.168.2.20:5353",
        "10.0.0.5:4000",
        "8.8.8.8:5353",
        "8.8.8.8:4000",
        "192.168.1.20:0",
        "[fd00::7]:5353",
        "[::ffff:192.168.1.20]:5353",
    ] {
        assert_eq!(who(from), None, "{from}");
    }
}

#[test]
fn the_group_gets_one_answer_a_second_and_simple_resolvers_have_a_limit() {
    let start = Instant::now();
    let nets = ["192.168.1.10/16".parse().expect("net")];
    let mut gate = Gate::new(PORT, start);
    let mut who = |from: String, ms: u64| {
        let at = start + Duration::from_millis(ms);
        gate.who(&nets, from.parse().expect("from"), at)
    };
    let group: Vec<u64> = (0..3000)
        .step_by(100)
        .filter(|ms| who(format!("192.168.1.{}:5353", ms % 200), *ms).is_some())
        .collect();
    assert_eq!(group, [0, 1000, 2000]);
    // They do not wait for the group's pause.
    let one = (0..100).filter(|n| who(format!("192.168.1.20:{}", 4000 + n), 2000).is_some());
    assert_eq!(one.count(), 10);
    let all = (0..1000)
        .filter(|n| who(format!("192.168.{}.{}:4000", 2 + n / 250, n % 250), 5000).is_some());
    assert_eq!(all.count(), 100);
}

#[tokio::test]
async fn a_change_of_the_interfaces_is_followed() {
    let eth0 = || interface("eth0", &["192.168.1.10/24"], &[]);
    let mut links = Vec::new();
    let open = |links: &mut Vec<Link>, now: Vec<Interface>, change| {
        let new = update(links, now, change);
        let names: Vec<String> = new.iter().map(|i| i.name.clone()).collect();
        let mut receivers = Vec::new();
        for interface in new {
            let (sender, receiver) = watch::channel(interface);
            links.push(Link { interface: sender });
            receivers.push(receiver);
        }
        (names, receivers)
    };
    let (names, mut tasks) = open(&mut links, vec![eth0()], Change::V4);
    assert_eq!(names, ["eth0"]);
    let task = &mut tasks[0];

    // Another interface: the first keeps its task, but opens its socket again,
    // as it may have been away in between.
    let wlan0 = interface("wlan0", &["10.0.0.2/8"], &[]);
    let (names, _wlan0) = open(&mut links, vec![eth0(), wlan0], Change::V4);
    assert_eq!(names, ["wlan0"]);
    assert!(task.has_changed().expect("goes on"));
    task.borrow_and_update();

    // A router repeats its IPv6 networks all the time: nothing to do.
    let (names, _) = open(&mut links, vec![eth0()], Change::V6);
    assert!(names.is_empty() && !task.has_changed().expect("goes on"));
    assert_eq!(links.len(), 1, "wlan0 is gone");

    // A new IPv6 address: the task goes on with it.
    let more = interface("eth0", &["192.168.1.10/24"], &["fd00::7"]);
    open(&mut links, vec![more.clone()], Change::V6);
    assert!(task.has_changed().expect("goes on"));
    assert_eq!(*task.borrow_and_update(), more);

    // Another own address: the old task ends, a new one starts.
    let moved = interface("eth0", &["192.168.1.11/24"], &[]);
    let (names, _) = open(&mut links, vec![moved], Change::V4);
    assert_eq!(names, ["eth0"]);
    assert!(task.has_changed().is_err());
}

/// The whole path: an interface comes, and goes.
#[tokio::test]
async fn an_interface_that_comes_later_is_answered_on() {
    let port = free_port();
    let stop = CancellationToken::new();
    let there = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let notice = std::sync::Arc::new(tokio::sync::Notify::new());
    let server = tokio::spawn({
        let (stop, there, notice) = (stop.clone(), there.clone(), notice.clone());
        async move {
            let identity = Identity::new(ID, "Home", 23976, false);
            let interfaces = || match there.load(std::sync::atomic::Ordering::SeqCst) {
                true => interfaces::private(true),
                false => Vec::new(),
            };
            let notice = &notice;
            let changed = || async move {
                notice.notified().await;
                Change::V4
            };
            follow(Place::loopback(port), &identity, stop, interfaces, changed).await;
        }
    });
    let own = Ipv4Addr::LOCALHOST;
    let app = listen(own, port).expect("app socket");
    let ask = || send(own, port, SocketAddrV4::new(GROUP, port), &question(12)).expect("ask");

    let nothing = tokio::time::timeout(Duration::from_millis(400), answer(&app, ask)).await;
    assert!(nothing.is_err());
    there.store(true, std::sync::atomic::Ordering::SeqCst);
    notice.notify_one();
    assert!(answer(&app, ask).await.is_some());
    there.store(false, std::sync::atomic::Ordering::SeqCst);
    notice.notify_one();
    let (packet, _) = answer(&app, || {}).await.expect("a goodbye");
    assert_eq!(
        packet[12 + 20 + 4..12 + 20 + 8],
        [0, 0, 0, 0],
        "no time left"
    );
    stop.cancel();
    server.await.expect("the end");
}

/// An interface that was made again has the same address, but its old socket
/// is in no group any more.
#[tokio::test]
async fn a_deaf_socket_is_replaced_after_a_change() {
    let port = free_port();
    let own = Ipv4Addr::LOCALHOST;
    let (link, receiver) = watch::channel(interface("lo", &["127.0.0.1/8"], &[]));
    let opened = std::sync::atomic::AtomicUsize::new(0);
    let open = |own, port| match opened.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
        0 => {
            let socket = shared_socket()?;
            #[cfg(target_os = "linux")]
            socket.set_multicast_all_v4(false)?;
            socket.bind(&SocketAddrV4::new(GROUP, port).into())?;
            UdpSocket::from_std(socket.into())
        }
        _ => listen(own, port),
    };
    let identity = Identity::new(ID, "Home", 23976, false);
    let server = answer_on(Place::loopback(port), identity, receiver, open);
    let app = listen(own, port).expect("app socket");
    let asked = async {
        let ask = || send(own, port, SocketAddrV4::new(GROUP, port), &question(12)).expect("ask");
        let deaf = tokio::time::timeout(Duration::from_millis(600), answer(&app, ask)).await;
        assert!(deaf.is_err(), "the test's socket hears nothing");
        link.send_modify(|_| {});
        assert!(answer(&app, ask).await.is_some());
    };
    tokio::select! {
        () = server => panic!("ended"),
        () = asked => {}
    }
}
