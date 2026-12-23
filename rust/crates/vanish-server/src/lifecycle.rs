//! What `subscribeServerLifecycle` tells: the server is there, and it is ready.

use std::sync::{Mutex, PoisonError};

use serde_json::{Value, json};
use tokio::sync::watch;

#[derive(Debug, Default, Clone)]
pub(crate) struct Events {
    sequence: u64,
    /// The newest event of each type, oldest first.
    pub(crate) newest: Vec<Value>,
}

#[derive(Debug, Default)]
pub(crate) struct Lifecycle {
    events: watch::Sender<Events>,
    order: Mutex<()>,
}

impl Lifecycle {
    fn publish(&self, kind: &str, payload: Value) {
        let _order = self.order.lock().unwrap_or_else(PoisonError::into_inner);
        self.events.send_modify(|events| {
            events.sequence += 1;
            events.newest.retain(|event| event["type"] != kind);
            events.newest.push(json!({
                "version": 1,
                "sequence": events.sequence,
                "type": kind,
                "payload": payload,
            }));
        });
    }

    pub(crate) fn welcome(&self, environment: &Value, folder: &str) {
        let name = vanish_workspace::paths::basename(folder);
        self.publish(
            "welcome",
            json!({ "environment": environment, "cwd": folder, "projectName": name }),
        );
    }

    pub(crate) fn ready(&self, environment: &Value) {
        let at = vanish_settings::ownership::iso_now();
        self.publish("ready", json!({ "at": at, "environment": environment }));
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Events> {
        self.events.subscribe()
    }
}

/// The events after `sequence`.
pub(crate) fn after(events: &Events, sequence: u64) -> Vec<Value> {
    events
        .newest
        .iter()
        .filter(|event| event["sequence"].as_u64() > Some(sequence))
        .cloned()
        .collect()
}
