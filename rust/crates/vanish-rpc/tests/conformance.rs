//! Live conformance with the TypeScript implementation, in both directions. These start a Node
//! process from `tests/peer/peer.mjs`, so they need Node 26 and the repository's `node_modules`:
//!
//! `cargo test -p vanish-rpc --test conformance -- --ignored`
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code, including its helpers, may panic"
)]

mod common;

use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use common::scenarios::{self, value};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use vanish_rpc::{CallError, Client, ClientOptions, Disconnect};

fn peer(args: &[&str]) -> Child {
    Command::new("node")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/peer/peer.mjs"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("node is installed")
}

/// The TypeScript server, stopped when the child is dropped.
async fn typescript_server() -> (Child, String) {
    let mut child = peer(&["server"]);
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let line = tokio::time::timeout(Duration::from_secs(60), lines.next_line())
        .await
        .expect("server starts in time")
        .expect("read port")
        .expect("server prints its port");
    let port = serde_json::from_str::<Value>(&line).expect("json")["port"]
        .as_u64()
        .expect("port");
    (child, format!("ws://127.0.0.1:{port}/ws"))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Node and the TypeScript repository"]
async fn rust_client_against_typescript_server() {
    let (_server, url) = typescript_server().await;
    let results = tokio::time::timeout(Duration::from_secs(120), scenarios::run(&url))
        .await
        .expect("scenarios finish");
    scenarios::check(&results);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Node and the TypeScript repository"]
async fn typescript_client_against_rust_server() {
    let (url, _server) = common::listen(Arc::default()).await;
    let mut child = peer(&["client", &url]);
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let mut results = BTreeMap::new();
    let read = async {
        while let Some(line) = lines.next_line().await.expect("read result") {
            let mut line: Value = serde_json::from_str(&line).expect("json");
            let name = line["name"].as_str().expect("name").to_owned();
            results.insert(name, line["result"].take());
        }
    };
    tokio::time::timeout(Duration::from_secs(120), read)
        .await
        .expect("client finishes");
    assert!(child.wait().await.expect("exit").success());
    scenarios::check(&results);
}

/// A server that stops answering is given up, and one that only sends heartbeats is not.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Node and the TypeScript repository"]
async fn liveness_against_typescript_server() {
    let (_server, url) = typescript_server().await;

    // A client that does not ping still hears the 20 second heartbeat.
    let quiet = ClientOptions {
        ping_interval: Duration::from_secs(3600),
        ..ClientOptions::default()
    };
    let quiet = Client::connect(&url, quiet).await.expect("connect");
    // With default options, pings keep an idle connection alive past the timeout.
    let idle = scenarios::connect(&url).await;
    tokio::time::sleep(Duration::from_secs(21)).await;
    assert_eq!(quiet.inbound_messages(), 1);
    assert!(idle.inbound_messages() >= 3, "{}", idle.inbound_messages());
    let echoed = idle
        .call("echo", &json!("still here"))
        .await
        .expect("alive");
    assert_eq!(value(&echoed), "still here");

    let impatient = ClientOptions {
        ping_interval: Duration::from_millis(200),
        ping_timeout: Duration::from_secs(1),
        ..ClientOptions::default()
    };
    let impatient = Client::connect(&url, impatient).await.expect("connect");
    let frozen = impatient.call("freeze", &json!({ "ms": 4000 })).await;
    assert!(
        matches!(
            frozen,
            Err(CallError::Disconnected(Disconnect::PingTimeout))
        ),
        "{frozen:?}"
    );
}
