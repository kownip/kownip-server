//! Answers mDNS questions (RFC 6762) for `_kownip._tcp` (RFC 6763), over IPv4,
//! on each interface with a private address.
//!
//! It answers and nothing else: no announcement at the start and none at
//! intervals. The instance and host names hold the server id, so no other
//! device has them and no probing is needed. When it closes, it takes back an
//! answer that apps may still hold (RFC 6762, 10.1).
//!
//! The port is shared with the system's own mDNS service (Avahi,
//! mDNSResponder). The socket is bound to the group's address, so it never
//! takes a packet that was sent to this computer alone.

mod wire;

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use ipnet::Ipv4Net;
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::UdpSocket;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::identity::Identity;
use crate::interfaces::{self, Change, Interface, Notice};
use crate::limiter::Limiter;
use crate::{is_near, Faults};
use wire::Service;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
/// How long an app may keep an answer.
const KEEP: Duration = Duration::from_secs(120);
/// How often the group gets an answer (RFC 6762, 6: once a second).
const PAUSE: Duration = Duration::from_secs(1);
/// Answers for all simple resolvers together in any second: such an answer is
/// longer than its question.
const SIMPLE_TOGETHER: u32 = 200;
/// How long the addresses may settle after a change: one change is several
/// messages.
const SETTLE: Duration = Duration::from_secs(1);

/// Where questions are answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    port: u16,
    /// Only the loopback interface (tests).
    loopback: bool,
    /// The one address the web server listens on; `None` for all.
    only: Option<IpAddr>,
    /// Whether it listens on IPv6 addresses.
    v6: bool,
}

impl Place {
    /// The private networks a web server on `http` is reached on.
    pub(crate) fn network(http: IpAddr) -> Place {
        let ip = http.to_canonical();
        Place {
            port: PORT,
            loopback: false,
            only: (!ip.is_unspecified()).then_some(ip),
            v6: http.is_ipv6(),
        }
    }

    pub(crate) fn loopback(port: u16) -> Place {
        Place {
            port,
            loopback: true,
            only: None,
            v6: false,
        }
    }

    /// The addresses of `interface` that the web server answers on.
    fn addrs(self, interface: &Interface) -> Vec<IpAddr> {
        let v4 = interface.nets.iter().map(|net| IpAddr::V4(net.addr()));
        let v6 = interface.v6.iter().map(|ip| IpAddr::V6(*ip));
        v4.chain(v6.filter(|_| self.v6))
            .filter(|ip| self.only.is_none_or(|only| only == *ip))
            .collect()
    }
}

/// Answers on every interface until `stop`, and follows changes of the
/// interfaces when the system tells about them.
pub(crate) async fn serve(place: Place, identity: Identity, stop: CancellationToken) {
    // Opened first, so no change is missed.
    let notice = Notice::open()
        .inspect_err(|e| {
            tracing::debug!("local discovery: no notice of address changes ({e}); a new network counts after a restart");
        })
        .ok();
    let notice = notice.as_ref();
    let changed = || async move {
        let Some(notice) = notice else {
            return std::future::pending().await;
        };
        match notice.changed().await {
            Ok(change) => {
                tokio::time::sleep(SETTLE).await;
                change
            }
            Err(e) => {
                tracing::debug!("local discovery: no more notice of address changes: {e}");
                std::future::pending().await
            }
        }
    };
    let interfaces = || interfaces::private(place.loopback);
    follow(place, &identity, stop, interfaces, changed).await;
}

/// One interface with its task. Dropping it ends the task.
struct Link {
    interface: watch::Sender<Interface>,
}

/// Answers on `interfaces`, and looks at them again after each `changed`.
async fn follow<F: Future<Output = Change>>(
    place: Place,
    identity: &Identity,
    stop: CancellationToken,
    interfaces: impl Fn() -> Vec<Interface>,
    changed: impl Fn() -> F,
) {
    let mut links: Vec<Link> = Vec::new();
    let mut tasks = JoinSet::new();
    let mut change = Change::V4;
    loop {
        let mut now = interfaces();
        now.retain(|interface| !interface.nets.is_empty() && !place.addrs(interface).is_empty());
        for interface in update(&mut links, now, change) {
            let (sender, receiver) = watch::channel(interface);
            tasks.spawn(answer_on(place, identity.clone(), receiver, listen));
            links.push(Link { interface: sender });
        }
        tokio::select! {
            () = stop.cancelled() => break,
            what = changed() => change = what,
        }
        while tasks.try_join_next().is_some() {}
    }
    drop(links);
    // Each says goodbye.
    while tasks.join_next().await.is_some() {}
}

/// Ends the links whose interface or address is gone, tells the others what is
/// `now`, and returns the interfaces that have no link yet.
fn update(links: &mut Vec<Link>, now: Vec<Interface>, change: Change) -> Vec<Interface> {
    let same = |a: &Interface, b: &Interface| a.name == b.name && own(a) == own(b);
    links.retain(|link| now.iter().any(|i| same(i, &link.interface.borrow())));
    let mut new = Vec::new();
    for interface in now {
        let link = links
            .iter()
            .find(|link| same(&interface, &link.interface.borrow()));
        match link {
            // An address that went and came back within a moment looks the
            // same, but the system forgot that the socket is in the group.
            Some(link) => {
                link.interface.send_if_modified(|there| {
                    let differs = change == Change::V4 || *there != interface;
                    *there = interface;
                    differs
                });
            }
            None => new.push(interface),
        }
    }
    new
}

/// The address that the interface's packets come from.
fn own(interface: &Interface) -> Option<Ipv4Addr> {
    interface.nets.first().map(|net| net.addr())
}

/// Who gets an answer.
#[derive(Debug, PartialEq, Eq)]
enum To {
    /// Everybody on the link: an mDNS device asked.
    Group,
    /// The sender alone: a simple resolver that takes no part in mDNS
    /// (RFC 6762, 6.7).
    Sender(SocketAddrV4),
}

/// Decides who gets an answer on one interface.
struct Gate {
    /// The mDNS port: who asks from another one is a simple resolver.
    port: u16,
    limiter: Limiter,
    /// When the group had its last answer.
    last: Option<Instant>,
}

impl Gate {
    fn new(port: u16, now: Instant) -> Gate {
        Gate {
            port,
            limiter: Limiter::new(SIMPLE_TOGETHER, now),
            last: None,
        }
    }

    /// Whom to answer when `from` asked on the link of `nets`; `None` for
    /// nobody.
    fn who(&mut self, nets: &[Ipv4Net], from: SocketAddr, now: Instant) -> Option<To> {
        // RFC 6762, 11: only a sender on this link.
        let SocketAddr::V4(from) = from else {
            return None;
        };
        let ip = *from.ip();
        if !is_near(ip.into()) || from.port() == 0 || !nets.iter().any(|net| net.contains(&ip)) {
            return None;
        }
        if from.port() != self.port {
            return self
                .limiter
                .take(ip.into(), now)
                .then_some(To::Sender(from));
        }
        if self.last.is_some_and(|last| now - last < PAUSE) {
            return None;
        }
        self.last = Some(now);
        Some(To::Group)
    }
}

/// Answers the questions that arrive on `interface` until its sender is gone.
/// Each change opens the socket again.
async fn answer_on(
    place: Place,
    identity: Identity,
    mut interface: watch::Receiver<Interface>,
    listen: impl Fn(Ipv4Addr, u16) -> io::Result<UdpSocket>,
) {
    let mut gate = Gate::new(place.port, Instant::now());
    loop {
        let now = interface.borrow_and_update().clone();
        let Some(own) = own(&now) else { return };
        let service = Service::new(&identity, &place.addrs(&now));
        let more = tokio::select! {
            more = interface.changed() => more.is_ok(),
            () = answer_questions(own, &now.nets, &service, &mut gate, &listen) => {
                interface.changed().await.is_ok()
            }
        };
        if !more {
            if gate.last.is_some_and(|last| last.elapsed() < KEEP) {
                let group = SocketAddrV4::new(GROUP, place.port);
                let _ = send(own, place.port, group, &service.answer(Duration::ZERO));
            }
            return;
        }
    }
}

/// Answers on one socket. Returns only when that is not possible (any more).
async fn answer_questions(
    own: Ipv4Addr,
    nets: &[Ipv4Net],
    service: &Service,
    gate: &mut Gate,
    listen: &impl Fn(Ipv4Addr, u16) -> io::Result<UdpSocket>,
) {
    let port = gate.port;
    let socket = match listen(own, port) {
        Ok(socket) => socket,
        Err(e) => {
            tracing::warn!("local discovery: cannot answer mDNS on {own}: {e}; apps do not find this server that way");
            return;
        }
    };
    let answer = service.answer(KEEP);
    let mut faults = Faults::default();
    // The size of an Ethernet packet; a longer question is not for us.
    let mut buf = [0u8; 1500];
    loop {
        let (len, from) = match socket.recv_from(&mut buf).await {
            Ok(received) => received,
            Err(e) => {
                if !faults.go_on("mDNS", &e).await {
                    return;
                }
                continue;
            }
        };
        faults.clear();
        // Answers of other devices, most of what is sent, end here.
        let Some(question) = service.question(&buf[..len], KEEP) else {
            continue;
        };
        let sent = match gate.who(nets, from, Instant::now()) {
            Some(To::Group) => send(own, port, SocketAddrV4::new(GROUP, port), &answer),
            Some(To::Sender(from)) => send(own, port, from, &service.simple_answer(&question)),
            None => continue,
        };
        if let Err(e) = sent {
            tracing::debug!("local discovery: mDNS answer on {own} not sent: {e}");
        }
    }
}

fn shared_socket() -> io::Result<Socket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // The system's mDNS service has the port too.
    socket.set_reuse_address(true)?;
    #[cfg(not(target_os = "linux"))]
    socket.set_reuse_port(true)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// A socket that gets what is sent to the group on the interface of `own`.
fn listen(own: Ipv4Addr, port: u16) -> io::Result<UdpSocket> {
    let socket = shared_socket()?;
    // Linux gives a socket the groups that others on this computer joined too.
    #[cfg(target_os = "linux")]
    socket.set_multicast_all_v4(false)?;
    socket.bind(&SocketAddrV4::new(GROUP, port).into())?;
    socket.join_multicast_v4(&GROUP, &own)?;
    UdpSocket::from_std(socket.into())
}

/// Sends `packet` from the mDNS port of `own`. The socket lives for this one
/// packet and is connected, so it takes nothing that is meant for the system's
/// mDNS service.
fn send(own: Ipv4Addr, port: u16, to: SocketAddrV4, packet: &[u8]) -> io::Result<()> {
    let socket = shared_socket()?;
    socket.set_multicast_if_v4(&own)?;
    socket.set_multicast_ttl_v4(255)?;
    socket.bind(&SocketAddrV4::new(own, port).into())?;
    socket.connect(&to.into())?;
    socket.send(packet).map(|_| ())
}

#[cfg(test)]
mod tests;
