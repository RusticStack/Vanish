//! Replays a recorded case into a store, and gathers what differs.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::Value;
use std::sync::Arc;
use vanish_contracts::{ApplicationProjectEvent, CommandId, DateTimeUtc, ProjectId};

use serde_json::json;
use vanish_core::Env;
use vanish_core::model::{DomainEvent, EventExt as _, IdRequest, IdSource, ProjectCommit, Write};
use vanish_core::store::Store;
use vanish_core::testing::{FixedClock, FixedSettings, decode, folder};
use vanish_db::Database;

/// Accepted: the recorded lists have no words of the request that waits.
pub fn without_asked_words(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(Value::Object(asked)) = object.get_mut("pendingRuntimeRequest") {
                asked.remove("text");
            }
            object.values_mut().for_each(without_asked_words);
        }
        Value::Array(items) => items.iter_mut().for_each(without_asked_words),
        _ => {}
    }
}

struct NoIds;

impl IdSource for NoIds {
    fn allocate(&self, _: IdRequest<'_>) -> String {
        "unused".to_owned()
    }
}

/// What reading needs of an environment: the store.
pub fn env(store: Store) -> Env {
    let time = decode(&json!("2026-01-01T00:00:00.000Z"), "time").unwrap();
    Env {
        store,
        clock: Arc::new(FixedClock(time)),
        ids: Arc::new(NoIds),
        settings: Arc::new(FixedSettings(Arc::new(
            decode(&json!({}), "settings").unwrap(),
        ))),
    }
}

pub async fn empty_store() -> Store {
    let dir = folder().unwrap();
    let db = Database::open(dir.join("store.sqlite")).unwrap();
    Store::open(db).await.unwrap()
}

/// Writes one recorded batch: thread events, or project events one commit each.
pub async fn apply_batch(store: &Store, batch: &Value, command: &mut u32) -> Result<(), String> {
    if let Some(events) = batch["events"].as_array() {
        let events: Vec<DomainEvent> = events
            .iter()
            .map(|stored| decode(&stored["event"], "event").unwrap())
            .collect();
        let now = events.last().map(|event| event.occurred_at());
        let write = Write {
            events,
            now,
            ..Write::default()
        };
        store
            .transact(move |tx| tx.write(write))
            .await
            .map_err(|error| format!("write: {error:?}"))?;
    }
    for event in batch["project"].as_array().into_iter().flatten() {
        *command += 1;
        let event: ApplicationProjectEvent = decode(event, "project event").unwrap();
        let value = serde_json::to_value(&event).unwrap();
        let project = value["payload"]["projectId"].as_str().unwrap().to_owned();
        let accepted_at: DateTimeUtc = decode(&value["occurredAt"], "time").unwrap();
        let commit = ProjectCommit {
            command_id: CommandId::new(format!("replay-{command}")).unwrap(),
            project_id: ProjectId::new(project).unwrap(),
            command_type: "project.replay".to_owned(),
            accepted_at,
            event,
        };
        store
            .transact(move |tx| tx.commit_project(commit))
            .await
            .map_err(|error| format!("project: {error:?}"))?;
    }
    Ok(())
}

pub async fn apply(case: &Value) -> Result<Store, String> {
    let store = empty_store().await;
    let mut command = 0;
    for batch in case["batches"].as_array().unwrap() {
        apply_batch(&store, batch, &mut command).await?;
    }
    Ok(store)
}

/// Failures by the path they differ at, so that one fault does not hide the others.
#[derive(Default)]
pub struct Failures {
    by_kind: BTreeMap<String, (usize, String)>,
    pub total: usize,
}

impl Failures {
    pub fn add(&mut self, case: usize, what: &str, difference: &str) {
        let place = difference.split(':').next().unwrap_or_default();
        let place: String = place.chars().filter(|c| !c.is_ascii_digit()).collect();
        let entry = self
            .by_kind
            .entry(format!("{what} {place}"))
            .or_insert_with(|| (0, format!("case {case}: {difference}")));
        entry.0 += 1;
        self.total += 1;
    }

    pub fn assert_none(&self) {
        let mut report = String::new();
        for (kind, (count, first)) in &self.by_kind {
            let first: String = first.chars().take(700).collect();
            report.push_str(&format!("\n== {kind} ({count})\n{first}\n"));
        }
        assert!(self.total == 0, "{} differences{report}", self.total);
    }
}
