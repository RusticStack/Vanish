//! Prepared runs, run output, checkpoint rollback and provider session detach. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use indexmap::IndexMap;
use serde_json::Value;
use vanish_contracts::{
    ChatAttachment, CheckpointScopeId, NodeId, OrchestrationV2CheckpointScope,
    OrchestrationV2CheckpointScopeKind as ScopeKind, ProviderThreadId, RunId, ThreadId,
};

use super::{PlanBuilder, policy};
use crate::model::{Command, Error, IdRequest};

const ROOT_CHECKPOINT_SCOPE_NAME: &str = "root";

/// A schema travels with the run to every client, and into the prompt of every turn that owes it.
const MAX_SCHEMA_CHARS: usize = 32_000;

/// Why a message cannot be asked for a result under this schema (`outputRequestProblem`).
pub(super) fn output_request_problem(
    schema: &IndexMap<String, Value>,
    text: &str,
    attachments: &[ChatAttachment],
) -> Option<String> {
    let text = text.trim();
    if attachments.is_empty()
        && text.starts_with('/')
        && (text.eq_ignore_ascii_case("/compact")
            || text.eq_ignore_ascii_case("/logout")
            || policy::parse_goal_command(text, attachments).is_some())
    {
        return Some("A command cannot be asked for a result. Ask for it in a message.".to_owned());
    }
    let written = serde_json::to_string(schema).unwrap_or_default();
    if written.encode_utf16().count() > MAX_SCHEMA_CHARS {
        return Some(format!(
            "The output schema is larger than {MAX_SCHEMA_CHARS} characters."
        ));
    }
    let root = Value::Object(schema.clone().into_iter().collect());
    (!usable_schema(&root, &root, 0))
        .then(|| "The output schema is not a usable JSON Schema.".to_owned())
}

/// Known `type` names, and no `$ref` that leads back to itself without reading a property or an
/// element first, which no value could ever satisfy.
fn usable_schema(root: &Value, schema: &Value, hops: usize) -> bool {
    let Some(object) = schema.as_object() else {
        return schema.is_boolean();
    };
    let known = |name: &Value| {
        matches!(
            name.as_str(),
            Some("object" | "array" | "string" | "number" | "integer" | "boolean" | "null")
        )
    };
    match object.get("type") {
        Some(Value::Array(names)) if !names.iter().all(known) => return false,
        Some(name @ Value::String(_)) if !known(name) => return false,
        _ => {}
    }
    if let Some(reference) = object.get("$ref") {
        let target = reference
            .as_str()
            .and_then(|reference| reference.strip_prefix('#'))
            .and_then(|pointer| root.pointer(pointer));
        // More hops than a schema of this size has places to go is a loop.
        return hops < 64 && target.is_some_and(|target| usable_schema(root, target, hops + 1));
    }
    let branches = ["anyOf", "oneOf", "allOf"]
        .iter()
        .filter_map(|key| object.get(*key).and_then(Value::as_array))
        .flatten();
    if !branches
        .into_iter()
        .all(|branch| usable_schema(root, branch, hops))
    {
        return false;
    }
    let properties = object
        .get("properties")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|properties| properties.values());
    let items = object.get("items").filter(|items| !items.is_array());
    // Below a property or an element a reference may recurse.
    properties
        .chain(items)
        .all(|child| child.get("$ref").is_some() || usable_schema(root, child, hops))
}

/// The checkpoint scope of a run's root turn.
pub fn root_run_scope(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
    root_node_id: &NodeId,
    provider_thread_id: &ProviderThreadId,
    cwd: String,
) -> OrchestrationV2CheckpointScope {
    let id = plan.allocate(IdRequest::CheckpointScope {
        thread_id,
        name: ROOT_CHECKPOINT_SCOPE_NAME,
    });
    #[allow(clippy::expect_used)]
    let id = CheckpointScopeId::new(id).expect("an allocated id is not empty");
    OrchestrationV2CheckpointScope {
        id,
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: root_node_id.clone(),
        parent_scope_id: None,
        provider_thread_id: Some(provider_thread_id.clone()),
        kind: ScopeKind::RootRun,
        ordinal_within_parent: 0,
        advances_app_run_count: true,
        cwd,
        label: None,
        repository_path: None,
        created_at: plan.decision().now,
    }
}

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package C")
}
