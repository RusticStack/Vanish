//! Measures the server's memory per idle connection and the throughput of a stream of small
//! messages, for this crate's server and, with Node available, the TypeScript one:
//!
//! `cargo run --release -p vanish-rpc --example measure`
//!
//! The server is always a process of its own, and the client is this crate's.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a measurement tool stops at the first failure"
)]

use std::io::Read;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use vanish_rpc::{Acks, Client, ClientOptions, Exit, Request, ServeOptions, Service, Sink, ws};

const CONNECTIONS: usize = 1000;
const ITEMS: u64 = 200_000;

struct Measured;

#[derive(serde::Deserialize)]
struct Count {
    n: u64,
    #[serde(default)]
    batch: Option<usize>,
}

#[derive(serde::Serialize)]
struct Item {
    i: u64,
    pad: &'static str,
}

impl Service for Measured {
    async fn call(self: Arc<Self>, request: Request, mut sink: Sink) -> Exit {
        if request.tag == "echo" {
            return Exit::success(&request.payload);
        }
        let count: Count = serde_json::from_str(request.payload.get()).expect("payload");
        let mut batch = Vec::new();
        for i in 0..count.n {
            batch.push(serde_json::value::to_raw_value(&Item { i, pad: "" }).expect("item"));
            if batch.len() >= count.batch.unwrap_or(1) || i + 1 == count.n {
                if sink.send(&batch).await.is_err() {
                    break;
                }
                batch.clear();
            }
        }
        Exit::void()
    }
}

/// Serves until stdin closes.
async fn server() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("address").port();
    println!("{}", json!({ "port": port }));
    let accept = async {
        loop {
            let (stream, _) = listener.accept().await.expect("accept");
            stream.set_nodelay(true).expect("nodelay");
            tokio::spawn(async move {
                let (request, socket) = ws::accept(stream, ws::Compression::Deflate)
                    .await
                    .expect("upgrade");
                let options = ServeOptions::from_query(request.query());
                vanish_rpc::serve(socket, Arc::new(Measured), options, std::future::pending())
                    .await;
            });
        }
    };
    let closed = tokio::task::spawn_blocking(|| std::io::stdin().read_to_end(&mut Vec::new()));
    tokio::select! {
        () = accept => {}
        _ = closed => {}
    }
}

/// Resident memory private to the process, in bytes.
async fn private_memory(pid: u32) -> u64 {
    if cfg!(windows) {
        let script = format!("(Get-Process -Id {pid}).PrivateMemorySize64");
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output()
            .await
            .expect("powershell");
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse()
            .expect("size")
    } else {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("status");
        let line = status
            .lines()
            .find_map(|line| line.strip_prefix("RssAnon:"))
            .expect("RssAnon");
        let kib = line.split_whitespace().next().expect("number");
        kib.parse::<u64>().expect("size") * 1024
    }
}

async fn start(mut command: Command) -> (Child, String) {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("start server");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let line = lines.next_line().await.expect("read").expect("port line");
    let port = serde_json::from_str::<Value>(&line).expect("json")["port"]
        .as_u64()
        .expect("port");
    (child, format!("ws://127.0.0.1:{port}/ws"))
}

async fn connect(url: &str, compression: ws::Compression) -> Client {
    let options = ClientOptions {
        ack_window: 4,
        compression,
        ..ClientOptions::default()
    };
    Client::connect(url, options).await.expect("connect")
}

async fn memory(command: Command, compression: ws::Compression) {
    let (child, url) = start(command).await;
    let pid = child.id().expect("running");
    // One connection first, so what is allocated once is not counted per connection.
    let first = connect(&url, compression).await;
    first.call("echo", &"warm up").await.expect("echo");
    tokio::time::sleep(Duration::from_secs(2)).await;
    let before = private_memory(pid).await;
    let report = |label: &str, now: u64| {
        let each = now.saturating_sub(before) as f64 / CONNECTIONS as f64 / 1024.0;
        println!("  {label}: {each:.1} KiB per connection");
    };

    let mut clients = Vec::new();
    for _ in 0..CONNECTIONS {
        clients.push(connect(&url, compression).await);
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    report("connected, nothing sent", private_memory(pid).await);
    // Long and varied enough to be worth compressing in both directions.
    let text: String = (0..200).map(|i| format!("line {i}; ")).collect();
    for client in &clients {
        client.call("echo", &text).await.expect("echo");
    }
    report("just after a request", private_memory(pid).await);
    tokio::time::sleep(Duration::from_secs(27)).await;
    report("idle for 27 s (pinging)", private_memory(pid).await);
}

async fn throughput(command: Command, compression: ws::Compression) {
    let (_child, url) = start(command).await;
    let client = connect(&url, compression).await;
    for batch in [1_usize, 64] {
        let mut best = 0.0_f64;
        for _ in 0..3 {
            let started = Instant::now();
            let payload = json!({ "n": ITEMS, "batch": batch });
            let mut stream = client
                .subscribe("count", &payload, Acks::Batched)
                .await
                .expect("subscribe");
            let mut items = 0;
            while let Some(chunk) = stream.next_chunk().await {
                items += chunk.expect("chunk").len() as u64;
            }
            assert_eq!(items, ITEMS);
            best = best.max(items as f64 / started.elapsed().as_secs_f64());
        }
        println!("  {batch:>2} per chunk: {best:.0} values/s (best of 3, {ITEMS} values)");
    }
}

fn rust_server() -> Command {
    let mut command = Command::new(std::env::current_exe().expect("own path"));
    command.arg("server");
    command
}

fn typescript_server() -> Command {
    let mut command = Command::new("node");
    command
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/peer/peer.mjs"))
        .arg("server");
    command
}

#[tokio::main]
async fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "server" {
        return server().await;
    }
    for (name, server) in [
        ("Rust server", rust_server as fn() -> Command),
        ("TypeScript server", typescript_server),
    ] {
        for (label, compression) in [
            ("permessage-deflate", ws::Compression::Deflate),
            ("uncompressed", ws::Compression::Off),
        ] {
            println!("{name}, {label}");
            if mode != "throughput" {
                memory(server(), compression).await;
            }
            if mode != "memory" {
                throughput(server(), compression).await;
            }
        }
    }
}
