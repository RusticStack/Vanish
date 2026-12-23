//! Limits against what the TypeScript code made of the same messages, the user's quota
//! sources against a local server, and recorded samples.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use support::{Home, Stand, differences, fixture, input};
use vanish_usage::limits::{AccountLimits, claude_limit_update, claude_limits};
use vanish_usage::{Config, Sample, Usage};

fn same(at: &str, expected: &Value, actual: &impl serde::Serialize, wrong: &mut Vec<String>) {
    differences(at, expected, &serde_json::to_value(actual).unwrap(), wrong);
}

#[test]
fn converts_and_merges_limits_as_the_typescript_server_did() {
    let cases = fixture("limits.json");
    let mut wrong = Vec::new();
    for (n, case) in cases["responses"].as_array().unwrap().iter().enumerate() {
        let (limits, overage) = claude_limits(&case["response"], "2026-09-03T12:00:00.000Z");
        let expected = &case["expected"];
        same(
            &format!("response {n}"),
            &expected["limits"],
            &limits,
            &mut wrong,
        );
        assert_eq!(
            overage.as_deref(),
            expected["names"]["overageIncluded"].as_str()
        );
    }
    for (n, case) in cases["events"].as_array().unwrap().iter().enumerate() {
        let event = &case["event"];
        let update = claude_limit_update(
            event["rateLimitType"].as_str(),
            event["utilization"].as_f64(),
            event["resetsAt"].as_i64(),
            event["overage"].as_str(),
        );
        same(
            &format!("event {n}"),
            &case["expected"],
            &update,
            &mut wrong,
        );
    }
    for (n, sequence) in cases["sequences"].as_array().unwrap().iter().enumerate() {
        let mut account = AccountLimits::default();
        for (step, op) in sequence.as_array().unwrap().iter().enumerate() {
            if let Some(probed) = op.get("probe") {
                account.apply_probe(serde_json::from_value(probed.clone()).unwrap());
            } else {
                let update = serde_json::from_value(json!({"windows": op["update"]})).unwrap();
                account.apply_update(&update, op["at"].as_str().unwrap());
            }
            let at = format!("sequence {n} step {step}");
            same(&at, &op["expected"], &account.current(), &mut wrong);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Answers one request per reply and returns what was asked.
fn serve(replies: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        replies
            .into_iter()
            .map(|reply| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    assert!(read > 0);
                    request.extend_from_slice(&buffer[..read]);
                }
                // The reader may hang up on an answer that is too long.
                let _ = stream.write_all(reply.as_bytes());
                String::from_utf8(request).unwrap().to_lowercase()
            })
            .collect()
    });
    (address, server)
}

fn reply(status: &str, extra: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[tokio::test]
async fn reads_the_users_quota_sources() {
    let good = json!({"version": 1, "accounts": []}).to_string();
    let cases = [
        (reply("200 OK", "", &good), None),
        (
            reply("302 Found", "location: http://127.0.0.1:1/\r\n", &good),
            Some("read"),
        ),
        (reply("500 No", "", &good), Some("read")),
        (
            reply("200 OK", "", &format!("{good}{}", " ".repeat(1 << 20))),
            Some("read"),
        ),
        (
            reply("200 OK", "", "{\"version\":2,\"accounts\":[]}"),
            Some("read"),
        ),
    ];
    for (answer, failure) in cases {
        let (address, server) = serve(vec![answer]);
        let home = Home::new();
        let settings = home.settings(&json!({"usageLimitSources": {
            "mine": {"kind": "http", "url": format!("{address}/quota"), "managementKey": "k3y"},
            "off": {"kind": "http", "url": address, "enabled": false},
        }}));
        let usage = home.usage(settings, Vec::new(), &json!({}));
        let read = usage.limit_sources().await.unwrap();
        assert_eq!(read.len(), 1);
        let asked = server.join().unwrap().remove(0);
        assert!(asked.starts_with("get /quota "), "{asked}");
        assert!(asked.contains("authorization: bearer k3y"), "{asked}");
        assert_eq!(read[0].label, address.trim_start_matches("http://"));
        // A source with a token is not named to clients by its address.
        assert_eq!(read[0].endpoint, None);
        assert_eq!(
            read[0].error.is_some(),
            failure.is_some(),
            "{:?}",
            read[0].error
        );
        assert_eq!(read[0].quota_accounts.is_some(), failure.is_none());
    }

    let home = Home::new();
    let settings = home.settings(&json!({"usageLimitSources": {
        "login": {"kind": "http", "url": "http://user:pw@127.0.0.1:1/x", "managementKey": ""},
        "file": {"kind": "http", "url": "file:///etc/passwd", "managementKey": ""},
    }}));
    let usage = home.usage(settings, Vec::new(), &json!({}));
    for source in usage.limit_sources().await.unwrap() {
        assert_eq!(
            source.error.as_deref(),
            Some("Invalid HTTP quota source URL.")
        );
    }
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
    let (address, server) = serve(vec![reply("200 OK", "", &price.to_string())]);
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
    assert!(server.join().unwrap()[0].starts_with("get /prices "));
    assert!(home.state_dir().join("usage-model-rates.json").exists());
}
