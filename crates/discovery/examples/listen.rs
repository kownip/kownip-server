//! Runs only the part of the server that answers searching apps, on the
//! loopback interface: to look at the answers and to measure its cost.
//!
//! `listen <on|off> <UDP port> <mDNS port>`; it ends with its standard input.

use moss_discovery::{Discovery, Http, Settings};

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port = |n: usize| args.get(n).and_then(|a| a.parse::<u16>().ok()).unwrap_or(0);
    let on = args.first().is_some_and(|a| a == "on");
    let discovery = Discovery::new(
        "0123456789abcdef0123456789abcdef".into(),
        "Living room".into(),
        Settings { on, port: port(1) },
    )
    .with_loopback_mdns(port(2));
    discovery
        .open(Http {
            addr: "127.0.0.1:23976".parse().expect("address"),
            https_only: None,
        })
        .await;
    println!("{:?}", discovery.question_addr().await);
    let _ = tokio::task::spawn_blocking(|| std::io::stdin().read_line(&mut String::new())).await;
    discovery.close().await;
}
