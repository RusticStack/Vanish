//! One Claude account: its folder, how it is doing, its models, commands and skills. Everything is
//! asked of the user's own `claude`.

pub(crate) mod launch;
mod signed_in;

use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use url::Url;
use vanish_claude::status::{Probe, ProbeOptions};
use vanish_claude::{Account, Claude, HostError, SettingsSource, executable};
use vanish_contracts::{
    ClaudeSettings, ProviderRuntimeModeLimit, ProviderRuntimeModeLimitReason, RuntimeMode,
    ServerProvider, ServerProviderAuth, ServerProviderAuthStatus as Auth, ServerProviderSetup,
    ServerProviderSkill, ServerProviderSlashCommand, ServerProviderSlashCommandInput,
    ServerProviderState as State, ServerProviderUsageLimits,
};

use launch::Chat;
pub use launch::{LaunchArgumentError, LaunchSettingsError};

use crate::env::{self, Env};
use crate::instances::Instance;
use crate::models::claude::{
    ClaudeCatalog, EffortCap, ReportedModel, folder_changes_models, reported_models,
    with_own_models,
};
use crate::process::{self, RunError};
use crate::skills::claude::{Sources, variable};
use crate::snapshot::{self, Presentation, now};
use crate::{usage, version};

/// Bedrock starts its own sign-in first, and Windows starts programs slowly.
const REPORT_LIMIT: Duration = Duration::from_secs(25);
const VERSION_LIMIT: Duration = Duration::from_secs(20);
/// A slow usage answer must not cost what is known already.
const USAGE_LIMIT: Duration = Duration::from_secs(4);
const REPORT_KEPT: Duration = Duration::from_secs(5 * 60);

/// One Claude account of the settings.
#[derive(Debug)]
pub struct ClaudeAccount {
    settings: ClaudeSettings,
    account: Account,
    claude: Claude,
    env: Env,
    binary: String,
    sources: Sources,
    arguments: Vec<String>,
    code_mode: Option<bool>,
    /// Where checks run; some launchers refuse the home folder.
    folder: PathBuf,
    setup: ServerProviderSetup,
    known: Mutex<Known>,
}

#[derive(Debug, Default)]
struct Known {
    /// The last answer, with when it was asked for if it may be used again.
    report: Option<(Report, Option<Instant>)>,
    /// The program's own model list; routes of cloud accounts come from it.
    models: Vec<ReportedModel>,
}

/// What the program says when it starts.
#[derive(Debug, Clone)]
struct Report {
    account: Value,
    commands: Vec<ServerProviderSlashCommand>,
    models: Vec<ReportedModel>,
    usage: Option<(String, Value)>,
}

#[derive(Debug, thiserror::Error)]
enum ReportError {
    #[error("claude did not answer in time")]
    Timeout,
    #[error(transparent)]
    Host(#[from] HostError),
    #[error("could not hand over the launch settings: {0}")]
    Settings(#[from] std::io::Error),
}

/// What a folder adds to an account.
#[derive(Debug, Clone, Default)]
pub(crate) struct FolderScan {
    pub skills: Vec<ServerProviderSkill>,
    /// None when the program did not list them.
    pub commands: Option<Vec<ServerProviderSlashCommand>>,
    /// Whether asking again may help.
    pub pending: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// For the machine: who, which models and how much is used.
    All,
    Usage,
    /// For a folder: only its commands.
    Commands,
}

/// Commands by name without regard to case. A later one fills in what the first left out.
fn distinct(
    commands: impl IntoIterator<Item = ServerProviderSlashCommand>,
) -> Vec<ServerProviderSlashCommand> {
    let mut kept: Vec<ServerProviderSlashCommand> = Vec::new();
    for command in commands {
        let name = command.name.to_lowercase();
        match kept
            .iter_mut()
            .find(|known| known.name.to_lowercase() == name)
        {
            Some(known) => {
                known.description = known.description.take().or(command.description);
                known.input = known.input.take().or(command.input);
            }
            None => kept.push(command),
        }
    }
    kept
}

/// Older versions send a list where a plugin's `argument-hint: [a|b]` is not quoted.
fn commands(list: &Value) -> Vec<ServerProviderSlashCommand> {
    let read = |command: &Value| {
        let text = |name: &str| {
            let text = command[name].as_str()?.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        Some(ServerProviderSlashCommand {
            name: text("name")?,
            description: text("description"),
            input: text("argumentHint").map(|hint| ServerProviderSlashCommandInput { hint }),
        })
    };
    distinct(list.as_array().into_iter().flatten().filter_map(read))
}

/// The address requests go to when it is not Anthropic's own.
fn custom_endpoint(address: Option<&str>) -> Option<Url> {
    let url = Url::parse(address?.trim()).ok()?;
    let host = url
        .host_str()
        .filter(|host| !host.is_empty() && *host != "api.anthropic.com");
    (matches!(url.scheme(), "http" | "https") && host.is_some()).then_some(url)
}

/// How long Claude Code goes on fetching the model list of a gateway after its start.
fn gateway_wait(variable: impl Fn(&str) -> Option<String>) -> Duration {
    let on = variable("CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY").unwrap_or_default();
    let on = on.trim().to_lowercase();
    let address = variable("ANTHROPIC_BASE_URL").unwrap_or_default();
    if matches!(on.as_str(), "" | "0" | "false") || address.trim().is_empty() {
        return Duration::ZERO;
    }
    let set = variable("CLAUDE_CODE_GATEWAY_MODEL_DISCOVERY_TIMEOUT_MS")
        .and_then(|wait| wait.trim().parse::<u32>().ok())
        .filter(|wait| *wait > 0);
    Duration::from_millis(set.unwrap_or(3_000).into())
}

fn has_managed_mcp() -> bool {
    let path = if cfg!(windows) {
        r"C:\Program Files\ClaudeCode\managed-mcp.json"
    } else {
        "/etc/claude-code/managed-mcp.json"
    };
    Path::new(path).exists()
}

const CODE_MODE: &str = "CLAUDE_CODE_EXPERIMENTAL_CODE_MODE";

impl ClaudeAccount {
    pub(crate) fn new(
        instance: &Instance,
        settings: &ClaudeSettings,
        base: &Env,
        claude: Claude,
        folder: &Path,
    ) -> Self {
        let variables = instance.config.environment.as_deref().unwrap_or_default();
        let mut env = env::for_instance(base, variables);
        env::add_vendor_folders(&mut env);
        env::never_ask(&mut env);
        let home = env::home(base);
        let own = settings.home_path.trim();
        let config_dir = (!own.is_empty()).then(|| {
            let path = env::expand_home(own, &home);
            std::path::absolute(&path).unwrap_or(path)
        });
        let binary = settings.binary_path.trim();
        let account = Account {
            config_dir: config_dir.clone(),
            base_env: Some(env.clone()),
        };
        Self {
            setup: ServerProviderSetup {
                can_authenticate: true,
                // The vendor's installer puts `claude` on PATH and fills no other place.
                can_install: matches!(binary, "" | "claude"),
            },
            binary: match binary {
                "" => "claude".to_owned(),
                binary => env::expand_home(binary, &home)
                    .to_string_lossy()
                    .into_owned(),
            },
            sources: Sources {
                folder: config_dir,
                launch_args: settings.launch_args.clone(),
                env: account.environment(),
            },
            env: account.environment(),
            arguments: vanish_codex::tokenize(&settings.launch_args),
            code_mode: variables
                .iter()
                .rev()
                .find(|var| var.name == CODE_MODE)
                .filter(|var| !var.sensitive)
                .and_then(|var| match var.value.as_str() {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                }),
            folder: folder.to_owned(),
            known: Mutex::default(),
            settings: settings.clone(),
            account,
            claude,
        }
    }

    #[must_use]
    pub fn account(&self) -> &Account {
        &self.account
    }

    /// The account's environment; its `PATH` includes the folders of the vendor's installer.
    #[must_use]
    pub fn environment(&self) -> &Env {
        &self.env
    }

    /// The `claude` to start, looked up now: an update may have moved it.
    #[must_use]
    pub fn executable(&self) -> PathBuf {
        executable::resolve(&self.binary, &self.env)
    }

    pub(crate) fn program_name(&self) -> &str {
        &self.binary
    }

    /// The modes the user's Claude settings turn off in a folder. Settings that cannot be read
    /// turn nothing off: a session says itself when Claude refuses a mode.
    pub(crate) async fn mode_limits(&self, cwd: &Path) -> Vec<ProviderRuntimeModeLimit> {
        let settings = self.launch_settings(Some(cwd)).unwrap_or_default();
        let found = self
            .claude
            .mode_availability(&self.account, Some(cwd), &settings)
            .await;
        let source = found
            .inspect_err(|error| tracing::debug!(%error, "could not read claude's settings"))
            .ok()
            .and_then(|found| found.auto_disabled_by);
        let reason = source.map(|source| match source {
            SettingsSource::Managed => ProviderRuntimeModeLimitReason::ManagedSettings,
            SettingsSource::User => ProviderRuntimeModeLimitReason::UserSettings,
            SettingsSource::Project => ProviderRuntimeModeLimitReason::ProjectSettings,
            SettingsSource::Other => ProviderRuntimeModeLimitReason::Settings,
        });
        reason
            .into_iter()
            .map(|reason| ProviderRuntimeModeLimit {
                mode: RuntimeMode::Auto,
                reason,
            })
            .collect()
    }

    #[must_use]
    pub fn claude_settings(&self) -> &ClaudeSettings {
        &self.settings
    }

    /// What `--settings` of the launch arguments holds for a folder.
    ///
    /// # Errors
    ///
    /// When it is not a settings object or its file cannot be read.
    pub fn launch_settings(
        &self,
        cwd: Option<&Path>,
    ) -> Result<Map<String, Value>, LaunchSettingsError> {
        let settings = launch::settings(&self.arguments, cwd, &env::home(&self.env))?;
        Ok(settings.unwrap_or_default())
    }

    /// What a chat in a folder is started with. Reads the files the launch arguments name.
    pub(crate) fn chat(&self, cwd: Option<&Path>) -> Result<Chat, LaunchArgumentError> {
        let mut chat = launch::chat(&self.arguments, cwd, &env::home(&self.env))?;
        // In the Agent SDK this opt-in only counts in settings.env. Never
        // copy the whole process environment or replace explicit --settings.
        if let Some(enabled) = self.code_mode
            && let Some(env) = chat
                .settings
                .entry("env")
                .or_insert_with(|| json!({}))
                .as_object_mut()
        {
            env.entry(CODE_MODE)
                .or_insert_with(|| json!(if enabled { "1" } else { "0" }));
        }
        let window = self.settings.auto_compact_window.trim();
        if !window.is_empty() {
            let number = window.parse::<u64>().map_or(Value::Null, Value::from);
            chat.settings.insert("autoCompactWindow".to_owned(), number);
            // Claude Code ranks this variable above the setting.
            let env = chat.settings.entry("env").or_insert_with(|| json!({}));
            if let Some(env) = env.as_object_mut() {
                env.insert("CLAUDE_CODE_AUTO_COMPACT_WINDOW".to_owned(), json!(window));
            }
        }
        Ok(chat)
    }

    /// How much of a model's context Claude Code fills before it compacts, when the user chose it.
    /// `started_with` are the settings of [`Self::chat`].
    pub(crate) fn compact_window(
        &self,
        started_with: &Map<String, Value>,
        cwd: Option<&Path>,
    ) -> Option<u64> {
        let name = "autoCompactWindow";
        let chosen = started_with.get(name).cloned();
        chosen.or_else(|| self.sources.setting(cwd, name))?.as_u64()
    }

    /// How long Claude Code keeps a subagent's prompt cached, when the user chose it.
    pub(crate) fn subagent_cache(&self, cwd: Option<&Path>) -> Option<String> {
        let known = |value: &str| matches!(value, "5m" | "1h").then(|| value.to_owned());
        if let Some(chosen) =
            env::get(&self.env, "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL").and_then(known)
        {
            return Some(chosen);
        }
        self.sources
            .setting(cwd, "subagentPromptCacheTtl")
            .and_then(|value| known(value.as_str()?))
    }

    pub(crate) fn worker(&self) -> &Claude {
        &self.claude
    }

    /// Accounts with the same key can continue each other's threads.
    #[must_use]
    pub fn continuation_key(&self) -> String {
        self.account.continuation_key()
    }

    pub(crate) fn own_folder(&self) -> Option<PathBuf> {
        self.account.config_dir.clone()
    }

    /// The folder whose sign-in the account uses.
    #[must_use]
    pub fn sign_in_folder(&self) -> PathBuf {
        self.account.resolved_config_dir()
    }

    fn lock(&self) -> MutexGuard<'_, Known> {
        // Every change replaces a whole value.
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Forgets what the program said, after its sign-in may have changed.
    pub(crate) fn forget(&self) {
        self.lock().report = None;
    }

    /// The models for sessions in a folder. Cloud accounts need the names their program lists.
    #[must_use]
    pub fn catalog(&self, cwd: Option<&Path>) -> ClaudeCatalog {
        let catalog = ClaudeCatalog::new(&self.settings.custom_models, snapshot::clock());
        if cwd.is_some_and(folder_changes_models) {
            return catalog;
        }
        catalog.with_routes(&self.lock().models).into_owned()
    }

    /// The skills for a folder, with their files. Reads the disk.
    #[must_use]
    pub fn skills(&self, cwd: Option<&Path>) -> Vec<ServerProviderSkill> {
        self.sources.skills(cwd)
    }

    fn blank(&self, mut provider: ServerProvider) -> ServerProvider {
        Presentation {
            interaction_mode_toggle: Some(true),
            reports_context_window: Some(true),
            ..Presentation::default()
        }
        .apply(&mut provider);
        provider.setup = Some(self.setup.clone());
        provider.investigates_checkout = Some(true);
        let catalog = ClaudeCatalog::new(&[], snapshot::clock());
        provider.models = with_own_models(catalog.all(), &self.settings.custom_models);
        provider
    }

    /// What is shown before the first check.
    pub(crate) fn pending(&self, provider: ServerProvider) -> ServerProvider {
        ServerProvider {
            message: Some(
                "Claude provider status has not been checked in this session yet.".to_owned(),
            ),
            ..self.blank(provider)
        }
    }

    pub(crate) fn disabled(&self, provider: ServerProvider) -> ServerProvider {
        ServerProvider {
            enabled: false,
            status: State::Disabled,
            message: Some("Claude is disabled in Vanish settings.".to_owned()),
            ..self.blank(provider)
        }
    }

    fn limit(&self, usual: Duration) -> Duration {
        process::limit("CLAUDE", usual, &self.env)
    }

    async fn version(&self) -> Result<process::Output, RunError> {
        let env = env::for_probe(&self.env);
        let program = process::find(&self.binary, &env);
        process::run(
            process::command(&program, &["--version"], &env, &self.folder),
            self.limit(VERSION_LIMIT),
        )
        .await
    }

    /// Hands key and address of the launch arguments over in a file only the user can read,
    /// because every program can see the arguments of others.
    fn launch_file(&self) -> Result<Option<tempfile::NamedTempFile>, std::io::Error> {
        let env = launch::sign_in(&self.arguments, &env::home(&self.env));
        if env.is_empty() {
            return Ok(None);
        }
        let mut file = tempfile::Builder::new()
            .prefix("vanish-claude-")
            .suffix(".json")
            .tempfile()?;
        serde_json::to_writer(&mut file, &json!({ "disableAllHooks": true, "env": env }))?;
        Ok(Some(file))
    }

    async fn ask(&self, cwd: &Path, ask: Ask) -> Result<Report, ReportError> {
        let file = self.launch_file()?;
        let options = ProbeOptions {
            account: self.account.clone(),
            executable: self.executable(),
            cwd: Some(cwd.to_owned()),
            settings_file: file.as_ref().map(|file| file.path().to_owned()),
            without_mcp: !has_managed_mcp(),
            env: vec![("MISE_OFFLINE".to_owned(), "1".to_owned())],
        };
        let start = async {
            let probe = self.claude.probe(&options).await?;
            let mut init = probe.initialization().await?;
            Ok::<_, ReportError>((
                probe,
                Report {
                    account: init["account"].take(),
                    commands: commands(&init["commands"]),
                    models: reported_models(&init["models"]),
                    usage: None,
                },
            ))
        };
        let (probe, mut report): (Probe, Report) =
            tokio::time::timeout(self.limit(REPORT_LIMIT), start)
                .await
                .map_err(|_| ReportError::Timeout)??;
        if ask != Ask::Commands {
            let asked = now();
            match tokio::time::timeout(USAGE_LIMIT, probe.usage()).await {
                Ok(Ok(usage)) => report.usage = Some((asked, usage)),
                Ok(Err(error)) => tracing::debug!(%error, "claude did not report its usage"),
                Err(_) => tracing::debug!("claude did not report its usage in time"),
            }
        }
        // Only a check for the machine refreshes the list the program keeps of a gateway.
        let wait = if ask == Ask::All {
            gateway_wait(|name| self.machine_variable(name))
        } else {
            Duration::ZERO
        };
        probe.end_after(wait);
        Ok(report)
    }

    /// A variable as Claude Code sees it on the whole machine: an organization's settings come
    /// before the launch arguments, those before the user's settings and the environment.
    fn machine_variable(&self, name: &str) -> Option<String> {
        let (user, managed) = self.sources.settings();
        let text = |value: &Value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let launched = launch::sign_in(&self.arguments, &env::home(&self.env));
        managed
            .iter()
            .rev()
            .find_map(|settings| variable(settings, name))
            .or_else(|| launched.get(name))
            .or_else(|| variable(user.as_ref()?, name))
            .map(text)
            .or_else(|| env::get(&self.env, name).map(str::to_owned))
    }

    fn effort_caps(&self) -> Vec<EffortCap> {
        let (user, managed) = self.sources.settings();
        user.iter()
            .chain(&managed)
            .filter_map(EffortCap::read)
            .collect()
    }

    /// The report of the last minutes, or a new one. After a failure the last good one stands in
    /// once, without its usage.
    async fn report(&self) -> Result<Report, ReportError> {
        if let Some((report, Some(asked))) = &self.lock().report
            && asked.elapsed() < REPORT_KEPT
        {
            return Ok(report.clone());
        }
        match self.ask(&self.folder, Ask::All).await {
            Ok(report) => {
                let mut known = self.lock();
                known.models.clone_from(&report.models);
                known.report = Some((report.clone(), report.usage.is_some().then(Instant::now)));
                Ok(report)
            }
            Err(error) => {
                tracing::warn!(%error, "could not ask claude about the account");
                let last = self.lock().report.take();
                last.map(|(report, _)| Report {
                    usage: None,
                    ..report
                })
                .ok_or(error)
            }
        }
    }

    /// Asks the program how the account is doing. `fresh` does not accept an earlier answer.
    pub(crate) async fn check(&self, provider: ServerProvider, fresh: bool) -> ServerProvider {
        if fresh && let Some((_, asked)) = &mut self.lock().report {
            *asked = None;
        }
        let mut provider = ServerProvider {
            installed: true,
            status: State::Error,
            ..self.blank(provider)
        };
        let mut report = pin!(self.report());
        let mut early = None;
        let version = {
            let mut version = pin!(self.version());
            loop {
                tokio::select! {
                    version = &mut version => break version,
                    answer = &mut report, if early.is_none() => early = Some(answer),
                }
            }
        };
        let version = match version {
            Ok(version) => version,
            Err(error) => {
                tracing::warn!(%error, "claude --version failed");
                provider.installed = !matches!(error, RunError::NotFound);
                provider.message = Some(
                    match error {
                        RunError::NotFound => "Claude Agent CLI (`claude`) was not found on PATH.",
                        RunError::Timeout => "Claude Agent CLI is installed but failed to run. Timed out while running command.",
                        _ => "Failed to execute Claude Agent CLI health check.",
                    }
                    .to_owned(),
                );
                return provider;
            }
        };
        if version.code != Some(0) {
            provider.message = Some("Claude Agent CLI is installed but failed to run.".to_owned());
            return provider;
        }
        provider.version = version::first_in(&format!("{}\n{}", version.stdout, version.stderr));
        let report = match early {
            Some(report) => report,
            None => report.await,
        };
        self.describe(provider, report)
    }

    fn describe(
        &self,
        mut provider: ServerProvider,
        report: Result<Report, ReportError>,
    ) -> ServerProvider {
        let own = &self.settings.custom_models;
        let catalog = ClaudeCatalog::new(own, snapshot::clock());
        let installed = provider.version.as_deref();
        let listed = report
            .as_ref()
            .map(|report| report.models.as_slice())
            .unwrap_or_default();
        let reported = catalog.reported(own, listed);
        let shipped = ClaudeCatalog::new(&[], snapshot::clock()).for_version(installed);
        provider.models = with_own_models([shipped, reported.models].concat(), own);
        if report.is_ok() {
            catalog.cap_effort(&mut provider.models, &self.effort_caps());
        }
        let missing = catalog.update_required(installed);
        provider.update_required_models = (!missing.is_empty()).then_some(missing);
        let commands = report
            .as_ref()
            .map(|report| report.commands.clone())
            .unwrap_or_default();
        provider.slash_commands =
            distinct([snapshot::compact_command()].into_iter().chain(commands));

        let report = match report {
            Ok(report) => report,
            Err(error) => {
                provider.status = State::Warning;
                provider.message = Some(match error {
                    ReportError::Timeout => format!(
                        "Timed out after {}s while checking Claude account status.",
                        self.limit(REPORT_LIMIT).as_secs()
                    ),
                    ReportError::Host(why @ (HostError::NotInstalled | HostError::NoGlibc)) => {
                        why.to_string()
                    }
                    _ => "Claude Agent CLI failed while checking account status.".to_owned(),
                });
                return provider;
            }
        };
        let endpoint = custom_endpoint(self.machine_variable("ANTHROPIC_BASE_URL").as_deref());
        if endpoint.is_none() && signed_in::is_signed_out(&report.account) {
            provider.auth = snapshot::auth(Auth::Unauthenticated);
            provider.message = Some(self.signed_out_message());
            return provider;
        }
        provider.status = State::Ready;
        provider.auth = signed_in::describe(&report.account, endpoint.as_ref());
        provider.message = catalog.upgrade_message(installed, None);
        provider.usage_limits = Some(match report.usage {
            Some((asked, usage)) => usage::claude(asked, &usage),
            None => usage::unavailable(provider.checked_at.clone(), usage::ProbeFailed, None),
        });
        // Claude Code lists a gateway's models only once it has stored them. Anthropic's own list
        // is always complete.
        provider.models_incomplete =
            (endpoint.is_some() && !reported.has_other_models).then_some(true);
        provider
    }

    fn signed_out_message(&self) -> String {
        if env::get(&self.env, "CLAUDE_CONFIG_DIR").is_some() {
            return self.account.signed_out_message(&self.folder);
        }
        "Claude Code is not signed in. Sign in to Claude Code in this provider's settings, or run `claude auth login`, then try again.".to_owned()
    }

    /// Reads only the usage and who it belongs to.
    pub(crate) async fn check_usage(
        &self,
    ) -> (ServerProviderUsageLimits, Option<ServerProviderAuth>) {
        let asked = now();
        let failed = |asked| usage::unavailable(asked, usage::ProbeFailed, None);
        let report = match self.ask(&self.folder, Ask::Usage).await {
            Ok(report) => report,
            Err(error) => {
                tracing::debug!(%error, "claude did not report its usage");
                return (failed(asked), None);
            }
        };
        let who = signed_in::email(&report.account).map(|email| ServerProviderAuth {
            email: Some(email),
            ..snapshot::auth(Auth::Authenticated)
        });
        let limits = match report.usage {
            Some((asked, usage)) => usage::claude(asked, &usage),
            None => failed(asked),
        };
        (limits, who)
    }

    /// The skills and commands of a folder.
    pub(crate) async fn scan(&self, cwd: &Path) -> FolderScan {
        let (sources, folder) = (self.sources.clone(), cwd.to_owned());
        let read =
            tokio::task::spawn_blocking(move || (sources.skills(Some(&folder)), folder.exists()));
        let (skills, exists) = read.await.unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the skills of a folder");
            (Vec::new(), true)
        });
        // A deleted worktree never answers; asking again would not help.
        if !exists {
            return FolderScan {
                skills,
                commands: None,
                pending: false,
            };
        }
        let report = self.ask(cwd, Ask::Commands).await;
        let commands = report
            .inspect_err(
                |error| tracing::debug!(%error, "claude did not list the commands of a folder"),
            )
            .ok()
            .map(|report| {
                distinct(
                    [snapshot::compact_command()]
                        .into_iter()
                        .chain(report.commands),
                )
            });
        FolderScan {
            skills,
            pending: commands.is_none(),
            commands,
        }
    }
}
