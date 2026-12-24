//! Checklists and plans. A `plan` belongs to the turn; one with an id lives as long as the
//! session and stays in the turn it began in.

use std::collections::HashMap;

use serde_json::{Value, json};
use vanish_acp::{StepStatus, TodoStep};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ExecutionNodeKind as NodeKind,
    OrchestrationV2TurnItemStatus as Status,
};

use super::records::{Records, read};
use crate::ids::encoded;
use crate::model::{IdRequest, IdSource, Update};
use crate::sessions::bridge::{ItemPositions, Position};

/// The id of the one plan a turn has without naming it.
pub(super) const UNNAMED: &str = "legacy";

pub(super) enum Change {
    Steps(Vec<TodoStep>),
    Markdown(String),
    Removed,
}

/// The plan an update is about, and what became of it.
pub(super) fn parse(update: &Value) -> Option<(String, Change)> {
    match update["sessionUpdate"].as_str()? {
        "plan" => Some((
            UNNAMED.to_owned(),
            Change::Steps(steps(&update["entries"])?),
        )),
        "plan_update" => {
            let plan = &update["plan"];
            let id = named(&plan["planId"])?;
            let kind = plan["type"].as_str().unwrap_or_default();
            let change = match kind {
                "items" => steps(&plan["entries"]).map(Change::Steps),
                "markdown" => plan["content"]
                    .as_str()
                    .map(|text| Change::Markdown(text.to_owned())),
                "file" => plan["uri"]
                    .as_str()
                    .map(|uri| Change::Markdown(format!("Plan file: {uri}"))),
                _ => None,
            };
            let unsupported =
                || Change::Markdown(format!("[Unsupported ACP plan content: {kind}]"));
            Some((id, change.unwrap_or_else(unsupported)))
        }
        "plan_removed" => Some((named(&update["planId"])?, Change::Removed)),
        _ => None,
    }
}

fn named(id: &Value) -> Option<String> {
    let id = id.as_str()?.trim();
    (!id.is_empty()).then(|| id.to_owned())
}

fn steps(entries: &Value) -> Option<Vec<TodoStep>> {
    let steps = entries.as_array()?.iter().enumerate();
    Some(
        steps
            .filter_map(|(index, entry)| {
                let text = entry["content"].as_str()?.trim();
                Some(TodoStep {
                    text: if text.is_empty() {
                        format!("Step {}", index + 1)
                    } else {
                        text.to_owned()
                    },
                    status: match entry["status"].as_str() {
                        Some("completed") => StepStatus::Completed,
                        Some("in_progress" | "inProgress") => StepStatus::Running,
                        // A plan step has no such state, and it is no open work.
                        Some("cancelled") => return None,
                        _ => StepStatus::Pending,
                    },
                })
            })
            .collect(),
    )
}

pub(super) struct Plan {
    id: String,
    /// The turn it began in.
    records: Records,
    native_id: String,
    position: Position,
    /// The artifact as last written, but for its status.
    latest: Value,
}

pub(super) type Plans = HashMap<String, Plan>;

/// Writes a change. A plan nobody saw needs no removal.
pub(super) fn write(
    plans: &mut Plans,
    plan_id: &str,
    change: Change,
    turn: (&Records, &str, &mut ItemPositions),
    ids: &dyn IdSource,
    now: DateTimeUtc,
) -> Vec<Update> {
    let (records, native_turn_id, positions) = turn;
    if !plans.contains_key(plan_id) {
        if matches!(change, Change::Removed) {
            return Vec::new();
        }
        let native_id = format!("{native_turn_id}:plan:{}", encoded(plan_id));
        let plan = Plan {
            id: ids.allocate(IdRequest::Plan {
                thread_id: &records.scope.thread_id,
                run_id: records.scope.run_id.as_ref(),
                driver: &records.scope.driver,
            }),
            records: records.clone(),
            position: positions.get(&native_id, now),
            native_id,
            latest: Value::Null,
        };
        plans.insert(plan_id.to_owned(), plan);
    }
    let Some(plan) = plans.get_mut(plan_id) else {
        return Vec::new();
    };
    let status = match change {
        Change::Removed => "superseded",
        Change::Steps(steps) => {
            let done = !steps.is_empty()
                && steps
                    .iter()
                    .all(|step| step.status == StepStatus::Completed);
            plan.latest = json!({
                "kind": "todo_list",
                "steps": steps.iter().enumerate().map(|(index, step)| json!({
                    "id": format!("acp-step-{}", index + 1),
                    "text": step.text,
                    "status": match step.status {
                        StepStatus::Pending => "pending",
                        StepStatus::Running => "running",
                        StepStatus::Completed => "completed",
                    },
                })).collect::<Vec<_>>(),
            });
            if done { "completed" } else { "active" }
        }
        Change::Markdown(markdown) => {
            plan.latest = json!({ "kind": "proposed_plan", "markdown": markdown });
            "active"
        }
    };
    plan.updates(status, now)
}

impl Plan {
    fn updates(&self, status: &str, now: DateTimeUtc) -> Vec<Update> {
        let scope = &self.records.scope;
        let node_id = self.records.node_id(&self.native_id);
        let native = self.records.weak(&self.native_id);
        let done = status != "active";
        let item_status = if done {
            Status::Completed
        } else {
            Status::Running
        };
        let list = self.latest["kind"] == "todo_list";
        let node = scope.node(
            node_id.clone(),
            if list {
                NodeKind::TodoList
            } else {
                NodeKind::Plan
            },
            item_status,
            native.clone(),
            self.position.started_at,
            now,
        );
        let mut artifact = self.latest.clone();
        artifact["id"] = json!(self.id);
        artifact["threadId"] = json!(scope.thread_id);
        artifact["runId"] = json!(scope.run_id);
        artifact["nodeId"] = json!(node_id);
        artifact["status"] = json!(status);
        let mut item = json!({
            "id": self.records.item_id(&self.native_id),
            "threadId": scope.thread_id,
            "runId": scope.run_id,
            "nodeId": node_id,
            "providerThreadId": scope.provider_thread_id,
            "providerTurnId": scope.provider_turn_id,
            "nativeItemRef": native,
            "parentItemId": null,
            "ordinal": self.position.ordinal,
            "status": item_status,
            "title": null,
            "startedAt": self.position.started_at,
            "completedAt": done.then_some(now),
            "updatedAt": now,
            "type": self.latest["kind"],
            "planId": self.id,
        });
        if list {
            item["steps"] = self.latest["steps"].clone();
        } else {
            item["markdown"] = self.latest["markdown"].clone();
            item["streaming"] = json!(!done);
        }
        let plan = read(artifact).map(|plan| Update::PlanUpdated {
            driver: scope.driver.clone(),
            plan: Box::new(plan),
        });
        let item = read(item).map(|item| scope.item_update(item));
        std::iter::once(scope.node_update(node))
            .chain(plan)
            .chain(item)
            .collect()
    }
}
