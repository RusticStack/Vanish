//! Times a first and a repeated scan of a folder of transcripts. Set `VANISH_USAGE_HOME` to a
//! folder with `claude` and `codex` in it and run
//! `cargo test --release -p vanish-usage --test measure -- --ignored --nocapture`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::json;
use support::{Home, Stand, input};
use vanish_usage::{Config, Usage};

#[tokio::test]
#[ignore = "needs generated transcripts"]
async fn scans() {
    let logs = PathBuf::from(std::env::var("VANISH_USAGE_HOME").unwrap());
    let home = Home::new();
    let settings = json!({"providerInstances": {
        "claudeAgent": {"driver": "claudeAgent", "usageAccess": "allowed",
            "config": {"homePath": logs.join("claude")}},
        "codex": {"driver": "codex", "usageAccess": "allowed",
            "config": {"homePath": logs.join("codex")}},
    }});
    let usage = || {
        let mut config = Config::new(
            home.state_dir(),
            home.path.join("state"),
            home.path.clone(),
            "measure".to_owned(),
        );
        config.env.clear();
        config.rate_sources = Vec::new();
        let host = Stand {
            settings: Mutex::new(home.settings(&settings)),
            turns: Vec::new(),
        };
        Usage::new(config, Arc::new(host))
    };
    let request = input(&json!({"sinceDay": "2026-12-01", "untilDay": "2026-12-31",
        "timeZone": "Europe/Berlin"}));
    let first = usage();
    for label in ["first scan", "repeated scan", "after a restart"] {
        let service = if label == "after a restart" {
            usage()
        } else {
            first.clone()
        };
        let started = Instant::now();
        let summary = service.summary(request.clone()).await.unwrap();
        let records: u64 = summary.buckets.iter().map(|b| b.records).sum();
        println!(
            "{label}: {:?}, {} buckets, {records} records",
            started.elapsed(),
            summary.buckets.len()
        );
    }
    let cache = std::fs::read_dir(home.state_dir())
        .unwrap()
        .map(|entry| entry.unwrap())
        .map(|entry| (entry.file_name(), entry.metadata().unwrap().len()))
        .collect::<Vec<_>>();
    println!("state files: {cache:?}");
}
