//! Lets the kownip apps find this server on the local network
//! (`KOWNIP_LOCAL_DISCOVERY`).
//!
//! The server only listens. It announces nothing by itself and has no timer
//! or loop that polls: its sockets sleep in the kernel until a packet comes,
//! and searching is the app's work. There are two ways to ask:
//!
//! - [`question`]: a small UDP question, on the number of the HTTP port. It
//!   also reaches a server in a Docker bridge network whose UDP port is published.
//! - [`mdns`]: an mDNS question for `_kownip._tcp` (Bonjour).
//!
//! An answer names the server (id, name, port) and nothing else, and only a
//! sender on a private network gets one. It is a hint: the app then asks
//! `GET /api/v1/server` at the address the answer came from.
//!
//! The mDNS part is our own code. The crates for it are full stacks: `mdns-sd`
//! keeps a cache of every device's records with refresh timers, runs a thread
//! of its own and looks at the interfaces every 5 seconds, or never.
#![deny(unsafe_code)]

mod identity;
mod interfaces;
mod limiter;
mod mdns;
mod question;
mod reach;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use ipnet::Ipv4Net;
use tokio::net::UdpSocket;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

pub use identity::Identity;
pub use question::QUESTION_LEN;

/// The settings in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// Whether questions are answered.
    pub on: bool,
    /// The UDP port of the questions; 0 for the number of the HTTP port.
    pub port: u16,
}

/// Where the web server listens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Http {
    /// The address of the HTTP port.
    pub addr: SocketAddr,
    /// The HTTPS port, when the HTTP port sends its clients there.
    pub https_only: Option<u16>,
}

/// What the running sockets were opened for. The same plan needs no restart.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Plan {
    question: SocketAddr,
    identity: Identity,
    mdns: Option<mdns::Place>,
}

/// The sockets of a plan. Dropping it ends the tasks.
struct Running {
    plan: Plan,
    /// The address of the question port, when it could be opened.
    question: Option<SocketAddr>,
    stop: CancellationToken,
    tasks: JoinSet<()>,
}

struct State {
    settings: Settings,
    name: String,
    http: Option<Http>,
    closed: bool,
}

/// Answers the apps that search. Nothing is open before [`Discovery::open`].
pub struct Discovery {
    id: String,
    state: Mutex<State>,
    /// Held while the sockets change, so changes apply one at a time.
    running: tokio::sync::Mutex<Option<Running>>,
    /// Tests only: mDNS on the loopback interface, on this port.
    loopback_mdns: Option<u16>,
}

impl Discovery {
    /// The server `id`, named `name`.
    pub fn new(id: String, name: String, settings: Settings) -> Discovery {
        Discovery {
            id,
            state: Mutex::new(State {
                settings,
                name,
                http: None,
                closed: false,
            }),
            running: tokio::sync::Mutex::new(None),
            loopback_mdns: None,
        }
    }

    /// Answers mDNS questions on the loopback interface only, on `port`.
    #[cfg(feature = "testing")]
    pub fn with_loopback_mdns(mut self, port: u16) -> Discovery {
        self.loopback_mdns = Some(port);
        self
    }

    /// The web server listens on `http`: opens the sockets if the setting is on.
    pub async fn open(&self, http: Http) {
        self.state().http = Some(http);
        self.apply().await;
    }

    /// Changes the settings; [`Discovery::apply`] makes them take effect.
    pub fn set_settings(&self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.state().settings);
    }

    /// Changes the name; [`Discovery::apply`] makes it take effect.
    pub fn set_name(&self, name: &str) {
        self.state().name = name.to_string();
    }

    /// Makes the sockets match the settings, the name and the ports. A socket
    /// that cannot be opened is one warning in the log and stops nothing.
    pub async fn apply(&self) {
        let mut running = self.running.lock().await;
        let want = self.plan();
        if running.as_ref().map(|r| &r.plan) == want.as_ref() {
            return;
        }
        if let Some(old) = running.take() {
            old.stop().await;
        }
        if let Some(plan) = want {
            *running = Some(Running::start(plan).await);
        }
    }

    /// Closes the sockets for good.
    pub async fn close(&self) {
        self.state().closed = true;
        self.apply().await;
    }

    /// The address questions are answered on; `None` while they are not.
    pub async fn question_addr(&self) -> Option<SocketAddr> {
        self.running.lock().await.as_ref().and_then(|r| r.question)
    }

    /// The addresses at which other devices of the house reach the web server,
    /// also while the search is off. None before [`Discovery::open`], and none
    /// in a container.
    pub fn local_urls(&self) -> Vec<String> {
        let http = self.state().http;
        http.map(reach::local_urls).unwrap_or_default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn plan(&self) -> Option<Plan> {
        let state = self.state();
        let http = state.http?;
        if state.closed || !state.settings.on {
            return None;
        }
        let port = match state.settings.port {
            0 => http.addr.port(),
            port => port,
        };
        let ip = http.addr.ip().to_canonical();
        let mdns = match self.loopback_mdns {
            Some(port) => Some(mdns::Place::loopback(port)),
            // Nobody else reaches a server that listens on this computer only.
            None if ip.is_loopback() => None,
            None => Some(mdns::Place::network(http.addr.ip())),
        };
        Some(Plan {
            question: SocketAddr::new(http.addr.ip(), port),
            identity: Identity::new(
                &self.id,
                &state.name,
                http.https_only.unwrap_or(http.addr.port()),
                http.https_only.is_some(),
            ),
            mdns,
        })
    }
}

impl Running {
    async fn start(plan: Plan) -> Running {
        let stop = CancellationToken::new();
        let mut tasks = JoinSet::new();
        let question = match UdpSocket::bind(plan.question).await {
            Ok(socket) => {
                let addr = socket.local_addr().ok();
                tracing::info!(
                    "local discovery: answers searching apps on UDP {}",
                    plan.question
                );
                let desk = Arc::new(question::Desk::new(socket, &plan.identity));
                let ears =
                    addr.map_or_else(Vec::new, |addr| ears(addr, &interfaces::private(false)));
                for (ear, net) in ears {
                    match UdpSocket::bind(ear).await {
                        Ok(ear) => {
                            let (desk, stop) = (Arc::clone(&desk), stop.clone());
                            tasks.spawn(
                                async move { desk.serve_broadcasts(&ear, net, &stop).await },
                            );
                        }
                        // Not every system can do it (macOS).
                        Err(e) => {
                            tracing::debug!("local discovery: cannot listen on UDP {ear}: {e}")
                        }
                    }
                }
                let stop = stop.clone();
                tasks.spawn(async move { desk.serve(&stop).await });
                addr
            }
            Err(e) => {
                tracing::warn!(
                    "local discovery: cannot listen on UDP {}: {e}; apps do not find this server that way",
                    plan.question
                );
                None
            }
        };
        if let Some(place) = plan.mdns {
            tasks.spawn(mdns::serve(place, plan.identity.clone(), stop.clone()));
        }
        Running {
            plan,
            question,
            stop,
            tasks,
        }
    }

    async fn stop(mut self) {
        self.stop.cancel();
        while let Some(ended) = self.tasks.join_next().await {
            if let Err(e) = ended {
                tracing::warn!("local discovery: a task failed: {e}");
            }
        }
    }
}

/// Where a server on the one address `on` hears what apps send to everybody,
/// and the network whose senders may ask there: a socket on one address does
/// not get broadcasts.
fn ears(on: SocketAddr, interfaces: &[interfaces::Interface]) -> Vec<(SocketAddr, Ipv4Net)> {
    let nets = interfaces.iter().flat_map(|i| &i.nets);
    let Some(net) = nets.into_iter().find(|net| on.ip() == net.addr()) else {
        return Vec::new();
    };
    [net.broadcast(), Ipv4Addr::BROADCAST]
        .map(|all| (SocketAddr::from((all, on.port())), *net))
        .to_vec()
}

/// Whether a packet from `ip` may be answered: this computer, or a private,
/// link-local or unique-local address. Everything not listed here is refused,
/// so an address that only carries a private one (NAT64, 6to4) is too.
pub fn is_near(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// What a receive loop does about a failed `recv`: an error that is one
/// packet's doing passes; one that stays ends the loop, so it never spins.
#[derive(Default)]
struct Faults(u32);

impl Faults {
    const MOST: u32 = 100;

    /// Counts a failure. `false` when the loop must end.
    async fn go_on(&mut self, what: &str, error: &std::io::Error) -> bool {
        self.0 += 1;
        if self.0 >= Faults::MOST {
            tracing::warn!("local discovery: {what} stopped: {error}");
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        true
    }

    fn clear(&mut self) {
        self.0 = 0;
    }
}

#[cfg(test)]
mod tests;
