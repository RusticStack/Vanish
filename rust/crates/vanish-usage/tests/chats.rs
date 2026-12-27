//! What each chat used, with its subagents and without what it was forked from.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use std::sync::Arc;

use serde_json::json;
use support::{Home, Stand, input};
use vanish_contracts::{ThreadId, UsageThread};
use vanish_usage::{Chat, Usage};

const MORNING: &str = "2026-08-01T10:00:00Z";
const FORKED: i64 = 1_785_582_000_000; // 2026-08-01T11:00:00Z
const NOON: &str = "2026-08-01T12:00:00Z";

fn line(session: &str, id: &str, at: &str, model: &str, output: u32) -> String {
    let usage =
        json!({"input_tokens": 100, "cache_read_input_tokens": 1000, "output_tokens": output});
    let line = json!({"type": "assistant", "timestamp": at, "requestId": id, "sessionId": session,
        "message": {"id": id, "model": model, "usage": usage}});
    format!("{line}\n")
}

fn id(thread: &str) -> ThreadId {
    ThreadId::new(thread.to_owned()).unwrap()
}

fn chat(thread: &str, sessions: &[&str], since_ms: Option<i64>) -> Chat {
    Chat {
        thread_id: id(thread),
        title: format!("The {thread}"),
        sessions: sessions.iter().map(|&name| name.to_owned()).collect(),
        since_ms,
        busy: false,
    }
}

/// An answer in "own", which has a subagent, a copy of it in "a-fork", and more in the fork.
fn home() -> (Home, Arc<Stand>, Usage) {
    let home = Home::new();
    let own = line("own", "m1", MORNING, "claude-opus-5-6", 10);
    let copy = line("a-fork", "m1", MORNING, "claude-opus-5-6", 10);
    let more = line("a-fork", "m3", NOON, "claude-opus-5-6", 30);
    home.write("claude/projects/p/own.jsonl", own.as_bytes());
    home.write(
        "claude/projects/p/a-fork.jsonl",
        format!("{copy}{more}").as_bytes(),
    );
    home.write(
        "claude/projects/p/own/subagents/agent-1.jsonl",
        line("own", "m2", NOON, "claude-haiku-5-5", 20).as_bytes(),
    );
    home.write(
        "claude/projects/p/terminal.jsonl",
        line("terminal", "m4", NOON, "claude-opus-5-6", 40).as_bytes(),
    );
    home.write(
        "private/projects/p/unread.jsonl",
        line("unread", "m5", NOON, "claude-opus-5-6", 50).as_bytes(),
    );
    let settings = home.settings(&json!({"providerInstances": {
        "claudeAgent": {"driver": "claudeAgent", "usageAccess": "allowed",
            "config": {"homePath": "$HOME/claude"}},
        "private": {"driver": "claudeAgent", "usageAccess": "denied",
            "config": {"homePath": "$HOME/private"}},
    }}));
    let rates = json!({
        "claude-opus-5-6": {"input_cost_per_token": 1e-3, "output_cost_per_token": 1e-2},
        "claude-haiku-5-5": {"input_cost_per_token": 1e-4, "output_cost_per_token": 1e-3},
    });
    let chats = vec![
        chat("source", &["own", "unread"], None),
        chat("fork", &["a-fork"], Some(FORKED)),
        chat("silent", &["nothing"], None),
    ];
    let (usage, stand) = home.usage_of(settings, chats, &rates);
    (home, stand, usage)
}

fn outputs(thread: &UsageThread) -> Vec<(&str, u64, u64)> {
    let models = thread.models.iter();
    models
        .map(|row| (row.model.as_str(), row.totals.output_tokens, row.records))
        .collect()
}

#[tokio::test]
async fn a_chat_counts_its_subagents_and_a_fork_only_what_is_new() {
    let (_home, _, usage) = home();
    let request = input(&json!({"sinceDay": "2026-08-01", "untilDay": "2026-08-01",
        "timeZone": "UTC", "byThread": true}));
    let summary = usage.summary(request).await.unwrap();
    let records: u64 = summary.buckets.iter().map(|bucket| bucket.records).sum();
    assert_eq!(records, 4, "the copy counts once");
    let threads = summary.threads.unwrap();
    let names: Vec<_> = threads.iter().map(|one| one.title.as_str()).collect();
    assert_eq!(names, ["The source", "The fork"]);
    let mut source = outputs(&threads[0]);
    source.sort_unstable();
    assert_eq!(
        source,
        [("claude-haiku-5-5", 20, 1), ("claude-opus-5-6", 10, 1)]
    );
    assert_eq!(outputs(&threads[1]), [("claude-opus-5-6", 30, 1)]);

    for thread in threads {
        let mut alone = usage.thread(thread.thread_id.clone()).await.unwrap();
        let mut thread = thread;
        alone.models.sort_by(|a, b| a.model.cmp(&b.model));
        thread.models.sort_by(|a, b| a.model.cmp(&b.model));
        assert_eq!(alone, thread);
    }
    let silent = usage.thread(id("silent")).await.unwrap();
    assert!(silent.models.is_empty());
}

#[tokio::test]
async fn nothing_is_read_while_an_agent_works() {
    let (home, stand, usage) = home();
    let set_busy = |busy| {
        for chat in stand.chats.lock().unwrap().iter_mut() {
            chat.busy = busy;
        }
    };
    set_busy(true);
    assert!(usage.thread(id("source")).await.unwrap().models.is_empty());
    set_busy(false);
    assert_eq!(usage.thread(id("source")).await.unwrap().models.len(), 2);
    let first = line("own", "m1", MORNING, "claude-opus-5-6", 10);
    let next = line("own", "m6", NOON, "claude-opus-5-6", 60);
    home.write(
        "claude/projects/p/own.jsonl",
        format!("{first}{next}").as_bytes(),
    );
    set_busy(true);
    let known = usage.thread(id("source")).await.unwrap();
    assert!(outputs(&known).contains(&("claude-opus-5-6", 10, 1)));
    set_busy(false);
    let all = usage.thread(id("source")).await.unwrap();
    assert!(outputs(&all).contains(&("claude-opus-5-6", 70, 2)));
}
