//! This crate's client against its server over a real socket.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code, including its helpers, may panic"
)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::scenarios::{self, value};
use serde_json::json;
use vanish_rpc::{Client, ClientOptions};

#[tokio::test(flavor = "multi_thread")]
async fn every_scenario_ends_as_it_must() {
    let (url, _server) = common::listen(Arc::default()).await;
    let results = tokio::time::timeout(Duration::from_secs(120), scenarios::run(&url))
        .await
        .expect("scenarios finish");
    scenarios::check(&results);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "takes 21 seconds"]
async fn an_idle_connection_lives_with_and_without_pings() {
    let (url, _server) = common::listen(Arc::default()).await;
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
}
