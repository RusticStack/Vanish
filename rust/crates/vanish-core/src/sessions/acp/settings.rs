//! How a session is opened, and the requests that give it the model, options and mode of a turn.

use std::collections::HashSet;
use std::path::PathBuf;

use serde_json::{Value, json};
use vanish_acp::{
    OwnMcpTools, SessionInfo, SessionOptions, configured_mcp_servers, select_values, session_modes,
};
use vanish_contracts::{
    McpServerTransport, McpServerVariable, ModelSelection, ProviderInteractionMode,
    ProviderOptionSelectionValue, RuntimeMode,
};

use super::Shared;
use crate::model::{OptionChange, RuntimePolicy};
use crate::sessions::instructions::PULL_REQUEST_LINKING_INSTRUCTIONS;
use crate::sessions::mcp::{BRIDGE_ARGUMENTS, McpSession, PROXY, Reach};
use crate::sessions::presentation::vanish_tools;

/// Our own MCP server, as the agent sees it.
pub(super) const OWN_SERVER: &str = "vanish";
/// Asks our MCP server to declare few tools and let the agent search for the rest.
const EXPOSURE: (&str, &str) = ("x-vanish-tool-exposure", "deferred-proxy");
/// The model of an account that chooses for itself.
const ACCOUNT_DEFAULT: &str = "antigravity-default";
/// The mode a user picked, as the clients know it.
const SESSION_MODE: &str = "_vanish/session-mode";
/// An empty value, which the clients cannot send as it is.
const EMPTY: &str = "_vanish/empty";

/// Which conversation a new agent process opens.
pub(super) enum Source {
    New,
    Resume(String),
    /// A copy of it: another program may be writing to the original.
    Fork(String),
}

/// Whether the session's system prompt can carry instructions of ours.
pub(super) fn carries_system_prompt(info: &SessionInfo) -> bool {
    info.agent["agentCapabilities"]["_meta"]["antigravity"]["systemPrompt"]["append"] == true
}

pub(super) fn policy(shared: &Shared, policy: &RuntimePolicy) -> vanish_acp::RuntimePolicy {
    vanish_acp::RuntimePolicy {
        runtime_mode: match policy.runtime_mode {
            RuntimeMode::ApprovalRequired => vanish_acp::RuntimeMode::ApprovalRequired,
            RuntimeMode::AutoAcceptEdits => vanish_acp::RuntimeMode::AutoAcceptEdits,
            RuntimeMode::Auto => vanish_acp::RuntimeMode::Auto,
            RuntimeMode::FullAccess => vanish_acp::RuntimeMode::FullAccess,
        },
        cwd: policy.cwd.as_ref().map(PathBuf::from),
        extra_roots: policy
            .workspace
            .as_ref()
            .and_then(|workspace| workspace["extraRoots"].as_array())
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect(),
        own_files: shared.config.launch.own_files.clone(),
    }
}

pub(super) fn session_options(
    shared: &Shared,
    runtime: &RuntimePolicy,
    mcp: Option<&McpSession>,
    source: Source,
) -> SessionOptions {
    let mut launch = shared.config.launch.clone();
    for (name, value) in &runtime.environment {
        launch.env.insert(name.into(), value.expose().into());
    }
    let cwd = match &runtime.cwd {
        Some(cwd) => PathBuf::from(cwd),
        None => std::env::current_dir().unwrap_or_default(),
    };
    let mut options = SessionOptions::new(launch, cwd);
    options.cli = shared.cli();
    options.client_terminal = options.cli == Some(vanish_acp::Cli::Devin);
    match source {
        Source::New => {}
        Source::Resume(session) => options.resume = Some(session),
        Source::Fork(session) => options.fork = Some(session),
    }
    options.policy = policy(shared, runtime);
    options.read_roots = vec![shared.host.attachments_dir()];
    options.system_prompt_append = Some(PULL_REQUEST_LINKING_INSTRUCTIONS.to_owned());
    if let Some(mcp) = mcp {
        let configured = if shared.cli().is_some() {
            HashSet::new()
        } else {
            configured_mcp_servers(&options.launch)
        };
        options.mcp_servers = mcp_servers(mcp, &configured);
        options.own_mcp_tools = Some(OwnMcpTools {
            server: OWN_SERVER.to_owned(),
            tools: vanish_tools().map(str::to_owned).collect(),
        });
    }
    options
}

fn pairs(variables: &[McpServerVariable]) -> Vec<Value> {
    variables
        .iter()
        .map(|variable| json!({"name": variable.name, "value": variable.value}))
        .collect()
}

/// Our server and those of the user, without the `configured` ones the agent starts by itself.
fn mcp_servers(mcp: &McpSession, configured: &HashSet<String>) -> Vec<Value> {
    let named = |name: &str, value: &str| json!({ "name": name, "value": value });
    let own = match &mcp.reach {
        Reach::Http(url) => {
            let mut headers = vec![
                named("Authorization", mcp.authorization.expose()),
                named(EXPOSURE.0, EXPOSURE.1),
            ];
            headers.extend(mcp.headers.iter().map(|(name, value)| named(name, value)));
            json!({ "type": "http", "name": OWN_SERVER, "url": url, "headers": headers })
        }
        Reach::Bridge { program, socket } => json!({
            "name": OWN_SERVER,
            "command": program,
            "args": BRIDGE_ARGUMENTS,
            "env": mcp
                .bridge_environment(socket, Some(PROXY))
                .iter()
                .map(|(name, value)| named(name, value))
                .collect::<Vec<Value>>(),
        }),
    };
    let missing = mcp
        .servers
        .iter()
        .filter(|server| !configured.contains(server.name.as_str()));
    let users = missing.map(|server| match &server.transport {
        McpServerTransport::Stdio(stdio) => json!({
            "name": server.name,
            "command": stdio.command,
            "args": stdio.args,
            "env": pairs(&stdio.env),
        }),
        McpServerTransport::Http(http) => json!({
            "type": "http",
            "name": server.name,
            "url": http.url,
            "headers": pairs(&http.headers),
        }),
    });
    std::iter::once(own).chain(users).collect()
}

/// A change of the session, as the request that makes it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Setting {
    pub method: &'static str,
    pub params: Value,
}

fn set_option(info: &SessionInfo, id: &Value, value: Value) -> Setting {
    let kind = value.is_boolean().then_some("boolean");
    let mut params = json!({
        "sessionId": info.session_id,
        "configId": id,
        "value": value,
    });
    if let Some(kind) = kind {
        params["type"] = kind.into();
    }
    Setting {
        method: "session/set_config_option",
        params,
    }
}

/// The request for the model of `selection`; `None` when the session runs on it. The error is the
/// text for a model the account does not have.
pub(super) fn model(
    info: &SessionInfo,
    selection: &ModelSelection,
    default_model: Option<&str>,
) -> Result<Option<Setting>, String> {
    let models = info.models();
    let listed = |id: &str| models.iter().any(|model| model.id == id);
    let requested = selection.model.trim();
    let wanted =
        if requested.is_empty() || matches!(requested, ACCOUNT_DEFAULT | vanish_acp::CLI_DEFAULT) {
            match default_model.filter(|model| listed(model)) {
                Some(model) => model,
                None => return Ok(None),
            }
        } else {
            requested
        };
    let option = info.option("model");
    // Older chats name a model with its effort, which the list has as an option of its own.
    let family = models
        .iter()
        .any(|model| wanted.starts_with(&format!("{}-", model.id)));
    let Some(option) = option.filter(|_| listed(wanted) || family) else {
        return Err(format!(
            "Model '{wanted}' is unavailable for this account. Select an \
             available model."
        ));
    };
    Ok((option["currentValue"] != wanted).then(|| set_option(info, &option["id"], wanted.into())))
}

/// What a refused model is reported as.
pub(super) fn refused_model(model: &str) -> String {
    format!(
        "The agent did not accept the model \"{model}\". Choose another model for this provider, \
         then retry."
    )
}

/// The user's picks as `(option id, value)`.
fn picks(selection: &ModelSelection) -> impl Iterator<Item = (&str, Value)> {
    selection
        .options
        .iter()
        .flat_map(|options| &options.0)
        .map(|pick| {
            let value = match &pick.value {
                ProviderOptionSelectionValue::Flag(flag) => Value::from(*flag),
                ProviderOptionSelectionValue::Text(text) if text == EMPTY => "".into(),
                ProviderOptionSelectionValue::Text(text) => text.as_str().into(),
            };
            (pick.id.as_str(), value)
        })
}

/// The requests for the other options of `selection`. What this model does not offer is left out.
pub(super) fn options(info: &SessionInfo, selection: &ModelSelection) -> Vec<Setting> {
    let (mode_option, _) = info.current_mode();
    let offered = info.config_options.as_array();
    picks(selection)
        .filter(|(id, _)| *id != SESSION_MODE && Some(*id) != mode_option)
        .filter_map(|(id, value)| {
            let option = offered?.iter().find(|option| option["id"] == id)?;
            let listed = option["type"] != "select"
                || value
                    .as_str()
                    .is_some_and(|value| select_values(option).any(|(known, _)| known == value));
            (listed && option["currentValue"] != value)
                .then(|| set_option(info, &option["id"], value))
        })
        .collect()
}

/// The runtime mode that lets the agent do as much without asking as this session mode.
fn runtime_mode(session_mode: &str) -> Option<vanish_acp::RuntimeMode> {
    use vanish_acp::RuntimeMode::{ApprovalRequired, Auto, AutoAcceptEdits, FullAccess};
    match session_mode {
        "default" | "ask" | "plan" => Some(ApprovalRequired),
        "accept-edits" | "auto_edit" => Some(AutoAcceptEdits),
        "auto" | "smart" => Some(Auto),
        "yolo" | "bypass" => Some(FullAccess),
        _ => None,
    }
}

fn freedom(mode: vanish_acp::RuntimeMode) -> u8 {
    match mode {
        vanish_acp::RuntimeMode::ApprovalRequired => 0,
        vanish_acp::RuntimeMode::AutoAcceptEdits => 1,
        vanish_acp::RuntimeMode::Auto => 2,
        vanish_acp::RuntimeMode::FullAccess => 3,
    }
}

fn plans(mode: &str) -> bool {
    let name = mode.rsplit_once('#').map_or(mode, |(_, name)| name);
    matches!(name, "plan" | "architect")
}

/// The request for the mode: planning, else the user's pick unless it allows more than the
/// thread does, else the one of the runtime mode.
pub(super) fn mode(
    info: &SessionInfo,
    selection: &ModelSelection,
    policy: &vanish_acp::RuntimePolicy,
    interaction: ProviderInteractionMode,
) -> Option<Setting> {
    let available = info.mode_ids();
    let (mode_option, _) = info.current_mode();
    let plan = (interaction == ProviderInteractionMode::Plan)
        .then(|| available.iter().copied().find(|mode| plans(mode)))
        .flatten()
        .map(str::to_owned);
    let picked = || {
        picks(selection)
            .find(|(id, _)| *id == SESSION_MODE || Some(*id) == mode_option)
            .and_then(|(_, value)| value.as_str().map(str::to_owned))
            .filter(|mode| available.contains(&mode.as_str()))
            .filter(|mode| {
                runtime_mode(mode).is_some_and(|mode| freedom(mode) <= freedom(policy.runtime_mode))
            })
    };
    let (method, params) = match plan.or_else(picked) {
        Some(wanted) => info.mode_request(&[&wanted])?,
        None => info.mode_request(session_modes(policy.runtime_mode))?,
    };
    Some(Setting { method, params })
}

pub(super) fn refused_option(id: &str) -> String {
    format!(
        "The agent did not confirm the option '{id}'. Check the model settings and try again. No prompt was sent."
    )
}

/// Changing the model or mode can also replace a model's choices.
pub(super) fn check_cli_selection(
    info: &SessionInfo,
    selection: &ModelSelection,
) -> Result<(), String> {
    let model = selection.model.trim();
    if !matches!(model, "" | vanish_acp::CLI_DEFAULT) && info.current_model() != Some(model) {
        return Err(refused_model(model));
    }
    for (id, value) in picks(selection) {
        let option = info
            .config_options
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["id"] == id);
        if !option.is_some_and(|option| {
            !matches!(option["category"].as_str(), Some("model" | "mode"))
                && option["currentValue"] == value
                && match option["type"].as_str() {
                    Some("boolean") => value.is_boolean(),
                    Some("select") => select_values(option).any(|(known, _)| value == known),
                    _ => false,
                }
        }) {
            return Err(refused_option(id));
        }
    }
    Ok(())
}

/// The CLI's own default can allow edits. Do not send a prompt if a restricted
/// turn would inherit it or the agent ignored a request to change modes.
pub(super) fn check_cli_mode(
    cli: vanish_acp::Cli,
    info: &SessionInfo,
    policy: &vanish_acp::RuntimePolicy,
    interaction: ProviderInteractionMode,
) -> Result<(), String> {
    let current = info.current_mode().1;
    let allowed = if cli == vanish_acp::Cli::Grok {
        // Grok takes permission flags when the session opens, not as a mode option.
        policy.runtime_mode == vanish_acp::RuntimeMode::ApprovalRequired
            && interaction == ProviderInteractionMode::Default
            && matches!(current, None | Some("ask" | "default"))
    } else if interaction == ProviderInteractionMode::Plan {
        current.is_some_and(plans)
    } else {
        matches!(current, Some("ask" | "accept-edits" | "bypass" | "smart"))
            && current
                .and_then(runtime_mode)
                .is_some_and(|actual| freedom(actual) <= freedom(policy.runtime_mode))
    };
    if allowed {
        Ok(())
    } else {
        Err("The agent did not confirm the requested permissions. No prompt was sent.".to_owned())
    }
}

/// Whether the agent may decide itself what to ask: with full access, or while it reviews its own
/// calls, which not every account can.
pub(super) fn decides_itself(info: &SessionInfo, policy: &vanish_acp::RuntimePolicy) -> bool {
    let offered = info.mode_ids();
    let reviews = session_modes(policy.runtime_mode)
        .iter()
        .any(|mode| offered.contains(mode));
    !policy.holds_back() && (policy.runtime_mode != vanish_acp::RuntimeMode::Auto || reviews)
}

/// What a request of [`Setting`] changed.
pub(super) fn applied(info: &mut SessionInfo, setting: &Setting, result: &Value) {
    if result["configOptions"].is_array() {
        info.config_options = result["configOptions"].clone();
    } else if setting.method == "session/set_mode"
        && let Some(modes) = info.modes.as_object_mut()
    {
        modes.insert("currentModeId".into(), setting.params["modeId"].clone());
    } else if let Some(option) = info
        .config_options
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|option| option["id"] == setting.params["configId"])
    {
        option["currentValue"] = setting.params["value"].clone();
    }
}

/// The mode the agent changed itself since `configured`, when the user has a pick for it.
pub(super) fn mode_change(
    info: &SessionInfo,
    selection: &ModelSelection,
    configured: Option<&str>,
) -> Option<OptionChange> {
    let (mode_option, current) = info.current_mode();
    let current = current?;
    let (id, from) = picks(selection).find(|(id, _)| {
        Some(*id) == mode_option || (mode_option.is_none() && *id == SESSION_MODE)
    })?;
    let from = from.as_str()?;
    (Some(current) != configured && current != from).then(|| OptionChange {
        id: id.to_owned(),
        from: from.to_owned(),
        to: current.to_owned(),
    })
}

/// The model the agent switched to itself, when it offered the one the user picked.
pub(super) fn model_change(
    info: &SessionInfo,
    selection: &ModelSelection,
) -> Option<crate::model::ModelChange> {
    let current = info.current_model().filter(|model| !model.is_empty())?;
    let offered = info
        .models()
        .iter()
        .any(|model| model.id == selection.model);
    (offered && current != selection.model).then(|| crate::model::ModelChange {
        from: selection.model.clone(),
        to: current.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> SessionInfo {
        SessionInfo {
            session_id: "s1".into(),
            config_options: json!([
                {"id": "model", "category": "model", "type": "select", "currentValue": "a",
                 "options": [{"value": "a", "name": "A"}, {"value": "b", "name": "B"}]},
                {"id": "effort", "category": "thought_level", "type": "select",
                 "currentValue": "low",
                 "options": [{"value": "low", "name": "Low"}, {"value": "high", "name": "High"}]},
            ]),
            modes: json!({"currentModeId": "default", "availableModes": [
                {"id": "default"}, {"id": "auto_edit"}, {"id": "plan"}, {"id": "yolo"}]}),
            ..SessionInfo::default()
        }
    }

    fn selection(model: &str, options: Value) -> ModelSelection {
        serde_json::from_value(
            json!({"instanceId": "antigravity", "model": model, "options": options}),
        )
        .unwrap()
    }

    #[test]
    fn an_acp_chat_must_leave_the_vendors_edit_mode_before_an_approval_turn() {
        let mut info = info();
        info.config_options = json!([{
            "id": "mode", "category": "mode", "type": "select", "currentValue": "accept-edits",
            "options": [{"value":"ask"}, {"value":"accept-edits"}, {"value":"bypass"}]
        }]);
        let request = mode(
            &info,
            &selection("a", json!([])),
            &vanish_acp::RuntimePolicy::default(),
            ProviderInteractionMode::Default,
        )
        .expect("a restricted turn must request Ask");
        assert_eq!(request.params["value"], "ask");
        assert_eq!(request.method, "session/set_config_option");
        let verify = |info: &SessionInfo| {
            check_cli_mode(
                vanish_acp::Cli::Devin,
                info,
                &vanish_acp::RuntimePolicy::default(),
                ProviderInteractionMode::Default,
            )
        };
        assert!(verify(&info).is_err());
        assert!(verify(&SessionInfo::default()).is_err());
        let mut confirmed = info.config_options.clone();
        confirmed[0]["currentValue"] = json!("ask");
        applied(&mut info, &request, &json!({"configOptions":confirmed}));
        assert_eq!(verify(&info), Ok(()));
        assert!(
            check_cli_mode(
                vanish_acp::Cli::Devin,
                &info,
                &vanish_acp::RuntimePolicy::default(),
                ProviderInteractionMode::Plan
            )
            .is_err()
        );
        assert_eq!(info.current_mode().1, Some("ask"));
        info.apply(&json!({"sessionUpdate":"current_mode_update","currentModeId":"accept-edits"}));
        assert!(verify(&info).is_err());
    }

    #[test]
    fn cli_checks_the_last_confirmed_model_and_choices_before_sending() {
        let mut info = info();
        let wanted = selection("a", json!([{"id":"effort", "value":"low"}]));
        assert_eq!(check_cli_selection(&info, &wanted), Ok(()));
        assert!(check_cli_selection(&info, &selection("b", json!([]))).is_err());
        assert!(
            check_cli_selection(&info, &selection("a", json!([{"id":"gone","value":"low"}])))
                .is_err()
        );
        info.config_options[1]["currentValue"] = json!("high");
        assert!(check_cli_selection(&info, &wanted).is_err());
        info.config_options[1]["currentValue"] = json!("low");
        info.config_options[1]["options"] = json!([]);
        assert!(check_cli_selection(&info, &wanted).is_err());
    }

    #[test]
    fn only_what_differs_is_requested() {
        let info = info();
        let same = selection("a", json!([{"id": "effort", "value": "low"}]));
        assert_eq!(model(&info, &same, None), Ok(None));
        assert_eq!(options(&info, &same), []);
        let other = selection(
            "b",
            json!([{"id": "effort", "value": "high"}, {"id": "gone", "value": "x"},
                   {"id": "effort", "value": "none"}]),
        );
        let request = model(&info, &other, None).unwrap().unwrap();
        assert_eq!(request.params["value"], "b");
        assert_eq!(options(&info, &other).len(), 1);
        assert!(model(&info, &selection("c", json!([])), None).is_err());
        let default = selection(ACCOUNT_DEFAULT, json!([]));
        assert_eq!(model(&info, &default, None), Ok(None));
        assert!(model(&info, &default, Some("b")).unwrap().is_some());
    }

    #[test]
    fn a_picked_mode_never_allows_more_than_the_thread() {
        let mode_of = |info: &SessionInfo, runtime_mode, pick: &str, interaction| {
            let policy = vanish_acp::RuntimePolicy {
                runtime_mode,
                ..vanish_acp::RuntimePolicy::default()
            };
            let options = match pick {
                "" => json!([]),
                pick => json!([{"id": SESSION_MODE, "value": pick}]),
            };
            let selection = selection("a", options);
            mode(info, &selection, &policy, interaction)
                .map(|setting| setting.params["modeId"].as_str().unwrap().to_owned())
        };
        let build = ProviderInteractionMode::Default;
        let plan = ProviderInteractionMode::Plan;
        use vanish_acp::RuntimeMode::{ApprovalRequired, Auto, AutoAcceptEdits, FullAccess};
        let old = info();
        assert_eq!(mode_of(&old, ApprovalRequired, "yolo", build), None);
        for (runtime_mode, pick, interaction, expected) in [
            (FullAccess, "auto_edit", build, "auto_edit"),
            (FullAccess, "", build, "yolo"),
            (AutoAcceptEdits, "yolo", build, "auto_edit"),
            (FullAccess, "", plan, "plan"),
        ] {
            let sent = mode_of(&old, runtime_mode, pick, interaction);
            assert_eq!(sent.as_deref(), Some(expected), "{runtime_mode:?} {pick}");
        }

        let offering = |modes: &[&str]| {
            let modes: Vec<Value> = modes.iter().map(|id| json!({ "id": id })).collect();
            SessionInfo {
                modes: json!({"currentModeId": "other", "availableModes": modes}),
                ..info()
            }
        };
        let agy = offering(&["default", "accept-edits", "auto", "plan"]);
        let without_auto = offering(&["default", "accept-edits", "plan"]);
        for (info, runtime_mode, pick, expected) in [
            (&agy, ApprovalRequired, "", "default"),
            (&agy, ApprovalRequired, "accept-edits", "default"),
            (&agy, AutoAcceptEdits, "", "accept-edits"),
            (&agy, AutoAcceptEdits, "auto", "accept-edits"),
            (&agy, Auto, "", "auto"),
            (&agy, FullAccess, "", "accept-edits"),
            // What is missing gives way to the mode that asks first.
            (&without_auto, Auto, "", "default"),
        ] {
            let sent = mode_of(info, runtime_mode, pick, build);
            assert_eq!(sent.as_deref(), Some(expected), "{runtime_mode:?} {pick}");
        }

        let decides = |info: &SessionInfo, runtime_mode| {
            let policy = vanish_acp::RuntimePolicy {
                runtime_mode,
                ..vanish_acp::RuntimePolicy::default()
            };
            decides_itself(info, &policy)
        };
        assert!(!decides(&agy, ApprovalRequired));
        assert!(!decides(&agy, AutoAcceptEdits));
        assert!(decides(&agy, Auto));
        assert!(!decides(&without_auto, Auto));
        assert!(decides(&without_auto, FullAccess));
    }
}
