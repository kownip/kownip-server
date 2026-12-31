//! The UDP question of the apps.
//!
//! Question: `{"q":"kownip","v":1,"n":"<32 hex characters>"}`, filled with
//! spaces to [`QUESTION_LEN`] bytes. Answer:
//! `{"a":"kownip","v":1,"n":"<same>","id":"…","name":"…","port":23976,"https":false}`.
//!
//! The answer is never longer than the question, so a sender with a false
//! address gains nothing from it, and an answer is not a question, so two
//! servers never talk to each other.

use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::Instant;

use ipnet::Ipv4Net;
use serde::Deserialize;
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

use crate::identity::Identity;
use crate::limiter::Limiter;
use crate::{is_near, Faults};

/// The length of a question. Nothing longer is read.
pub const QUESTION_LEN: usize = 512;

const NONCE_LEN: usize = 32;

/// Answers for all senders together in any second. An answer is never longer
/// than its question, so the limit is only for this computer's own sake: high
/// enough that a flood with false senders does not drown the real ones.
const TOGETHER: u32 = 10_000;

#[derive(Deserialize)]
struct Question<'a> {
    q: &'a str,
    v: u32,
    n: &'a str,
}

/// The nonce of the question in `packet`; `None` for anything else.
fn nonce(packet: &[u8]) -> Option<&str> {
    // Most foreign packets end here.
    if packet.first() != Some(&b'{') || packet.len() > QUESTION_LEN {
        return None;
    }
    let question: Question = serde_json::from_slice(packet).ok()?;
    let right = question.q == "kownip"
        && question.v == 1
        && question.n.len() == NONCE_LEN
        && question.n.bytes().all(|b| b.is_ascii_hexdigit());
    right.then_some(question.n)
}

/// The answer, made once: only the nonce differs.
pub(crate) struct Answer {
    head: &'static str,
    tail: String,
}

impl Answer {
    pub(crate) fn new(identity: &Identity) -> Answer {
        let head = r#"{"a":"kownip","v":1,"n":""#;
        let mut name = identity.name.clone();
        loop {
            let tail = format!(
                r#"","id":{},"name":{},"port":{},"https":{}}}"#,
                serde_json::Value::from(identity.id.as_str()),
                serde_json::Value::from(name.as_str()),
                identity.port,
                identity.https,
            );
            // Quotes take two bytes each: a name full of them is cut more.
            if head.len() + NONCE_LEN + tail.len() <= QUESTION_LEN || name.pop().is_none() {
                return Answer { head, tail };
            }
        }
    }

    /// The answer to `packet`; `None` when it is not a question, or is
    /// shorter than its answer.
    fn to(&self, packet: &[u8]) -> Option<String> {
        let nonce = nonce(packet)?;
        let answer = [self.head, nonce, &self.tail].concat();
        (answer.len() <= packet.len()).then_some(answer)
    }
}

/// What answers the questions of all sockets.
pub(crate) struct Desk {
    /// Every answer leaves from here, so it has the address of the server.
    socket: UdpSocket,
    answer: Answer,
    limiter: Mutex<Limiter>,
}

impl Desk {
    pub(crate) fn new(socket: UdpSocket, identity: &Identity) -> Desk {
        Desk {
            socket,
            answer: Answer::new(identity),
            limiter: Mutex::new(Limiter::new(TOGETHER, Instant::now())),
        }
    }

    /// Answers the questions that arrive on the server's address until `stop`.
    pub(crate) async fn serve(&self, stop: &CancellationToken) {
        self.listen(&self.socket, None, stop).await;
    }

    /// Answers the questions of the senders in `net` that arrive on `ear`
    /// until `stop`.
    pub(crate) async fn serve_broadcasts(
        &self,
        ear: &UdpSocket,
        net: Ipv4Net,
        stop: &CancellationToken,
    ) {
        self.listen(ear, Some(net), stop).await;
    }

    async fn listen(&self, ear: &UdpSocket, net: Option<Ipv4Net>, stop: &CancellationToken) {
        // tokio tries to send only after the system said once that it can.
        if self.socket.writable().await.is_err() {
            return;
        }
        let mut faults = Faults::default();
        // One byte more shows a packet that is too long.
        let mut buf = [0u8; QUESTION_LEN + 1];
        loop {
            let received = tokio::select! {
                () = stop.cancelled() => return,
                received = ear.recv_from(&mut buf) => received,
            };
            let (len, from) = match received {
                Ok(received) => received,
                Err(e) => {
                    if !faults.go_on("the UDP port", &e).await {
                        return;
                    }
                    continue;
                }
            };
            faults.clear();
            if net.is_some_and(|net| !is_in(net, from)) {
                continue;
            }
            let answer = {
                let mut limiter = self.limiter.lock().unwrap_or_else(|e| e.into_inner());
                reply(
                    &self.answer,
                    &mut limiter,
                    &buf[..len],
                    from,
                    Instant::now(),
                )
            };
            // An answer that the system cannot take now is dropped: waiting
            // for it would hold up the others, and the app asks again.
            if let Some(Err(e)) = answer.map(|a| self.socket.try_send_to(a.as_bytes(), from)) {
                tracing::debug!(%from, "local discovery: answer not sent: {e}");
            }
        }
    }
}

fn is_in(net: Ipv4Net, from: SocketAddr) -> bool {
    matches!(from.ip().to_canonical(), IpAddr::V4(ip) if net.contains(&ip))
}

/// What `from` gets for `packet`.
fn reply(
    answer: &Answer,
    limiter: &mut Limiter,
    packet: &[u8],
    from: SocketAddr,
    now: Instant,
) -> Option<String> {
    if !is_near(from.ip()) || from.port() == 0 {
        return None;
    }
    let answer = answer.to(packet)?;
    limiter.take(from.ip(), now).then_some(answer)
}

#[cfg(test)]
mod tests;
