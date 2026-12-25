//! Recorded samples, and the price table from a local server.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::json;
use support::{Home, Stand, input};
use vanish_usage::{Config, Sample, Usage};

/// Answers one request with `body` and returns what was asked.
fn serve(body: &str) -> (String, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let reply = format!(
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        while !request.windows(4).any(|w| w == b"\r\n\r\n") {
            let read = stream.read(&mut buffer).unwrap();
            assert!(read > 0);
            request.extend_from_slice(&buffer[..read]);
        }
        stream.write_all(reply.as_bytes()).unwrap();
        String::from_utf8(request).unwrap().to_lowercase()
    });
    (address, server)
}

#[tokio::test]
async fn counts_a_recorded_sample_once() {
    let home = Home::new();
    std::fs::create_dir_all(home.path.join("codex/sessions")).unwrap();
    let settings = home.settings(&json!({"providerInstances": {
        "codex": {"driver": "codex", "usageAccess": "allowed",
            "config": {"homePath": "$HOME/codex"}},
    }}));
    let usage = home.usage(settings, Vec::new(), &json!({}));
    let response = json!({"responseId": "r1", "inputTokens": 100, "cachedInputTokens": 40,
        "outputTokens": 7});
    let sample = Sample {
        instance_id: "codex",
        native_thread_id: "thread/1",
        native_turn_id: "turn",
        model: "gpt-6-sol",
        service_tier: None,
        response: &response,
    };
    usage.record_sample(sample).unwrap();
    usage.record_sample(sample).unwrap();
    let today = jiff::Timestamp::now().to_string();
    let request = input(&json!({"sinceDay": &today[..10], "untilDay": &today[..10],
        "timeZone": "UTC"}));
    let summary = usage.summary(request).await.unwrap();
    assert_eq!(summary.buckets.len(), 1);
    assert_eq!(summary.buckets[0].totals.output_tokens, 7);
    assert_eq!(summary.buckets[0].totals.uncached_input_tokens, 60);

    let cached_above_input = json!({"responseId": "r2", "inputTokens": 1,
        "cachedInputTokens": 2, "outputTokens": 0});
    let bad = Sample {
        response: &cached_above_input,
        ..sample
    };
    assert!(usage.record_sample(bad).is_err());
}

#[tokio::test]
async fn fetches_the_price_table_when_none_is_saved() {
    let price = json!({"gpt-6-sol": {"input_cost_per_token": 1e-6,
        "output_cost_per_token": 2e-6}});
    let (address, server) = serve(&price.to_string());
    let home = Home::new();
    std::fs::create_dir_all(home.path.join("codex/sessions")).unwrap();
    let settings = home.settings(&json!({"providerInstances": {
        "codex": {"driver": "codex", "usageAccess": "allowed",
            "config": {"homePath": "$HOME/codex"}},
    }}));
    let mut config = Config::new(
        home.state_dir(),
        home.path.join("state"),
        home.path.clone(),
        "test".to_owned(),
    );
    config.env.clear();
    config.rate_sources = vec![(format!("{address}/prices"), "application/json".to_owned())];
    let host = Stand {
        settings: Mutex::new(settings),
        turns: Vec::new(),
    };
    let usage = Usage::new(config, Arc::new(host));
    let response = json!({"responseId": "r1", "inputTokens": 100, "cachedInputTokens": 0,
        "outputTokens": 7});
    usage
        .record_sample(Sample {
            instance_id: "codex",
            native_thread_id: "thread",
            native_turn_id: "turn",
            model: "gpt-6-sol",
            service_tier: None,
            response: &response,
        })
        .unwrap();
    let today = jiff::Timestamp::now().to_string();
    let request = input(&json!({"sinceDay": &today[..10], "untilDay": &today[..10],
        "timeZone": "UTC"}));
    let summary = usage.summary(request).await.unwrap();
    assert!((summary.buckets[0].cost_usd - 114e-6).abs() < 1e-12);
    assert!(server.join().unwrap().starts_with("get /prices "));
    assert!(home.state_dir().join("usage-model-rates.json").exists());
}
