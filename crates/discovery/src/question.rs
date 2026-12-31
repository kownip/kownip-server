//! The UDP question of the apps.
//!
//! Question: `{"q":"kownip","v":1,"n":"<32 hex characters>"}`, filled with
//! spaces to [`QUESTION_LEN`] bytes. Answer:
//! `{"a":"kownip","v":1,"n":"<same>","id":"…","name":"…","port":23976,"https":false}`.
//!
//! The answer is never longer than the question, so a sender with a false
//! address gains nothing from it, and an answer is not a question, so two
//! servers never talk to each other.

use std::net::SocketAddr;
use std::time::Instant;

use serde::Deserialize;
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

use crate::identity::Identity;
use crate::limiter::Limiter;
use crate::{is_near, Faults};

/// The length of a question. Nothing longer is read.
pub const QUESTION_LEN: usize = 512;

const NONCE_LEN: usize = 32;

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

/// Answers questions on `socket` until `stop`.
pub(crate) async fn serve(socket: UdpSocket, answer: Answer, stop: CancellationToken) {
    let mut limiter = Limiter::new(Instant::now());
    let mut faults = Faults::default();
    // One byte more shows a packet that is too long.
    let mut buf = [0u8; QUESTION_LEN + 1];
    loop {
        let received = tokio::select! {
            () = stop.cancelled() => return,
            received = socket.recv_from(&mut buf) => received,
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
        if let Some(answer) = reply(&answer, &mut limiter, &buf[..len], from, Instant::now()) {
            if let Err(e) = socket.send_to(answer.as_bytes(), from).await {
                tracing::debug!(%from, "local discovery: answer not sent: {e}");
            }
        }
    }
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
    limiter
        .take(from.ip().to_canonical(), now)
        .then_some(answer)
}

#[cfg(test)]
mod tests;
