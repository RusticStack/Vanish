//! The Claude and Codex rules against `project/AgentSessionScanner.ts`, on the invented transcripts
//! and results of `fixtures/generate.mjs`.

#![allow(clippy::unwrap_used, clippy::panic, clippy::type_complexity)]

mod support;

use serde_json::Value;
use vanish_orca::{Models, Provider, Role, read_history, scan};

#[tokio::test(flavor = "multi_thread")]
async fn transcripts_read_like_the_typescript_parser() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/transcripts.json")).unwrap();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let expected = &case["expected"];
        let lines: Vec<&str> = case["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line.as_str().unwrap())
            .collect();

        let pc = support::Pc::new();
        let provider = if case["source"] == "claudeAgent" {
            pc.write(".claude/projects/demo/fallback.jsonl", &lines.join("\n"));
            Provider::Claude
        } else {
            pc.write(
                ".codex/sessions/2026/01/02/rollout-2026-01-02T03-04-05-11111111-2222-3333-4444-555555555555.jsonl",
                &lines.join("\n"),
            );
            Provider::Codex
        };
        let found = scan(pc.options()).await.unwrap();

        if expected.is_null() {
            assert!(found.chats.is_empty(), "{name}: listed {:?}", found.chats);
            continue;
        }
        let [chat] = found.chats.as_slice() else {
            panic!("{name}: {} chats", found.chats.len());
        };
        assert_eq!(chat.provider, provider, "{name}");
        assert_eq!(chat.session_id, expected["providerSessionId"], "{name}");
        assert_eq!(chat.title, expected["title"], "{name}");
        let history = read_history(chat.provider, &chat.transcript, &Models::default()).unwrap();
        let messages: Vec<Value> = history
            .messages
            .iter()
            .map(|m| {
                serde_json::json!({
                    "role": match m.role { Role::User => "user", Role::Assistant => "assistant" },
                    "text": m.text,
                    "createdAt": m.created_at,
                })
            })
            .collect();
        assert_eq!(Value::Array(messages), expected["messages"], "{name}");
        assert_eq!(
            history.truncated,
            expected["omittedMessageCount"] != 0,
            "{name}"
        );
    }
}
