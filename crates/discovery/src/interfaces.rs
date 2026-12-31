//! This computer's network interfaces, and the system's notice when their
//! addresses change.

use std::io;
use std::net::Ipv4Addr;

use ipnet::Ipv4Net;

/// One interface with an IPv4 address that may answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Interface {
    pub(crate) name: String,
    /// Its IPv4 addresses with their networks, in order; never empty.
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
            std::net::IpAddr::V6(ip) if ip.is_unique_local() => v6.push(ip),
            _ => {}
        }
    }
    nets.sort();
    v6.sort();
    (!nets.is_empty()).then(|| Interface {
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

/// Wakes when an IPv4 address of this computer comes or goes. The kernel says
/// so (netlink on Linux, a routing socket on macOS); nothing is polled.
///
/// tokio reads the kernel's messages from the socket as it reads datagrams.
pub(crate) struct Notice(tokio::net::UdpSocket);

impl Notice {
    /// Fails where the system has no such notice.
    pub(crate) fn open() -> io::Result<Notice> {
        let socket = open_socket()?;
        socket.set_nonblocking(true)?;
        Ok(Notice(tokio::net::UdpSocket::from_std(socket.into())?))
    }

    /// Returns after the next change.
    pub(crate) async fn changed(&self) -> io::Result<()> {
        let mut buf = [0u8; 2048];
        loop {
            match self.0.recv(&mut buf).await {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(len) if is_address_change(&buf[..len]) => return Ok(()),
                Ok(_) => {}
                // The kernel dropped messages: one of them may be a change.
                Err(e) if e.raw_os_error() == Some(NO_BUFFER) => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(target_os = "linux")]
const NO_BUFFER: i32 = 105;
#[cfg(not(target_os = "linux"))]
const NO_BUFFER: i32 = 55;

#[cfg(target_os = "linux")]
fn open_socket() -> io::Result<socket2::Socket> {
    use rustix::net::netlink::SocketAddrNetlink;
    // AF_NETLINK, NETLINK_ROUTE, and its group of IPv4 address changes only.
    const FAMILY: i32 = 16;
    const IPV4_ADDRESSES: u32 = 0x10;
    let socket = socket2::Socket::new(socket2::Domain::from(FAMILY), socket2::Type::DGRAM, None)?;
    rustix::net::bind(&socket, &SocketAddrNetlink::new(0, IPV4_ADDRESSES))?;
    Ok(socket)
}

/// The group holds nothing else.
#[cfg(target_os = "linux")]
fn is_address_change(_message: &[u8]) -> bool {
    true
}

#[cfg(target_os = "macos")]
fn open_socket() -> io::Result<socket2::Socket> {
    // PF_ROUTE, for AF_INET messages only.
    const FAMILY: i32 = 17;
    const IPV4: i32 = 2;
    socket2::Socket::new(
        socket2::Domain::from(FAMILY),
        socket2::Type::from(3),
        Some(socket2::Protocol::from(IPV4)),
    )
}

/// `RTM_NEWADDR` or `RTM_DELADDR`; the socket tells about routes too.
#[cfg(target_os = "macos")]
fn is_address_change(message: &[u8]) -> bool {
    matches!(message.get(3), Some(0x0c | 0x0d))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn open_socket() -> io::Result<socket2::Socket> {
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
