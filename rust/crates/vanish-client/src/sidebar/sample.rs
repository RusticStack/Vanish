//! Servers and threads for the tests of this folder.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::contracts::DateTimeUtc;
use crate::{
    ChatKey, ChatList, ConnectionStatus, Id, Phase, ServerKey, ServerSnapshot, SyncStatus,
    ThreadShell,
};

use super::model::Millis;

pub(super) const NOW: Millis = 1_800_000_000_000;
pub(super) const HOUR: Millis = 3_600_000;

/// A date this far from now.
pub(super) fn at(from_now: Millis) -> DateTimeUtc {
    DateTimeUtc::from_epoch_millis(NOW + from_now).unwrap()
}

pub(super) fn chat(thread: &str) -> ChatKey {
    ChatKey {
        server: ServerKey::new("home"),
        thread: thread.into(),
    }
}

/// A connected server "home". A thread is at rest, with the given fields in place of its own.
pub(super) fn home(threads: &[(&str, Value)]) -> ServerSnapshot {
    let threads = threads.iter().map(|(id, fields)| {
        let mut shell = thread(id);
        for (name, value) in fields.as_object().unwrap() {
            shell[name] = value.clone();
        }
        let shell: ThreadShell = serde_json::from_value(shell).unwrap();
        (Id::from(*id), Arc::new(shell))
    });
    ServerSnapshot {
        key: ServerKey::new("home"),
        label: "Home".to_owned(),
        this_machine: true,
        url: String::new(),
        connection: ConnectionStatus {
            phase: Phase::Connected,
            ..ConnectionStatus::default()
        },
        config: None,
        chats: ChatList {
            status: SyncStatus::Live,
            threads: Arc::new(threads.collect()),
            ..ChatList::default()
        },
        notifications_error: None,
    }
}

fn thread(id: &str) -> Value {
    json!({
        "createdBy": "user",
        "creationSource": "web",
        "id": id,
        "projectId": "project",
        "title": id,
        "providerInstanceId": "claude",
        "modelSelection": { "instanceId": "claude", "model": "opus" },
        "runtimeMode": "full-access",
        "interactionMode": "default",
        "branch": null,
        "worktreePath": null,
        "lineage": { "parentThreadId": null, "relationshipToParent": null, "rootThreadId": id },
        "forkedFrom": null,
        "activeProviderThreadId": null,
        "latestRunId": "run",
        "latestRunRequestedAt": at(-3 * HOUR),
        "latestRunStartedAt": at(-3 * HOUR),
        "latestRunCompletedAt": at(-2 * HOUR),
        "activeRunId": null,
        "status": "completed",
        "pendingRuntimeRequest": null,
        "latestVisibleMessage": null,
        "latestUserMessageAt": at(-3 * HOUR),
        "hasActionableProposedPlan": false,
        "pendingBackgroundTasks": [],
        "providerInstanceHistory": [],
        "itemCount": 2,
        "visibleItemCount": 2,
        "createdAt": at(-3 * HOUR),
        "updatedAt": at(-2 * HOUR),
        "archivedAt": null,
        "settledOverride": null,
        "settledAt": null,
        "lastVisitedAt": at(-HOUR),
        "deletedAt": null,
    })
}
