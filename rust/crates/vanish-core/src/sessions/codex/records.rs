//! What a session sends Codex: the thread's configuration and the options of each turn.

use serde_json::{Map, Value, json};
use vanish_codex::{Access, Input, Mode, Permissions, ThreadOptions, Trigger, TurnOptions};
use vanish_contracts::{
    ModelSelection, OrchestrationV2AppThread, ProviderInteractionMode, ProviderOptionDescriptor,
    ProviderOptionSelectionValue, RuntimeMode, ServerProviderModel,
};

use super::config::{ServerNames, thread_config};
use crate::model::{RuntimePolicy, TurnInput};
use crate::sessions::instructions::{
    BROWSER_TOOL_INSTRUCTIONS, DEVICE_TOOL_INSTRUCTIONS, Orchestration, Runtime,
    orchestration_sections, runtime_instructions, workspace_instructions,
};
use crate::sessions::mcp::McpSession;

/// A thread another agent delegated: no one types in it.
pub(super) fn is_delegated(thread: &OrchestrationV2AppThread) -> bool {
    let lineage = serde_json::to_value(&thread.lineage).unwrap_or_default();
    lineage["relationshipToParent"] == "subagent" || thread.delegated_from.is_some()
}

fn option<'a>(selection: &'a ModelSelection, id: &str) -> Option<&'a ProviderOptionSelectionValue> {
    selection
        .options
        .as_ref()?
        .0
        .iter()
        .find(|option| option.id == id)
        .map(|option| &option.value)
}

fn text_option<'a>(selection: &'a ModelSelection, id: &str) -> Option<&'a str> {
    match option(selection, id)? {
        ProviderOptionSelectionValue::Text(text) => Some(text.trim()).filter(|t| !t.is_empty()),
        _ => None,
    }
}

/// The default of a model's select option.
fn current_value<'a>(
    models: &'a [ServerProviderModel],
    model: &str,
    id: &str,
) -> Option<Option<&'a str>> {
    let descriptors = models
        .iter()
        .find(|candidate| candidate.slug == model)?
        .capabilities
        .as_ref()?
        .option_descriptors
        .as_ref()?;
    descriptors.iter().find_map(|descriptor| match descriptor {
        ProviderOptionDescriptor::Select(select) if select.id == id => {
            Some(select.current_value.as_deref())
        }
        _ => None,
    })
}

/// Without an explicit effort Codex takes the one of its config, which the model may reject.
pub(super) fn reasoning_effort(
    models: &[ServerProviderModel],
    selection: &ModelSelection,
) -> Option<String> {
    text_option(selection, "reasoningEffort")
        .or_else(|| current_value(models, &selection.model, "reasoningEffort").flatten())
        // Codex's own default for this family is too low to use.
        .or_else(|| {
            selection
                .model
                .starts_with("gpt-6-astra")
                .then_some("medium")
        })
        .map(str::to_owned)
}

pub(super) fn service_tier(selection: &ModelSelection) -> Option<String> {
    text_option(selection, "serviceTier")
        .map(str::to_owned)
        .or_else(|| {
            matches!(
                option(selection, "fastMode"),
                Some(ProviderOptionSelectionValue::Flag(true))
            )
            .then(|| "fast".to_owned())
        })
}

/// Keeps the tier a steer applied, for the turn that retries.
pub(super) fn set_service_tier(selection: &mut ModelSelection, tier: &str) {
    let mut value = serde_json::to_value(&*selection).unwrap_or_default();
    let mut options: Vec<Value> = value["options"].as_array().cloned().unwrap_or_default();
    options.retain(|option| option["id"] != "serviceTier");
    options.push(json!({ "id": "serviceTier", "value": tier }));
    value["options"] = options.into();
    if let Ok(changed) = serde_json::from_value(value) {
        *selection = changed;
    }
}

/// Only a model that offers Cyber Access gets a program.
fn cyber_access_program(
    models: &[ServerProviderModel],
    selection: &ModelSelection,
) -> Option<String> {
    let default = current_value(models, &selection.model, "cyberAccessProgram")?;
    text_option(selection, "cyberAccessProgram")
        .into_iter()
        .chain(default)
        .find(|program| !program.is_empty())
        .map(str::to_owned)
}

pub(super) fn permissions(policy: &RuntimePolicy) -> Permissions {
    let mut permissions = Permissions::new(match policy.runtime_mode {
        RuntimeMode::ApprovalRequired => Access::ApprovalRequired,
        RuntimeMode::AutoAcceptEdits => Access::AutoAcceptEdits,
        RuntimeMode::Auto => Access::Auto,
        RuntimeMode::FullAccess => Access::FullAccess,
    });
    permissions
        .approval_policy
        .clone_from(&policy.approval_policy);
    permissions
        .sandbox_policy
        .clone_from(&policy.sandbox_policy);
    permissions.extra_roots = policy
        .workspace
        .as_ref()
        .and_then(|workspace| workspace["extraRoots"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    permissions
}

/// What a thread is loaded with.
pub(super) struct Load<'a> {
    pub thread_id: Option<&'a str>,
    pub mcp: Option<&'a McpSession>,
    pub names: &'a ServerNames,
    pub policy: Option<&'a RuntimePolicy>,
    pub selection: Option<&'a ModelSelection>,
    pub models: &'a [ServerProviderModel],
    pub background_compaction: bool,
}

pub(super) fn thread_options(load: Load<'_>) -> ThreadOptions {
    ThreadOptions {
        cwd: load.policy.and_then(|policy| policy.cwd.clone()),
        model: load.selection.map(|selection| selection.model.clone()),
        reasoning_effort: load
            .selection
            .and_then(|selection| reasoning_effort(load.models, selection)),
        background_compaction: load.background_compaction,
        auto_compact_limit_set: !load.names.default_compact_limit,
        config: thread_config(load.thread_id, load.mcp, load.names, load.policy),
        load_permissions: None,
        thread_source: None,
    }
}

/// Retries and resumes can reuse a message without a new submission.
fn trigger(input: &TurnInput) -> Option<Trigger> {
    if input.resume || input.restart_continuation_of_run_id.is_some() {
        return None;
    }
    let origin = serde_json::to_value(&input.message.origin).unwrap_or_default();
    // A task inherits its author's identity, also on manual and webhook runs.
    if origin
        .get("scheduledTaskId")
        .is_some_and(|id| !id.is_null())
    {
        return Some(Trigger::Automation);
    }
    let by = origin["createdBy"].as_str();
    let source = origin["creationSource"].as_str();
    match (by, source) {
        (Some("agent"), _)
            if source == Some("mcp")
                || origin.get("senderThreadId").is_some_and(|id| !id.is_null()) =>
        {
            Some(Trigger::Agent)
        }
        // T3's own notifications, such as pull request updates and delegated results.
        (Some("agent"), Some("server")) => Some(Trigger::Automation),
        (Some("user"), Some("web" | "mobile")) => Some(Trigger::User),
        _ => None,
    }
}

/// The context sent beside a turn's prompt, outside the collaboration mode: a model catalogue's
/// mode text replaces the client's developer instructions.
fn additional_context(
    input: &TurnInput,
    mcp: Option<&McpSession>,
    effort: Option<&str>,
    sharing: bool,
) -> Option<Map<String, Value>> {
    let application = |value: String| json!({ "kind": "application", "value": value });
    let mut context = Map::new();
    if let Some(mcp) = mcp {
        let sections = orchestration_sections(Orchestration {
            // A shared ChatGPT plan has no native subagents.
            native_subagents: !sharing,
            theme_routing: true,
            widget_routing: mcp.home_widgets,
        });
        for (index, section) in sections.into_iter().enumerate() {
            // Numbered keys: Codex writes entries in key order.
            let key = format!("t3_code_orchestration_{:02}", index + 1);
            context.insert(key, application(section));
        }
        let runtime = runtime_instructions(Runtime {
            harness: "Codex",
            model: Some(&input.model_selection.model),
            model_name: None,
            reasoning_effort: effort,
            without_pull_request_linking: false,
            policy: None,
        });
        context.insert("t3_code_runtime".to_owned(), application(runtime));
        // Instructions for missing tools would steer the model away from what it has.
        let tools: Vec<&str> = [
            mcp.browser_tools.then_some(BROWSER_TOOL_INSTRUCTIONS),
            mcp.device_tools.then_some(DEVICE_TOOL_INSTRUCTIONS),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !tools.is_empty() {
            context.insert("t3_code_tools".to_owned(), application(tools.join("\n\n")));
        }
    }
    // Its own entry, so the folder list reaches the model without T3's tools too.
    let workspace = workspace_instructions(&input.runtime_policy);
    if !workspace.is_empty() {
        context.insert("t3_code_workspace".to_owned(), application(workspace));
    }
    // App context written through MCP is quoted user input, not instructions.
    for note in &input.app_context {
        context.insert(
            note.key.clone(),
            json!({ "kind": "untrusted", "value": note.text }),
        );
    }
    (!context.is_empty()).then_some(context)
}

/// What `turn/start` needs besides the input, and the context to restore after a compaction.
pub(super) struct Turn {
    pub options: TurnOptions,
    pub context: Option<Map<String, Value>>,
}

pub(super) fn turn(
    native_thread_id: &str,
    input: &TurnInput,
    items: Vec<Input>,
    models: &[ServerProviderModel],
    mcp: Option<&McpSession>,
    reasoning_summary: Option<String>,
    sharing: bool,
) -> Turn {
    let selection = &input.model_selection;
    let policy = &input.runtime_policy;
    let effort = reasoning_effort(models, selection);
    let context = additional_context(input, mcp, effort.as_deref(), sharing);
    let has_prompt = !items.is_empty();
    let mut options = TurnOptions::new(
        native_thread_id,
        selection.model.clone(),
        permissions(policy),
        items,
    );
    options.cwd.clone_from(&policy.cwd);
    options.mode = match policy.interaction_mode {
        ProviderInteractionMode::Plan => Mode::Plan,
        ProviderInteractionMode::Default => Mode::Default,
    };
    options.reasoning_effort = effort;
    // A shared ChatGPT plan rejects service tiers.
    options.service_tier = service_tier(selection).filter(|_| !sharing);
    options.cyber_access_program = cyber_access_program(models, selection);
    options.reasoning_summary = reasoning_summary;
    options.additional_context = context.clone().map(Value::Object);
    options.trigger = trigger(input).filter(|_| has_prompt);
    // Retries and continuations resend no prompt, so they carry no steers to confirm.
    if has_prompt && !input.message.carried_steer_message_ids.is_empty() {
        options.message_id = Some(input.message.message_id.as_str().to_owned());
    }
    Turn { options, context }
}

/// Whether the model takes audio as input.
pub(super) fn takes_audio(models: &[ServerProviderModel], model: &str) -> bool {
    models
        .iter()
        .any(|candidate| candidate.slug == model && candidate.supports_audio_input == Some(true))
}
