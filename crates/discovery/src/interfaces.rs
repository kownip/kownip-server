//! This computer's network interfaces, and the system's notice when their
//! addresses change.

use std::io;
use std::net::Ipv4Addr;

use ipnet::Ipv4Net;

/// One interface with an address on a private network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Interface {
    pub(crate) name: String,
    /// Its IPv4 addresses with their networks, in order.
    pub(crate) nets: Vec<Ipv4Net>,
    /// Its unique-local IPv6 addresses, in order.
    pub(crate) v6: Vec<std::net::Ipv6Addr>,
}

/// The interfaces on a private network, by name. With `loopback`, only the
/// loopback interface.
pub(crate) fn private(loopback: bool) -> Vec<Interface> {
    let networks = match sysinfo::Networks::new_with_refreshed_list() {
        Ok(networks) => networks,
        Err(e) => {
            tracing::warn!("local discovery: cannot list the network interfaces: {e}");
            return Vec::new();
        }
    };
    let mut found: Vec<Interface> = networks
        .iter()
        .filter_map(|(name, data)| {
            let addrs = data.ip_networks().iter();
            of(
                &name.to_string_lossy(),
                addrs.map(|net| (net.addr, net.prefix)),
                loopback,
            )
        })
        .collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn of(
    name: &str,
    addrs: impl Iterator<Item = (std::net::IpAddr, u8)>,
    loopback: bool,
) -> Option<Interface> {
    let (mut nets, mut v6) = (Vec::new(), Vec::new());
    for (addr, prefix) in addrs {
        match addr {
            std::net::IpAddr::V4(ip) if wanted(ip, loopback) => {
                nets.extend(Ipv4Net::new(ip, prefix));
            }
            std::net::IpAddr::V6(ip) if ip.is_unique_local() && !loopback => v6.push(ip),
            _ => {}
        }
    }
    nets.sort();
    v6.sort();
    (!nets.is_empty() || !v6.is_empty()).then(|| Interface {
        name: name.to_string(),
        nets,
        v6,
    })
}

fn wanted(ip: Ipv4Addr, loopback: bool) -> bool {
    if loopback {
        ip.is_loopback()
    } else {
        ip.is_private() || ip.is_link_local()
    }
}

/// Which addresses changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    V4,
    V6,
}

/// Wakes when an address of this computer comes or goes. The kernel says so
/// (netlink on Linux, a routing socket on macOS); nothing is polled.
///
/// tokio reads the kernel's messages from the sockets as it reads datagrams.
pub(crate) struct Notice {
    v4: tokio::net::UdpSocket,
    v6: tokio::net::UdpSocket,
}

impl Notice {
    /// Fails where the system has no such notice.
    pub(crate) fn open() -> io::Result<Notice> {
        let open = |change| {
            let socket = open_socket(change)?;
            socket.set_nonblocking(true)?;
            tokio::net::UdpSocket::from_std(socket.into())
        };
        Ok(Notice {
            v4: open(Change::V4)?,
            v6: open(Change::V6)?,
        })
    }

    /// Returns after the next change.
    pub(crate) async fn changed(&self) -> io::Result<Change> {
        tokio::select! {
            changed = next_change(&self.v4) => changed.map(|()| Change::V4),
            changed = next_change(&self.v6) => changed.map(|()| Change::V6),
        }
    }
}

async fn next_change(socket: &tokio::net::UdpSocket) -> io::Result<()> {
    let mut buf = [0u8; 2048];
    loop {
        match socket.recv(&mut buf).await {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(len) if is_address_change(&buf[..len]) => return Ok(()),
            Ok(_) => {}
            // The kernel dropped messages: one of them may be a change.
            Err(e) if e.raw_os_error() == Some(NO_BUFFER) => return Ok(()),
            Err(e) => return Err(e),
        }
    }
}

#[cfg(target_os = "linux")]
const NO_BUFFER: i32 = 105;
#[cfg(not(target_os = "linux"))]
const NO_BUFFER: i32 = 55;

#[cfg(target_os = "linux")]
fn open_socket(change: Change) -> io::Result<socket2::Socket> {
    use rustix::net::netlink::SocketAddrNetlink;
    // AF_NETLINK, NETLINK_ROUTE, and its group of address changes only.
    const FAMILY: i32 = 16;
    let group = match change {
        Change::V4 => 0x10,
        Change::V6 => 0x100,
    };
    let socket = socket2::Socket::new(socket2::Domain::from(FAMILY), socket2::Type::DGRAM, None)?;
    rustix::net::bind(&socket, &SocketAddrNetlink::new(0, group))?;
    Ok(socket)
}

/// The group holds nothing else.
#[cfg(target_os = "linux")]
fn is_address_change(_message: &[u8]) -> bool {
    true
}

#[cfg(target_os = "macos")]
fn open_socket(change: Change) -> io::Result<socket2::Socket> {
    // PF_ROUTE, for the messages of AF_INET or AF_INET6 only.
    const FAMILY: i32 = 17;
    let about = match change {
        Change::V4 => 2,
        Change::V6 => 30,
    };
    socket2::Socket::new(
        socket2::Domain::from(FAMILY),
        socket2::Type::from(3),
        Some(socket2::Protocol::from(about)),
    )
}

/// `RTM_NEWADDR` or `RTM_DELADDR`; the socket tells about routes too.
#[cfg(target_os = "macos")]
fn is_address_change(message: &[u8]) -> bool {
    matches!(message.get(3), Some(0x0c | 0x0d))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_socket(_change: Change) -> io::Result<socket2::Socket> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn is_address_change(_message: &[u8]) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addrs(list: &[&str]) -> Vec<(std::net::IpAddr, u8)> {
        list.iter()
            .map(|text| {
                let net: ipnet::IpNet = text.parse().expect("net");
                (net.addr(), net.prefix_len())
            })
            .collect()
    }

    #[test]
    fn only_private_addresses_of_an_interface_count() {
        let list = addrs(&[
            "203.0.113.5/24",
            "192.168.1.10/24",
            "10.0.0.2/8",
            "fe80::1/64",
            "fd00::7/64",
            "2001:db8::1/64",
        ]);
        let found = of("eth0", list.into_iter(), false).expect("private");
        assert_eq!(found.nets.len(), 2);
        assert_eq!(found.nets[0].to_string(), "10.0.0.2/8");
        assert_eq!(
            found.v6,
            ["fd00::7".parse::<std::net::Ipv6Addr>().expect("ip")]
        );
        assert!(of("eth1", addrs(&["203.0.113.5/24"]).into_iter(), false).is_none());
        assert!(of("eth1", addrs(&["100.64.0.5/10"]).into_iter(), false).is_none());
        let only_v6 = of(
            "eth1",
            addrs(&["203.0.113.5/24", "fd00::7/64"]).into_iter(),
            false,
        );
        assert_eq!(only_v6.map(|i| (i.nets.len(), i.v6.len())), Some((0, 1)));
        assert!(of("eth1", addrs(&["fd00::7/64"]).into_iter(), true).is_none());
        assert!(of("lo", addrs(&["127.0.0.1/8"]).into_iter(), false).is_none());
        assert!(of("lo", addrs(&["127.0.0.1/8"]).into_iter(), true).is_some());
    }

    #[test]
    fn this_computer_has_a_loopback_interface() {
        let found = private(true);
        assert!(
            found
                .iter()
                .any(|i| i.nets.iter().any(|n| n.addr() == Ipv4Addr::LOCALHOST)),
            "{found:?}"
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn the_notice_opens_and_sleeps() {
        let notice = Notice::open().expect("open");
        let woke =
            tokio::time::timeout(std::time::Duration::from_millis(50), notice.changed()).await;
        assert!(woke.is_err() || woke.is_ok_and(|r| r.is_ok()));
    }
}
