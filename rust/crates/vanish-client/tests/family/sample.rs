//! A server with chats, and an open chat, for the tests.

use std::sync::Arc;

use serde_json::{Value, json};
use vanish_client::chat::ChatData;
use vanish_client::{
    ChatKey, ChatList, ConnectionStatus, Id, ServerKey, ServerSnapshot, SyncStatus,
};

const NOW: i64 = 1_800_000_000_000;

/// A date this many minutes from now.
pub fn minutes(from_now: i64) -> Value {
    let at = vanish_client::contracts::DateTimeUtc::from_epoch_millis(NOW + from_now * 60_000);
    json!(at.unwrap())
}

pub fn key(thread: &str) -> ChatKey {
    ChatKey {
        server: ServerKey::new("home"),
        thread: thread.into(),
    }
}

/// Changes to the fields of something.
pub trait Merge {
    fn merge(self, fields: Value) -> Value;
    /// The agent program made it.
    fn from_provider(self) -> Value;
}

impl Merge for Value {
    fn merge(mut self, fields: Value) -> Value {
        if let Value::Object(fields) = fields {
            self.as_object_mut().unwrap().extend(fields);
        }
        self
    }

    fn from_provider(self) -> Value {
        self.merge(json!({ "creationSource": "provider" }))
    }
}

fn below(parent: &str, relationship: &str) -> Value {
    json!({ "lineage": {
        "parentThreadId": parent,
        "rootThreadId": parent,
        "relationshipToParent": relationship,
    } })
}

pub fn fork(parent: &str) -> Value {
    below(parent, "fork")
        .merge(json!({ "forkedFrom": { "type": "run", "threadId": parent, "runId": "run" } }))
}

pub fn side_chat(parent: &str) -> Value {
    let mut fields = below(parent, "fork");
    fields["lineage"]["sideChat"] = true.into();
    fields
}

pub fn subagent(parent: &str) -> Value {
    below(parent, "subagent")
}

/// A server with a list of chats, each named by its id and done an hour ago.
pub struct Home(Vec<Value>);

impl Home {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    pub fn chat(mut self, id: &str, fields: Value) -> Self {
        let shell: Value =
            serde_json::from_str(include_str!("../fixtures/thread-shell.json")).unwrap();
        let root =
            json!({ "parentThreadId": null, "relationshipToParent": null, "rootThreadId": id });
        let own = json!({
            "id": id,
            "title": id,
            "lineage": root,
            "providerInstanceId": "claudeAgent",
            "modelSelection": { "instanceId": "claudeAgent", "model": "claude-opus-5-6" },
            "latestRunRequestedAt": minutes(-62),
            "latestRunStartedAt": minutes(-61),
            "latestRunCompletedAt": minutes(-60),
            "createdAt": minutes(-62),
            "updatedAt": minutes(-60),
        });
        self.0.push(shell.merge(own).merge(fields));
        self
    }

    pub fn server(self) -> ServerSnapshot {
        let config = serde_json::from_str(include_str!("../fixtures/server-config.json")).unwrap();
        let chats = self.0.into_iter().map(|chat| {
            let id: Id = chat["id"].as_str().unwrap().into();
            (id, Arc::new(serde_json::from_value(chat).unwrap()))
        });
        ServerSnapshot {
            key: ServerKey::new("home"),
            label: "Home".to_owned(),
            this_machine: true,
            url: String::new(),
            connection: ConnectionStatus::default(),
            config: Some(Arc::new(config)),
            chats: ChatList {
                status: SyncStatus::Live,
                threads: Arc::new(chats.collect()),
                ..ChatList::default()
            },
            clock_ahead: 0,
            notifications_error: None,
        }
    }
}

/// An open chat without turns, with the given fields of its thread and of its content.
pub fn open(id: &str, thread: Value, content: Value) -> ChatData {
    let mut chat: Value =
        serde_json::from_str(include_str!("../fixtures/thread-projection.json")).unwrap();
    for (name, value) in chat.as_object_mut().unwrap() {
        if value.is_array() {
            *value = json!([]);
        }
        if name == "thread" {
            let root =
                json!({ "parentThreadId": null, "relationshipToParent": null, "rootThreadId": id });
            let own = json!({ "id": id, "title": id, "lineage": root });
            *value = value.take().merge(own).merge(thread.clone());
        }
    }
    ChatData::from_projection(serde_json::from_value(chat.merge(content)).unwrap())
}

/// An agent that Vanish started from "me" and that is done since a moment.
pub fn agent(id: &str, chat: &str) -> Value {
    json!({
        "id": id,
        "threadId": "me",
        "runId": "run",
        "parentNodeId": "node",
        "origin": "app_owned",
        "createdBy": "agent",
        "driver": "claudeAgent",
        "providerInstanceId": "claudeAgent",
        "providerThreadId": null,
        "childThreadId": chat,
        "nativeTaskRef": null,
        "prompt": "Do it",
        "title": null,
        "model": null,
        "status": "completed",
        "result": null,
        "startedAt": minutes(-20),
        "completedAt": minutes(-15),
        "updatedAt": minutes(-15),
    })
}

/// A running workflow of Claude with the chat "flow".
pub fn workflow(workflow: &Value) -> Value {
    agent("flow", "flow").merge(json!({
        "origin": "provider_native",
        "status": "running",
        "completedAt": null,
        "nativeTaskRef": { "driver": "claudeAgent", "nativeId": "task", "strength": "strong" },
        "workflow": workflow,
    }))
}

pub fn run(id: &str, status: &str, ordinal: u64) -> Value {
    let chat: Value =
        serde_json::from_str(include_str!("../fixtures/thread-projection.json")).unwrap();
    chat["runs"][0]
        .clone()
        .merge(json!({ "id": id, "status": status, "ordinal": ordinal }))
}

pub fn transfer(source: &str, target: &str) -> Value {
    let point = |thread: &str| json!({ "threadId": thread, "runId": null, "nodeId": null, "turnItemId": null });
    json!({
        "id": "transfer",
        "type": "provider_handoff",
        "sourceThreadId": source,
        "targetThreadId": target,
        "sourcePoint": point(source),
        "basePoint": null,
        "sourceProviderInstanceId": null,
        "targetProviderInstanceId": null,
        "targetRunId": null,
        "status": "consumed",
        "resolution": null,
        "createdBy": "user",
        "error": null,
        "createdAt": minutes(-30),
        "updatedAt": minutes(-30),
        "consumedAt": minutes(-30),
    })
}
