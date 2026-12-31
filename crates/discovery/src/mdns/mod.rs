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

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::{Duration, Instant};

use socket2::{Domain, Protocol, Socket, Type};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::identity::Identity;
use crate::interfaces::{self, Interface, Notice};
use crate::limiter::Limiter;
use crate::{is_near, Faults};
use wire::Service;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const PORT: u16 = 5353;
/// How long an app may keep an answer.
const KEEP: Duration = Duration::from_secs(120);
/// How often the group gets an answer (RFC 6762, 6: once a second).
const PAUSE: Duration = Duration::from_secs(1);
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
    let mut links: Vec<(Interface, CancellationToken)> = Vec::new();
    let mut tasks = JoinSet::new();
    loop {
        let now = interfaces::private(place.loopback);
        links.retain(|(interface, link)| {
            let stays = now.contains(interface);
            if !stays {
                link.cancel();
            }
            stays
        });
        for interface in now {
            if links.iter().any(|(there, _)| *there == interface) {
                continue;
            }
            let addrs = place.addrs(&interface);
            if addrs.is_empty() {
                continue;
            }
            let link = stop.child_token();
            let service = Service::new(&identity, &addrs);
            tasks.spawn(answer_on(place, interface.clone(), service, link.clone()));
            links.push((interface, link));
        }
        let changed = async {
            match &notice {
                Some(notice) => {
                    if let Err(e) = notice.changed().await {
                        tracing::debug!("local discovery: no more notice of address changes: {e}");
                        std::future::pending::<()>().await;
                    }
                    tokio::time::sleep(SETTLE).await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = stop.cancelled() => break,
            () = changed => {}
        }
        while tasks.try_join_next().is_some() {}
    }
    // Each says goodbye.
    while tasks.join_next().await.is_some() {}
}

/// Answers the questions that arrive on `interface` until `stop`.
async fn answer_on(place: Place, interface: Interface, service: Service, stop: CancellationToken) {
    let own = interface.nets[0].addr();
    let socket = match listen(own, place.port) {
        Ok(socket) => socket,
        Err(e) => {
            tracing::warn!(
                interface = interface.name,
                "local discovery: cannot answer mDNS on {own}: {e}; apps do not find this server that way"
            );
            return;
        }
    };
    let group = SocketAddrV4::new(GROUP, place.port);
    let answer = service.answer(KEEP);
    let mut limiter = Limiter::new(Instant::now());
    let mut faults = Faults::default();
    let mut last: Option<Instant> = None;
    // The size of an Ethernet packet; a longer question is not for us.
    let mut buf = [0u8; 1500];
    loop {
        let received = tokio::select! {
            () = stop.cancelled() => break,
            received = socket.recv_from(&mut buf) => received,
        };
        let (len, from) = match received {
            Ok(received) => received,
            Err(e) => {
                if !faults.go_on("mDNS", &e).await {
                    break;
                }
                continue;
            }
        };
        faults.clear();
        // Answers of other devices, most of what is sent, end here.
        let Some(question) = service.question(&buf[..len], KEEP) else {
            continue;
        };
        // RFC 6762, 11: only a sender on this link.
        let SocketAddr::V4(from) = from else { continue };
        if !is_near((*from.ip()).into())
            || from.port() == 0
            || !interface.nets.iter().any(|net| net.contains(from.ip()))
        {
            continue;
        }
        let now = Instant::now();
        let sent = if from.port() == place.port {
            if last.is_some_and(|last| now - last < PAUSE) {
                continue;
            }
            last = Some(now);
            send(own, place.port, group, &answer)
        } else if limiter.take((*from.ip()).into(), now) {
            // A simple resolver that takes no part in mDNS (RFC 6762, 6.7).
            send(own, place.port, from, &service.simple_answer(&question))
        } else {
            continue;
        };
        if let Err(e) = sent {
            tracing::debug!(
                interface = interface.name,
                "local discovery: mDNS answer not sent: {e}"
            );
        }
    }
    if last.is_some_and(|last| last.elapsed() < KEEP) {
        let _ = send(own, place.port, group, &service.answer(Duration::ZERO));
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
fn listen(own: Ipv4Addr, port: u16) -> io::Result<tokio::net::UdpSocket> {
    let socket = shared_socket()?;
    // Linux gives a socket the groups that others on this computer joined too.
    #[cfg(target_os = "linux")]
    socket.set_multicast_all_v4(false)?;
    socket.bind(&SocketAddrV4::new(GROUP, port).into())?;
    socket.join_multicast_v4(&GROUP, &own)?;
    tokio::net::UdpSocket::from_std(socket.into())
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
