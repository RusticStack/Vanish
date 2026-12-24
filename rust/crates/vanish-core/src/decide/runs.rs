//! Prepared runs, run output, checkpoint rollback and provider session detach. Package C.

mod prepared;
mod rollback;

use indexmap::IndexMap;
use serde_json::Value;
use vanish_contracts::{
    ChatAttachment, CheckpointScopeId, CommandId, NodeId, OrchestrationV2CheckpointScope,
    OrchestrationV2CheckpointScopeKind as ScopeKind, OrchestrationV2Command,
    OrchestrationV2CommandProviderSessionDetach, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionDetached, OrchestrationV2RunOutput,
    OrchestrationV2RunOutputSubmitted, OrchestrationV2RunStatus as RunStatus, ProviderThreadId,
    RunId, ThreadId,
};

use super::messages::is_active;
use super::{PlanBuilder, policy};
use crate::model::{Command, EffectRequest, Error, EventBody, IdRequest, ServerCommand};

const ROOT_CHECKPOINT_SCOPE_NAME: &str = "root";

/// A schema travels with the run to every client, and into the prompt of every turn that owes it.
const MAX_SCHEMA_CHARS: usize = 32_000;

/// Why a message cannot be asked for a result under this schema (`outputRequestProblem`).
pub fn output_request_problem(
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
    match command {
        Command::Client(command) => match command.as_ref() {
            OrchestrationV2Command::PreparedRunProgress(command) => {
                prepared::progress(plan, command)
            }
            OrchestrationV2Command::PreparedRunRelease(command) => prepared::release(plan, command),
            OrchestrationV2Command::PreparedRunFail(command) => prepared::fail(plan, command),
            OrchestrationV2Command::PreparedRunRetry(command) => prepared::retry(plan, command),
            OrchestrationV2Command::CheckpointRollback(command) => rollback::request(plan, command),
            OrchestrationV2Command::ProviderSessionDetach(command) => detach(plan, command),
            _ => Ok(()),
        },
        Command::Server(command) => match command.as_ref() {
            ServerCommand::RunOutputSubmit {
                command_id,
                thread_id,
                run_id,
                value,
            } => submit_output(plan, command_id, thread_id, run_id, value),
            ServerCommand::CheckpointRollbackFail {
                command_id,
                thread_id,
                request_id,
                message,
            } => rollback::fail(plan, command_id, thread_id, request_id, message),
            _ => Ok(()),
        },
    }
}

/// `provider-session.detach`.
fn detach(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandProviderSessionDetach,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let thread_id = &command.thread_id;
    if plan.thread(thread_id)?.is_none() {
        return Err(policy::thread_not_found(thread_id));
    }
    let Some(session) = view
        .provider_sessions(thread_id)?
        .iter()
        .find(|session| session.id == command.provider_session_id)
        .cloned()
    else {
        return Err(policy::refused(
            &command.command_id,
            "provider-session.detach",
            format!(
                "Provider session {} does not belong to thread {thread_id}.",
                command.provider_session_id
            ),
        ));
    };
    detach_session(
        plan,
        &command.command_id,
        &session,
        thread_id,
        command.reason.as_deref(),
    )
}

/// Takes a session from its thread, and closes it once that is stored.
pub(super) fn detach_session(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    session: &OrchestrationV2ProviderSession,
    thread_id: &ThreadId,
    reason: Option<&str>,
) -> Result<(), Error> {
    let meta = plan
        .meta(thread_id)?
        .driver(&session.driver)
        .instance(&session.provider_instance_id);
    let detached_at = plan.decision().now;
    plan.push(
        meta,
        EventBody::ProviderSessionDetached(Box::new(OrchestrationV2ProviderSessionDetached {
            provider_session_id: session.id.clone(),
            detached_at,
            reason: reason.map(str::to_owned),
        })),
    );
    plan.effect(
        format!("effect:{command_id}:provider-session.detach:{}", session.id),
        thread_id,
        EffectRequest::ProviderSessionDetach {
            provider_session_id: session.id.clone(),
            detail: reason.map(str::to_owned),
            revoke_mcp_credential: None,
            handoff_provider_thread: None,
            handoff_run_id: None,
        },
    );
    Ok(())
}

/// `run.output.submit`: the agent hands in the result its run was asked for.
fn submit_output(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    thread_id: &ThreadId,
    run_id: &RunId,
    value: &Value,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let refused = |cause: String| policy::refused(command_id, "run.output.submit", cause);
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    if thread.deleted_at.is_some() {
        return Err(refused(format!("Thread {thread_id} is deleted.")));
    }
    if thread.archived_at.is_some() {
        return Err(refused(format!("Thread {thread_id} is archived.")));
    }
    let Some(run) = view
        .run(thread_id, run_id)?
        .filter(|run| run.output_schema.is_some())
    else {
        return Err(refused(format!("Run {run_id} was not asked for a result.")));
    };
    // The service picks the active run, but the run can end before this command is its turn. A
    // turn that completed without its result still owes it, and a later turn may give it.
    let owes = run.status == RunStatus::Completed && run.output.is_none();
    if !is_active(&run) && !owes {
        return Err(refused(format!(
            "Run {run_id} is {} and takes no result.",
            run.status.as_str()
        )));
    }
    // A stopped run stays active until its provider settles; what it submits then is not kept.
    if view.stop_reached(thread_id, run_id)? {
        return Err(refused(format!(
            "Run {run_id} was stopped and takes no result."
        )));
    }
    let mut meta = plan
        .meta(thread_id)?
        .run(run_id)
        .instance(&run.provider_instance_id);
    meta.node_id = run.root_node_id.clone();
    plan.push(
        meta,
        EventBody::RunOutputSubmitted(Box::new(OrchestrationV2RunOutputSubmitted {
            run_id: run_id.clone(),
            output: OrchestrationV2RunOutput {
                value: value.clone(),
                submitted_at: now.to_string(),
            },
        })),
    );
    Ok(())
}
