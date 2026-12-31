//! The addresses at which other devices of the house reach this server.

use std::net::IpAddr;
use std::path::Path;

use crate::interfaces::{self, Interface};
use crate::Http;

/// The base addresses of `http` on this computer's private networks, such as
/// `http://192.168.1.10:23976`. None in a container: its interfaces are not
/// the ones that other devices reach, and it cannot see those.
pub(crate) fn local_urls(http: Http) -> Vec<String> {
    let kubernetes = std::env::var_os("KUBERNETES_SERVICE_HOST").is_some();
    seen_from(Path::new("/"), kubernetes, http, || {
        interfaces::private(false)
    })
}

fn seen_from(
    root: &Path,
    kubernetes: bool,
    http: Http,
    interfaces: impl FnOnce() -> Vec<Interface>,
) -> Vec<String> {
    if is_container(root, kubernetes) {
        return Vec::new();
    }
    urls(http, &interfaces())
}

fn urls(http: Http, interfaces: &[Interface]) -> Vec<String> {
    let listens = http.addr.ip().to_canonical();
    let (scheme, port) = match http.https_only {
        Some(port) => ("https", port),
        None => ("http", http.addr.port()),
    };
    let used = || interfaces.iter().filter(|i| !is_inside(&i.name));
    let v4 = used()
        .flat_map(|i| &i.nets)
        // A link-local address changes, and needs the same cable.
        .filter(|net| net.addr().is_private())
        .map(|net| IpAddr::V4(net.addr()));
    let v6 = used()
        .flat_map(|i| &i.v6)
        .filter(|_| http.addr.is_ipv6())
        .map(|ip| IpAddr::V6(*ip));
    v4.chain(v6)
        .filter(|ip| listens.is_unspecified() || listens == *ip)
        .map(|ip| match ip {
            IpAddr::V4(ip) => format!("{scheme}://{ip}:{port}"),
            IpAddr::V6(ip) => format!("{scheme}://[{ip}]:{port}"),
        })
        .collect()
}

/// Whether `name` is an interface that only containers, virtual machines or
/// the other end of a VPN reach.
fn is_inside(name: &str) -> bool {
    const PREFIXES: [&str; 18] = [
        "docker",
        "veth",
        "virbr",
        "vmnet",
        "vboxnet",
        "cni",
        "flannel",
        "cali",
        "podman",
        "lxcbr",
        "lxdbr",
        "incusbr",
        "bridge1",
        "tun",
        "utun",
        "tap",
        "wg",
        "tailscale",
    ];
    // Docker names a network's bridge `br-` and 12 hex characters.
    let docker_network = name
        .strip_prefix("br-")
        .is_some_and(|id| id.len() == 12 && id.bytes().all(|b| b.is_ascii_hexdigit()));
    docker_network || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// Docker and Podman leave a file; Kubernetes sets a variable. A system
/// container (LXC) has an address of its own in the house and is not meant.
fn is_container(root: &Path, kubernetes: bool) -> bool {
    kubernetes
        || [".dockerenv", "run/.containerenv"]
            .iter()
            .any(|file| root.join(file).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(name: &str, nets: &[&str], v6: &[&str]) -> Interface {
        Interface {
            name: name.to_string(),
            nets: nets.iter().map(|n| n.parse().expect("net")).collect(),
            v6: v6.iter().map(|ip| ip.parse().expect("ip")).collect(),
        }
    }

    fn house() -> Vec<Interface> {
        vec![
            interface("br-0123456789ab", &["172.18.0.1/16"], &[]),
            interface("br-lan", &["10.0.0.2/8"], &[]),
            interface("docker0", &["172.17.0.1/16"], &[]),
            interface("eth0", &["169.254.3.4/16", "192.168.1.10/24"], &["fd00::7"]),
            interface("wg0", &["10.8.0.1/24"], &[]),
        ]
    }

    fn http(addr: &str, https_only: Option<u16>) -> Http {
        Http {
            addr: addr.parse().expect("address"),
            https_only,
        }
    }

    #[test]
    fn only_addresses_that_the_house_reaches() {
        assert_eq!(
            urls(http("0.0.0.0:23976", None), &house()),
            ["http://10.0.0.2:23976", "http://192.168.1.10:23976"]
        );
        assert_eq!(
            urls(http("[::]:23976", Some(8443)), &house()),
            [
                "https://10.0.0.2:8443",
                "https://192.168.1.10:8443",
                "https://[fd00::7]:8443"
            ]
        );
    }

    #[test]
    fn a_server_on_one_address_names_only_that() {
        let on = |addr: &str| urls(http(addr, None), &house());
        assert_eq!(on("192.168.1.10:80"), ["http://192.168.1.10:80"]);
        assert!(on("127.0.0.1:80").is_empty());
        assert!(on("203.0.113.5:80").is_empty());
    }
    #[test]
    fn a_container_names_no_address() {
        let root = tempfile::tempdir().expect("folder");
        let seen = |kubernetes| {
            let http = http("0.0.0.0:80", None);
            seen_from(root.path(), kubernetes, http, house).len()
        };
        assert_eq!(seen(false), 2, "a computer or an LXC");
        assert_eq!(seen(true), 0);
        std::fs::create_dir(root.path().join("run")).expect("folder");
        for file in [".dockerenv", "run/.containerenv"] {
            let file = root.path().join(file);
            std::fs::write(&file, "").expect("file");
            assert_eq!(seen(false), 0, "{file:?}");
            std::fs::remove_file(&file).expect("remove");
        }
    }

    #[test]
    fn a_network_with_only_ipv6_counts() {
        let only_v6 = [interface("eth0", &[], &["fd00::7"])];
        assert_eq!(
            urls(http("[::]:80", None), &only_v6),
            ["http://[fd00::7]:80"]
        );
        assert!(urls(http("0.0.0.0:80", None), &only_v6).is_empty());
    }
}
