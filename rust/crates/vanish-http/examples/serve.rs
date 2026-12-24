//! A bare server on the real Tailscale, for trying and measuring: `cargo run --release --example
//! serve` (a development build needs `VANISH_TAILNET=1`).
//! Prints where it listens, again whenever that changes, and stops when stdin closes.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::io::Read as _;
use std::sync::Arc;

use serde_json::{Value, json};
use vanish_http::{App, Cli, Limits, Server, ServerOptions};
use vanish_rpc::{Exit, Pacing, Request, Service, Sink};

struct Nothing;

impl Service for Nothing {
    fn pacing(&self, _tag: &str) -> Pacing {
        Pacing::default()
    }

    async fn call(self: Arc<Self>, _request: Request, _sink: Sink) -> Exit {
        Exit::void()
    }
}

struct Bare;

impl App for Bare {
    type Rpc = Nothing;

    fn environment(&self) -> Value {
        json!({ "environmentId": "example", "capabilities": {} })
    }

    fn rpc(&self) -> Arc<Nothing> {
        Arc::new(Nothing)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let options = ServerOptions {
        port: 0,
        tailscale: Arc::new(Cli::new()?),
        limits: Limits::default(),
    };
    let server = Server::bind(Arc::new(Bare), options)?;
    let mut listening = server.listening();
    let mut closed = tokio::task::spawn_blocking(|| std::io::stdin().read_to_end(&mut Vec::new()));
    loop {
        println!(
            "{}",
            json!({ "pid": std::process::id(), "listening": *listening.borrow_and_update() })
        );
        tokio::select! {
            changed = listening.changed() => changed?,
            read = &mut closed => {
                read??;
                break;
            }
        }
    }
    server.shutdown().await;
    Ok(())
}
