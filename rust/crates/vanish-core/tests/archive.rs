//! What goes with a chat into the archive, and what comes back with it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

mod chats;
use chats::{MINUTE, START, Server, server, thread, write};

fn below(parent: &str, more: &Value) -> Value {
    let mut lineage = json!({ "parentThreadId": parent, "rootThreadId": "thread:1" });
    for (name, value) in more.as_object().unwrap() {
        lineage[name] = value.clone();
    }
    json!({ "lineage": lineage })
}

/// The record of a delegated task whose agent works in the chat `child`.
fn task(parent: &str, child: &str, status: &str) -> Value {
    json!({
        "type": "subagent.updated", "id": format!("event:task:{child}"), "threadId": parent,
        "occurredAt": START,
        "payload": {
            "id": format!("node:{child}"), "threadId": parent, "runId": null,
            "parentNodeId": "node:root", "origin": "app_owned", "createdBy": "agent",
            "driver": "codex", "providerInstanceId": "codex", "providerThreadId": null,
            "childThreadId": child, "nativeTaskRef": null, "prompt": "Look", "title": null,
            "model": null, "status": status, "result": null, "startedAt": START,
            "completedAt": null, "updatedAt": START,
        },
    })
}

async fn archived(server: &Server, ids: &[&str]) -> Vec<bool> {
    let mut found = Vec::new();
    for id in ids {
        found.push(server.thread(id).await.archived_at.is_some());
    }
    found
}

#[tokio::test]
async fn subagents_go_into_the_archive_with_their_chat_and_come_back_with_it() {
    let subagent = json!({ "relationshipToParent": "subagent" });
    let side_chat = json!({ "relationshipToParent": "fork", "sideChat": true });
    let mut server = server(vec![
        thread("thread:1", json!({})),
        thread("thread:agent", below("thread:1", &subagent)),
        thread("thread:its-agent", below("thread:agent", &subagent)),
        thread("thread:side", below("thread:1", &side_chat)),
        thread("thread:side-agent", below("thread:side", &subagent)),
        thread("thread:earlier", below("thread:1", &subagent)),
        thread(
            "thread:fork",
            below("thread:1", &json!({ "relationshipToParent": "fork" })),
        ),
    ])
    .await;
    let along = [
        "thread:1",
        "thread:agent",
        "thread:its-agent",
        "thread:side",
        "thread:side-agent",
    ];
    server
        .send("thread.archive", "thread:earlier", json!({}))
        .await;
    server.after(MINUTE).await;
    server.send("thread.archive", "thread:1", json!({})).await;
    assert_eq!(archived(&server, &along).await, [true; 5]);
    assert_eq!(archived(&server, &["thread:fork"]).await, [false]);

    server.after(MINUTE).await;
    server.send("thread.unarchive", "thread:1", json!({})).await;
    assert_eq!(archived(&server, &along).await, [false; 5]);
    assert_eq!(archived(&server, &["thread:earlier"]).await, [true]);
}

#[tokio::test]
async fn a_subagent_whose_own_agents_work_stays_with_them() {
    let subagent = json!({ "relationshipToParent": "subagent" });
    let mut server = server(vec![
        thread("thread:1", json!({})),
        thread("thread:done", below("thread:1", &subagent)),
        thread("thread:busy", below("thread:1", &subagent)),
        thread("thread:works", below("thread:busy", &subagent)),
    ])
    .await;
    let tasks = vec![
        task("thread:1", "thread:busy", "completed"),
        task("thread:busy", "thread:works", "running"),
    ];
    write(&server.store, tasks).await;
    server.send("thread.archive", "thread:1", json!({})).await;
    let all = ["thread:1", "thread:done", "thread:busy", "thread:works"];
    assert_eq!(archived(&server, &all).await, [true, true, false, false]);
}
