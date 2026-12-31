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
