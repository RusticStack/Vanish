//! The provider accounts: their state, signing in, installing and updating the programs, and the
//! chats that run on them.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::task::JoinHandle;
use vanish_claude::{Claude, WorkerConfig};
use vanish_contracts::{
    CodexMcpToolApproval, Never, ProviderAuthCancelInput, ProviderAuthCompleteInput,
    ProviderAuthRemoveMethodInput, ProviderAuthRespondInput, ProviderAuthStartInput,
    ProviderAuthState, ProviderConsumeResetCreditInput, ProviderConsumeResetCreditResult,
    ProviderInstallCancelInput, ProviderInstallState, ProviderInstanceId,
    ProviderRuntimeModeLimitsInput, ProviderRuntimeModeLimitsResult, ProviderSetupError,
    ProviderSetupInput, ServerProviderUpdateError, ServerProviderUpdateInput,
    ServerProviderUpdatedPayload, ServerRefreshProvidersInput, ServerSettingsPatch, ThreadId,
    methods as m,
};
use vanish_core::model::{BoxFuture, ProviderAdapter};
use vanish_core::sessions::Sessions;
use vanish_core::sessions::codex::SampleUsage;
use vanish_core::sessions::mcp::{McpSession, McpSessions, McpStartupFailure};
use vanish_providers::adapters::ChatHost;
use vanish_providers::env::Env;
use vanish_providers::registry::{Options, Providers};
use vanish_settings::paths::{self, DataPaths};
use vanish_settings::settings::Settings;
use vanish_usage::Usage;

use crate::replay::{self, Accounts};
use crate::rpc::{End, Out, blocking};
use crate::server::Server;

/// Everyone who reaches this server is its user, so a sign-in begun on the phone, or before the
/// connection was lost, goes on in any of their windows.
const USER: &str = "user";
/// How long Claude's worker stays after its last session.
const WORKER_IDLE: Duration = Duration::from_secs(60);

/// What a system needs to start any program at all.
const SYSTEM: [&str; 11] = [
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "TZ",
];

/// What the accounts' programs are started with, from what this process was started with.
pub(crate) fn environment(accounts: &Accounts, inherited: Env) -> Env {
    let Some(folder) = accounts.fakes() else {
        let mut env = inherited;
        // Started from a terminal of Orca, this server must not hand its accounts on.
        if let Some(options) = vanish_orca::ScanOptions::for_this_user() {
            env = vanish_orca::clean_environment(env, &options.orca_data);
        }
        vanish_providers::env::add_vendor_folders(&mut env);
        return env;
    };
    let mut env = inherited;
    env.retain(|name, _| SYSTEM.iter().any(|known| known.eq_ignore_ascii_case(name)));
    let home = folder.join("home");
    for (name, path) in [
        ("PATH", folder),
        ("HOME", &home),
        ("USERPROFILE", &home),
        ("APPDATA", &home.join("AppData/Roaming")),
        ("LOCALAPPDATA", &home.join("AppData/Local")),
        ("XDG_CONFIG_HOME", &home.join(".config")),
    ] {
        env.insert(name.to_owned(), path.to_string_lossy().into_owned());
    }
    env
}

/// The environment with what the user's `PATH` has got since this process started.
fn read_again() -> Env {
    let mut env = vanish_providers::env::inherited();
    #[cfg(windows)]
    let saved = vanish_machine::saved_paths();
    #[cfg(unix)]
    let saved: Vec<_> = crate::login::path().into_iter().collect();
    for path in saved {
        vanish_providers::env::add_folders(&mut env, std::env::split_paths(&path));
    }
    environment(&Accounts::Real, env)
}

/// The accounts of the settings, shown with what their last check said. Reads files, so call it off
/// the async threads.
///
/// # Errors
///
/// When the system does not say where this program and the worker beside it are.
pub(crate) fn open(
    paths: &DataPaths,
    home: &Path,
    settings: &Settings,
    accounts: &Accounts,
) -> io::Result<Providers> {
    let settings = settings.get().unwrap_or_else(|error| {
        tracing::warn!(%error, "the accounts start with the default settings");
        Arc::default()
    });
    let mut worker = WorkerConfig::installed(WORKER_IDLE, &paths.base_dir)?;
    if let Some(folder) = accounts.fakes() {
        worker.script = folder.join("claude-worker/worker.mjs");
    }
    let folder = paths.state_dir.join("providers");
    let options = Options {
        claude: Claude::new(worker),
        env: environment(accounts, vanish_providers::env::inherited()),
        read_again: (*accounts == Accounts::Real).then_some(read_again as fn() -> Env),
        folder: home.to_owned(),
        cache: paths.provider_status_cache_dir.clone(),
        profiles: folder.join("antigravity"),
        plans: folder.join("chatgpt"),
        replay: (*accounts == Accounts::Replay).then(replay::scenes),
        only_in: accounts.fakes().map(Path::to_owned),
    };
    Ok(Providers::new(options, &settings))
}

/// What chats on the accounts need from the rest of the server.
pub(crate) struct Chats {
    /// The server's own tools.
    pub(crate) mcp: Arc<dyn McpSessions>,
    pub(crate) attachments_dir: PathBuf,
    pub(crate) settings: Arc<Settings>,
    pub(crate) usage: Usage,
    /// For the account of the same kind.
    pub(crate) replay: Option<Arc<dyn ProviderAdapter>>,
    #[cfg(target_os = "linux")]
    pub(crate) scopes: Arc<vanish_terminal::process::AgentScopes>,
}

impl McpSessions for Chats {
    fn mcp_session<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        self.mcp.mcp_session(thread_id)
    }

    fn report_mcp_startup(
        &self,
        thread_id: &ThreadId,
        instance_id: &ProviderInstanceId,
        server: &str,
        failure: Option<McpStartupFailure>,
    ) {
        self.mcp
            .report_mcp_startup(thread_id, instance_id, server, failure);
    }

    fn own_result(
        &self,
        thread_id: &ThreadId,
        tool: &str,
        same: &dyn Fn(&Value) -> bool,
    ) -> Option<Value> {
        self.mcp.own_result(thread_id, tool, same)
    }

    fn has_pending_wake<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        self.mcp.has_pending_wake(thread_id)
    }
}

impl ChatHost for Chats {
    /// Each agent runs in a scope of its own, so what it leaves behind ends with it and one that
    /// takes all memory is killed before the server is.
    #[cfg(target_os = "linux")]
    fn place(&self, program: vanish_providers::adapters::Program) -> BoxFuture<'_, Vec<String>> {
        let input = vanish_terminal::process::WrapInput {
            command: program.command,
            name: program.name.to_owned(),
            shared: program.thread_id.is_none(),
            thread_id: program.thread_id.map(|id| id.as_str().to_owned()),
            env: Some(
                program
                    .path
                    .map(|path| ("PATH".to_owned(), path))
                    .into_iter()
                    .collect(),
            ),
            ..Default::default()
        };
        Box::pin(async move {
            let placed = self.scopes.wrap(input).await;
            let mut command = vec![placed.command];
            command.extend(placed.args);
            command
        })
    }

    fn attachments_dir(&self) -> PathBuf {
        self.attachments_dir.clone()
    }

    fn replay(&self) -> Option<Arc<dyn ProviderAdapter>> {
        self.replay.clone()
    }

    fn record_sample(&self, instance_id: &ProviderInstanceId, sample: SampleUsage<'_>) {
        let usage = self.usage.clone();
        let instance_id = instance_id.to_string();
        let thread = sample.native_thread_id.to_owned();
        let turn = sample.native_turn_id.to_owned();
        let model = sample.model.to_owned();
        let tier = sample.service_tier.map(str::to_owned);
        let response = sample.response.clone();
        tokio::task::spawn_blocking(move || {
            let recorded = usage.record_sample(vanish_usage::Sample {
                instance_id: &instance_id,
                native_thread_id: &thread,
                native_turn_id: &turn,
                model: &model,
                service_tier: tier.as_deref(),
                response: &response,
            });
            if let Err(error) = recorded {
                tracing::warn!(%error, "the usage of a side request was not recorded");
            }
        });
    }

    fn remember_tool_approval(&self, approval: CodexMcpToolApproval) -> BoxFuture<'_, bool> {
        let settings = Arc::clone(&self.settings);
        Box::pin(blocking(move || {
            let patch = serde_json::from_value::<ServerSettingsPatch>(
                json!({ "rememberCodexMcpToolApproval": approval }),
            );
            let saved = patch
                .map_err(|error| error.to_string())
                .and_then(|patch| settings.update(&patch).map_err(|error| error.to_string()));
            saved
                .inspect_err(|error| tracing::warn!(%error, "an approved tool was not saved"))
                .is_ok()
        }))
    }
}

/// Checks the accounts, follows the settings and lets chats run on the accounts. The work ends
/// with the returned tasks.
pub(crate) fn start(
    providers: &Providers,
    settings: &Settings,
    sessions: &Arc<Sessions>,
    env: vanish_core::Env,
    chats: Chats,
) -> [JoinHandle<()>; 2] {
    let tasks = [
        providers.serve_chats(sessions, env, Arc::new(chats)),
        providers.follow(settings),
    ];
    providers.check_new();
    tasks
}

/// The folder to read for a worktree that is still to be made: its project's.
async fn scan_folder(server: &Server, cwd: &str) -> Option<String> {
    let folder = PathBuf::from(cwd);
    if blocking(move || folder.try_exists().unwrap_or(true)).await {
        return None;
    }
    let managed = server.records.managed_worktree_directories();
    if !managed
        .iter()
        .any(|root| paths::inside(Path::new(root), Path::new(cwd)))
    {
        return None;
    }
    let worktrees = server
        .records
        .thread_worktrees()
        .await
        .inspect_err(|error| tracing::warn!(%error, "could not read the worktrees"))
        .ok()?;
    worktrees
        .into_iter()
        .find(|(_, worktree)| worktree.path == cwd)
        .map(|(_, worktree)| worktree.project_root)
}

pub(super) async fn refresh(
    server: Arc<Server>,
    input: ServerRefreshProvidersInput,
) -> Result<ServerProviderUpdatedPayload, ProviderSetupError> {
    let scan = match &input.cwd {
        Some(cwd) => scan_folder(&server, cwd).await,
        None => None,
    };
    server.providers.refresh_request(&input, scan).await
}

pub(super) async fn update(
    server: Arc<Server>,
    input: ServerProviderUpdateInput,
) -> Result<ServerProviderUpdatedPayload, ServerProviderUpdateError> {
    server.providers.update_program(&input).await
}

pub(super) async fn consume_reset_credit(
    server: Arc<Server>,
    input: ProviderConsumeResetCreditInput,
) -> Result<ProviderConsumeResetCreditResult, ProviderSetupError> {
    server
        .providers
        .consume_reset_credit(&input.instance_id)
        .await
}

pub(super) async fn runtime_mode_limits(
    server: Arc<Server>,
    mut input: ProviderRuntimeModeLimitsInput,
) -> Result<ProviderRuntimeModeLimitsResult, Never> {
    if let Some(folder) = scan_folder(&server, &input.cwd).await {
        input.cwd = folder;
    }
    Ok(server.providers.runtime_mode_limits(&input).await)
}

pub(super) async fn start_sign_in(
    server: Arc<Server>,
    input: ProviderAuthStartInput,
) -> Result<ProviderAuthState, ProviderSetupError> {
    server.providers.start_sign_in(&input, USER)
}

pub(super) async fn complete_sign_in(
    server: Arc<Server>,
    input: ProviderAuthCompleteInput,
) -> Result<ProviderAuthState, ProviderSetupError> {
    let ProviderAuthCompleteInput {
        instance_id,
        flow_id,
        callback_url,
    } = input;
    server
        .providers
        .complete_sign_in(&instance_id, &flow_id, &callback_url, USER)
        .await
}

pub(super) async fn respond_to_sign_in(
    server: Arc<Server>,
    input: ProviderAuthRespondInput,
) -> Result<ProviderAuthState, ProviderSetupError> {
    server.providers.respond_to_sign_in(input, USER).await
}

pub(super) async fn cancel_sign_in(
    server: Arc<Server>,
    input: ProviderAuthCancelInput,
) -> Result<ProviderAuthState, ProviderSetupError> {
    server
        .providers
        .cancel_sign_in(&input.instance_id, &input.flow_id, USER)
}

/// Only the providers Vanish no longer has kept several sign-ins of one account.
pub(super) async fn remove_sign_in_method(
    _: Arc<Server>,
    input: ProviderAuthRemoveMethodInput,
) -> Result<ProviderAuthState, ProviderSetupError> {
    Err(ProviderSetupError {
        tag: Default::default(),
        instance_id: input.instance_id,
        operation: "removeMethod".to_owned(),
        detail: "This provider does not support removing saved sign-in methods.".to_owned(),
        cause: None,
    })
}

pub(super) async fn sign_out(
    server: Arc<Server>,
    input: ProviderSetupInput,
) -> Result<ProviderAuthState, ProviderSetupError> {
    server.providers.sign_out(&input.instance_id).await
}

pub(super) async fn sign_in_states(
    server: Arc<Server>,
    input: ProviderSetupInput,
    mut out: Out<m::ProviderAuthSubscribe>,
) -> Result<(), End<ProviderSetupError>> {
    let mut states = server.providers.sign_in_states(&input.instance_id, USER);
    loop {
        let state = states.next().await.map_err(End::Failed)?;
        out.send(&state).await?;
    }
}

pub(super) async fn start_install(
    server: Arc<Server>,
    input: ProviderSetupInput,
) -> Result<ProviderInstallState, ProviderSetupError> {
    server.providers.start_install(&input.instance_id)
}

pub(super) async fn cancel_install(
    server: Arc<Server>,
    input: ProviderInstallCancelInput,
) -> Result<ProviderInstallState, ProviderSetupError> {
    server
        .providers
        .cancel_install(&input.instance_id, &input.operation_id)
}

pub(super) async fn remove_install(
    server: Arc<Server>,
    input: ProviderSetupInput,
) -> Result<ProviderInstallState, ProviderSetupError> {
    Err(server.providers.remove_install(&input.instance_id))
}

pub(super) async fn install_states(
    server: Arc<Server>,
    input: ProviderSetupInput,
    mut out: Out<m::ProviderInstallSubscribe>,
) -> Result<(), End<ProviderSetupError>> {
    let mut states = server
        .providers
        .install_states(&input.instance_id)
        .map_err(End::Failed)?;
    loop {
        let state = states.borrow_and_update().clone();
        out.send(&state).await?;
        if states.changed().await.is_err() {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &Path) -> String {
        path.to_str().unwrap().to_owned()
    }

    #[test]
    fn nothing_of_orca_reaches_an_account() {
        let options = vanish_orca::ScanOptions::for_this_user().unwrap();
        let folder = |name: &str| text(&options.orca_data.join(name));
        let own = text(&options.home.join("work").join("codex"));
        let bin = text(&options.home.join("bin"));
        let path = std::env::join_paths([folder("shims"), bin.clone()]).unwrap();
        let inherited = [
            ("ORCA_PANE_KEY", "pane".to_owned()),
            ("CLAUDE_CONFIG_DIR", folder("claude-profiles/a1/home")),
            ("CODEX_HOME", own.clone()),
            ("PATH", path.into_string().unwrap()),
        ];
        let inherited: Env = inherited
            .map(|(name, value)| (name.to_owned(), value))
            .into();
        for accounts in [Accounts::Real, Accounts::Replay] {
            let env = environment(&accounts, inherited.clone());
            assert_eq!(env.keys().collect::<Vec<_>>(), ["CODEX_HOME", "PATH"]);
            assert_eq!(env["CODEX_HOME"], own);
            let first = std::env::split_paths(&env["PATH"]).next().unwrap();
            assert_eq!(text(&first), bin);
        }
    }

    #[test]
    fn fake_programs_get_nothing_of_whoever_runs_them() {
        let owner = std::env::temp_dir().join("owner");
        let mut inherited: Env = [
            "HOME",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "XDG_CONFIG_HOME",
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "GEMINI_API_KEY",
            "PATH",
            "Path",
            "HOMEPATH",
            "NODE_OPTIONS",
        ]
        .map(|name| (name.to_owned(), text(&owner)))
        .into();
        inherited.insert("SystemRoot".to_owned(), "system".to_owned());
        let folder = std::env::temp_dir().join("fakes");
        let env = environment(&Accounts::Fakes(folder.clone()), inherited);
        for (name, value) in &env {
            let is_there = Path::new(value).starts_with(&folder);
            assert!(is_there || name == "SystemRoot", "{name}={value}");
        }
        assert_eq!(vanish_providers::env::home(&env), folder.join("home"));
        assert_eq!(env["PATH"], text(&folder));
    }
}
