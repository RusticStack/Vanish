//! What a `claude` process is started with: the permission mode and tools a runtime policy means
//! (`claudeRuntimeQueryPolicyForRuntimePolicy`), the MCP servers, the settings, the environment
//! and the text appended to Claude Code's system prompt. Two turns share a process while this
//! stays the same.

use std::path::PathBuf;

use serde_json::{Map, Value, json};
use vanish_claude::{ModeAvailability, PermissionMode, SessionOptions, SessionStart};
use vanish_contracts::{
    McpServerTransport, McpServerVariable, OrchestrationV2AppThread,
    OrchestrationV2AppThreadLineageRelationshipToParent, ProviderInteractionMode, RuntimeMode,
};

use super::ClaudeConfig;
use super::model::CompiledModel;
use crate::model::RuntimePolicy;
use crate::sessions::THREAD_ENV;
use crate::sessions::instructions::{
    self, BROWSER_TOOL_INSTRUCTIONS, DEVICE_TOOL_INSTRUCTIONS_WITH_TOOL_SEARCH, Runtime,
};
use crate::sessions::mcp::{BRIDGE_ARGUMENTS, McpSession, Reach};

const READ_ONLY_TOOLS: [&str; 3] = ["Read", "Glob", "Grep"];
const MCP_SERVER: &str = "vanish";
const MCP_TOOL_TIMEOUT_MS: u64 = 65 * 60 * 1_000;
/// The app's tools a read-only sandbox may use.
const READ_ONLY_MCP_TOOLS: [&str; 15] = [
    "orchestrator_capabilities",
    "list_scheduled_tasks",
    "vanish_background_wait",
    "vanish_thread_list",
    "vanish_thread_wait",
    "vanish_worktree_status",
    "vanish_worktree_list",
    "vanish_project_list",
    "vanish_project_read",
    "vanish_thread_search",
    "vanish_preview_list",
    "vanish_environment_read",
    "vanish_mcp_servers_read",
    "send_to_user",
    "vanish_submit_output",
];

const BACKGROUND_MOVE_INSTRUCTIONS: &str = "\n\n\"Manually backgrounded by user\" means Vanish moved it to deliver a message, not the user.";
const BACKGROUND_WAIT_INSTRUCTIONS: &str = "
### Waiting

To wait for background work (not dev servers), call `vanish_background_wait` before your turn ends. If only the user can end it (sign-in), add `needsUserAction: true`.
";
const SEND_TO_USER_INSTRUCTIONS: &str = "
### Text the user must read mid-turn

Text you write before a tool call may reach the user only as a one-line summary. When the user must read something in full before your turn ends, such as a draft, a code block, or what a question you're about to ask refers to, send it with `send_to_user`. Put everything else in your final reply.
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct QueryPolicy {
    pub mode: PermissionMode,
    /// The tools a read-only sandbox leaves.
    pub tools: Option<Vec<String>>,
    /// Those of them that run without a question.
    pub allowed_tools: Vec<String>,
    /// Whether a permission request is put to the user; else it is allowed.
    pub asks: bool,
    /// Bypass was asked for and Claude Code does not allow it.
    pub downgraded: bool,
    /// Plan mode on a thread that never asks: a tool that needs approval is refused.
    pub refuses: bool,
}

fn sandbox_kind(policy: &RuntimePolicy) -> Option<&str> {
    policy.sandbox_policy.as_ref()?["type"].as_str()
}

fn never_approves(policy: &RuntimePolicy) -> bool {
    policy.approval_policy.as_ref().and_then(Value::as_str) == Some("never")
}

/// The permission mode a policy asks for.
pub(super) fn requested_mode(policy: &RuntimePolicy) -> PermissionMode {
    if policy.interaction_mode == ProviderInteractionMode::Plan {
        return PermissionMode::Plan;
    }
    let sandbox = sandbox_kind(policy);
    if never_approves(policy) {
        return match (sandbox, policy.runtime_mode) {
            (Some("readOnly"), _) => PermissionMode::DontAsk,
            (Some("dangerFullAccess" | "externalSandbox"), _) => PermissionMode::BypassPermissions,
            (_, RuntimeMode::ApprovalRequired) => PermissionMode::DontAsk,
            (_, RuntimeMode::AutoAcceptEdits) => PermissionMode::AcceptEdits,
            _ => PermissionMode::BypassPermissions,
        };
    }
    if policy.approval_policy.is_some() {
        return PermissionMode::Default;
    }
    match sandbox {
        Some("readOnly") => return PermissionMode::DontAsk,
        Some("dangerFullAccess") => {
            return if policy.runtime_mode == RuntimeMode::ApprovalRequired {
                PermissionMode::Default
            } else {
                PermissionMode::BypassPermissions
            };
        }
        _ => {}
    }
    match policy.runtime_mode {
        RuntimeMode::ApprovalRequired => PermissionMode::Default,
        RuntimeMode::AutoAcceptEdits => PermissionMode::AcceptEdits,
        RuntimeMode::Auto => PermissionMode::Auto,
        RuntimeMode::FullAccess => PermissionMode::BypassPermissions,
    }
}

/// `availability` matters only when bypass is asked for.
pub(super) fn query_policy(
    policy: &RuntimePolicy,
    availability: Option<&ModeAvailability>,
) -> QueryPolicy {
    let requested = requested_mode(policy);
    let downgraded = requested == PermissionMode::BypassPermissions
        && availability.is_some_and(|a| a.bypass_disabled);
    let mode = if !downgraded {
        requested
    } else if availability.is_some_and(|a| a.auto_disabled_by.is_some()) {
        PermissionMode::Default
    } else {
        PermissionMode::Auto
    };
    let read_only = sandbox_kind(policy) == Some("readOnly");
    let tools = read_only.then(|| READ_ONLY_TOOLS.map(str::to_owned).to_vec());
    let reads_anywhere = policy
        .sandbox_policy
        .as_ref()
        .is_some_and(|sandbox| sandbox["access"]["type"] == "fullAccess");
    let allowed_tools = tools.clone().filter(|_| reads_anywhere).unwrap_or_default();
    let installed = downgraded
        || matches!(mode, PermissionMode::Auto | PermissionMode::Plan)
        || match &policy.approval_policy {
            None => matches!(
                policy.runtime_mode,
                RuntimeMode::ApprovalRequired | RuntimeMode::AutoAcceptEdits
            ),
            Some(_) => !never_approves(policy),
        };
    QueryPolicy {
        mode,
        tools,
        allowed_tools,
        asks: installed || mode == PermissionMode::BypassPermissions,
        downgraded,
        refuses: refuses_approvals(policy),
    }
}

fn refuses_approvals(policy: &RuntimePolicy) -> bool {
    policy.interaction_mode == ProviderInteractionMode::Plan && never_approves(policy)
}

fn variables(list: &[McpServerVariable]) -> Value {
    Value::Object(
        list.iter()
            // A secret the client only knows as redacted is not sent as an empty one.
            .filter(|v| !(v.value_redacted == Some(true) && v.value.is_empty()))
            .map(|v| (v.name.clone(), json!(v.value)))
            .collect(),
    )
}

/// The headers of a request to the app's own server.
fn headers(mcp: &McpSession) -> Value {
    let mut headers: Map<String, Value> = mcp
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), value.clone().into()))
        .collect();
    headers.insert(
        "Authorization".to_owned(),
        mcp.authorization.expose().as_str().into(),
    );
    headers.into()
}

fn own_server(mcp: &McpSession) -> Value {
    match &mcp.reach {
        Reach::Http(url) => json!({
            "type": "http",
            "url": url,
            "headers": headers(mcp),
            "timeout": MCP_TOOL_TIMEOUT_MS,
        }),
        Reach::Bridge { program, socket } => {
            let environment = mcp.bridge_environment(socket, None).into_iter();
            json!({
                "type": "stdio",
                "command": program,
                "args": BRIDGE_ARGUMENTS,
                "env": environment
                    .map(|(name, value)| (name.to_owned(), value.into()))
                    .collect::<Map<String, Value>>(),
                "timeout": MCP_TOOL_TIMEOUT_MS,
            })
        }
    }
}

fn mcp_server(transport: &McpServerTransport) -> Value {
    match transport {
        McpServerTransport::Stdio(stdio) => json!({
            "type": "stdio", "command": stdio.command, "args": stdio.args,
            "env": variables(&stdio.env),
        }),
        McpServerTransport::Http(http) => {
            let mut server = json!({
                "type": "http", "url": http.url, "headers": variables(&http.headers),
            });
            if let Some(oauth) = &http.oauth {
                server["oauth"] = json!({ "clientId": oauth.client_id });
                if let Some(secret) = oauth.client_secret.as_ref().filter(|s| !s.value.is_empty()) {
                    server["oauth"]["clientSecret"] = json!(secret.value);
                }
            }
            server
        }
    }
}

/// What a process is started with, without the model and the conversation.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Launch {
    pub policy: QueryPolicy,
    pub cwd: Option<String>,
    pub mcp_servers: Map<String, Value>,
    pub allowed_tools: Vec<String>,
    pub settings: Map<String, Value>,
    pub env: Vec<(String, String)>,
    pub additional_directories: Vec<PathBuf>,
    pub append_system_prompt: String,
}

pub(super) fn launch(
    config: &ClaudeConfig,
    runtime: &RuntimePolicy,
    app_thread: &OrchestrationV2AppThread,
    mcp: Option<&McpSession>,
    policy: QueryPolicy,
) -> Launch {
    let read_only = sandbox_kind(runtime) == Some("readOnly");
    let mut allowed_tools = policy.allowed_tools.clone();
    let mut mcp_servers = Map::new();
    let mut settings = config.settings.clone();
    if let Some(mcp) = mcp {
        if read_only {
            allowed_tools.extend(
                READ_ONLY_MCP_TOOLS
                    .iter()
                    .map(|tool| format!("mcp__{MCP_SERVER}__{tool}")),
            );
        } else {
            allowed_tools.push(format!("mcp__{MCP_SERVER}__*"));
        }
        for server in &mcp.servers {
            mcp_servers.insert(server.name.clone(), mcp_server(&server.transport));
        }
        mcp_servers.insert(MCP_SERVER.to_owned(), own_server(mcp));
        if !mcp.disabled_skills.is_empty() {
            let overrides = settings
                .entry("skillOverrides".to_owned())
                .or_insert_with(|| json!({}));
            for skill in &mcp.disabled_skills {
                overrides[skill.as_str()] = json!("off");
            }
        }
        if !mcp.disabled_agent_servers.is_empty() {
            settings.insert(
                "deniedMcpServers".to_owned(),
                mcp.disabled_agent_servers
                    .iter()
                    .map(|name| json!({ "serverName": name }))
                    .collect(),
            );
        }
    }

    let mut env: Vec<(String, String)> = runtime
        .environment
        .iter()
        .map(|(name, value)| (name.clone(), value.expose().clone()))
        .collect();
    let set = |env: &[(String, String)], name: &str| {
        env.iter().any(|(key, _)| key.eq_ignore_ascii_case(name))
            || match &config.account.base_env {
                Some(base) => base.keys().any(|key| key.eq_ignore_ascii_case(name)),
                None => std::env::var_os(name).is_some(),
            }
    };
    let subagent = app_thread.lineage.relationship_to_parent
        == Some(OrchestrationV2AppThreadLineageRelationshipToParent::Subagent);
    if let Some(ttl) = config
        .subagent_prompt_cache_ttl
        .as_ref()
        .filter(|_| subagent && !set(&env, "CLAUDE_CODE_PROMPT_CACHE_TTL"))
    {
        env.push(("CLAUDE_CODE_PROMPT_CACHE_TTL".to_owned(), ttl.clone()));
    }
    // A delegated thread publishes no pages of its own.
    if (subagent || app_thread.delegated_from.is_some()) && !set(&env, "CLAUDE_CODE_ARTIFACT") {
        env.push(("CLAUDE_CODE_ARTIFACT".to_owned(), "0".to_owned()));
    }
    // The program keys its task list by session, so `/clear` would start an empty one.
    if !set(&env, "CLAUDE_CODE_TASK_LIST_ID") {
        let thread = app_thread.id.as_str().to_owned();
        env.push(("CLAUDE_CODE_TASK_LIST_ID".to_owned(), thread));
    }
    if let Some(mcp) = mcp {
        for (name, value) in &mcp.device_environment {
            let mut value = value.expose().clone();
            if name == "PATH" {
                let own = match &config.account.base_env {
                    Some(base) => base.get("PATH").cloned(),
                    None => std::env::var("PATH").ok(),
                };
                if let Some(own) = own {
                    let separator = if cfg!(windows) { ';' } else { ':' };
                    value = format!("{value}{separator}{own}");
                }
            }
            env.push((name.clone(), value));
        }
    }
    env.push((THREAD_ENV.to_owned(), app_thread.id.as_str().to_owned()));

    let mut additional_directories: Vec<PathBuf> = runtime.cwd.iter().map(PathBuf::from).collect();
    if let Some(roots) = runtime
        .workspace
        .as_ref()
        .and_then(|workspace| workspace["extraRoots"].as_array())
    {
        additional_directories.extend(roots.iter().filter_map(Value::as_str).map(PathBuf::from));
    }
    additional_directories.push(config.attachments_dir.clone());
    additional_directories.extend(config.additional_directories.iter().cloned());

    let mut prompt = instructions::runtime_instructions(Runtime {
        harness: "Claude Code",
        policy: Some(runtime),
        ..Runtime::default()
    });
    prompt.push_str(BACKGROUND_MOVE_INSTRUCTIONS);
    if let Some(mcp) = mcp {
        prompt.push_str(&instructions::orchestration_instructions());
        prompt.push_str(BACKGROUND_WAIT_INSTRUCTIONS);
        prompt.push_str(SEND_TO_USER_INSTRUCTIONS);
        if mcp.browser_tools {
            prompt.push_str(&format!("\n{}\n", browser_instructions()));
        }
        if mcp.device_tools {
            prompt.push_str(&format!("\n{DEVICE_TOOL_INSTRUCTIONS_WITH_TOOL_SEARCH}\n"));
        }
    }
    if let Some(own) = &config.append_system_prompt {
        prompt.push_str("\n\n");
        prompt.push_str(own);
    }

    Launch {
        policy,
        cwd: runtime.cwd.clone(),
        mcp_servers,
        allowed_tools,
        settings,
        env,
        additional_directories,
        append_system_prompt: prompt,
    }
}

fn browser_instructions() -> String {
    format!(
        "{} A browser tool that project docs name but that is not installed is no reason to switch: use preview, and do not install it.",
        BROWSER_TOOL_INSTRUCTIONS.trim()
    )
}

/// The options of one process.
pub(super) fn session_options(
    config: &ClaudeConfig,
    launch: &Launch,
    model: &CompiledModel,
    start: SessionStart,
    title: Option<&str>,
) -> SessionOptions {
    let resumes = !matches!(start, SessionStart::New { .. });
    let mut options = SessionOptions::new(
        config.account.clone(),
        config.executable.clone(),
        model.api_model.clone(),
        start,
    );
    options.cwd = launch.cwd.as_ref().map(PathBuf::from);
    options.effort = model.effort.clone();
    options.permission_mode = config.permission_mode.unwrap_or(launch.policy.mode);
    options.title = title.map(str::to_owned);
    options.append_system_prompt = Some(launch.append_system_prompt.clone());
    options.additional_directories = launch.additional_directories.clone();
    options.tools = launch.policy.tools.clone();
    options.allowed_tools = launch.allowed_tools.clone();
    options.mcp_servers = launch.mcp_servers.clone();
    options.settings = launch.settings.clone();
    options.settings.extend(model.settings());
    options.plugins = config.plugins.clone();
    options.extra_args = config.extra_args.clone();
    options.env = launch.env.clone();
    if let Some(alias) = &model.pinned_alias {
        options.env.push((
            format!("ANTHROPIC_DEFAULT_{}_MODEL", alias.to_ascii_uppercase()),
            alias.clone(),
        ));
    }
    // A resumed conversation waits for its MCP servers, which its tools were called on.
    if resumes {
        options
            .env
            .push(("MCP_CONNECTION_NONBLOCKING".to_owned(), "0".to_owned()));
    }
    options.dialog_kinds = vec!["resume_return".to_owned()];
    options.elicitation = true;
    options.hooks = vec!["Stop".to_owned()];
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(
        runtime_mode: RuntimeMode,
        approval: Option<&str>,
        sandbox: Option<&str>,
    ) -> RuntimePolicy {
        RuntimePolicy {
            runtime_mode,
            interaction_mode: ProviderInteractionMode::Default,
            cwd: None,
            approval_policy: approval.map(|a| json!(a)),
            sandbox_policy: sandbox.map(|s| json!({ "type": s })),
            workspace: None,
            environment: Default::default(),
        }
    }

    #[test]
    fn a_policy_is_the_mode_the_typescript_adapter_picks() {
        use PermissionMode as Mode;
        use RuntimeMode as Run;
        let cases = [
            (Run::FullAccess, None, None, Mode::BypassPermissions, true),
            (Run::ApprovalRequired, None, None, Mode::Default, true),
            (Run::AutoAcceptEdits, None, None, Mode::AcceptEdits, true),
            (Run::Auto, None, None, Mode::Auto, true),
            (
                Run::FullAccess,
                Some("never"),
                Some("readOnly"),
                Mode::DontAsk,
                false,
            ),
            (
                Run::AutoAcceptEdits,
                Some("never"),
                None,
                Mode::AcceptEdits,
                false,
            ),
            (
                Run::ApprovalRequired,
                Some("never"),
                Some("workspaceWrite"),
                Mode::DontAsk,
                false,
            ),
            (
                Run::FullAccess,
                Some("on-request"),
                Some("dangerFullAccess"),
                Mode::Default,
                true,
            ),
            (
                Run::ApprovalRequired,
                None,
                Some("dangerFullAccess"),
                Mode::Default,
                true,
            ),
        ];
        for (runtime, approval, sandbox, mode, asks) in cases {
            let chosen = query_policy(&policy(runtime, approval, sandbox), None);
            assert_eq!(
                (chosen.mode, chosen.asks),
                (mode, asks),
                "{runtime:?} {approval:?} {sandbox:?}"
            );
        }
    }

    #[test]
    fn a_disabled_bypass_is_auto_with_questions() {
        let availability = ModeAvailability {
            bypass_disabled: true,
            auto_disabled_by: None,
        };
        let chosen = query_policy(
            &policy(RuntimeMode::FullAccess, None, None),
            Some(&availability),
        );
        assert_eq!(
            (chosen.mode, chosen.asks, chosen.downgraded),
            (PermissionMode::Auto, true, true)
        );
    }
}
