//! One Codex account: its folder, how it is doing, its models and skills. Everything is asked of
//! the user's own `codex app-server`. Replaces `CodexProvider.ts` and `CodexDriver.ts`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use tokio::time::{Instant, timeout_at};
use url::Url;
use vanish_codex::protocol::{Account as Login, GetAccountResponse, SkillMetadata};
use vanish_codex::{AccountUsage, Codex, Error, HomeError, HomeLayout, Launch};
use vanish_contracts::{
    CodexSettings, CodexSettingsSetupMode, CustomModelSetting, ProviderOptionDescriptor,
    RuntimeMode, ServerProvider, ServerProviderAuth, ServerProviderAuthStatus as Auth,
    ServerProviderModel, ServerProviderRuntimePaths, ServerProviderSetup, ServerProviderSkill,
    ServerProviderSlashCommand, ServerProviderSlashCommandInput, ServerProviderState as State,
    ServerProviderUsageLimits,
};

use crate::env::{self, Env};
use crate::instances::Instance;
use crate::models::{self, codex_family, codex_update_required, with_custom_models};
use crate::plan::{self, Plan};
use crate::snapshot::{self, Presentation, now};
use crate::{process, regex, usage};

const CHECK_LIMIT: Duration = Duration::from_secs(20);
/// Kept free at the end of a check, so that a slow optional answer cannot cost the others.
const MARGIN: Duration = Duration::from_millis(250);
const CONFIG_LIMIT: Duration = Duration::from_secs(3);
const VERSION_LIMIT: Duration = Duration::from_secs(4);
const PLAN_FAILED: &str =
    "Could not check Codex right now. Retry, or reconnect in provider settings.";
/// Long enough for a burst of requests; Windows cannot replace a program that is running.
const KEPT_FOR: Duration = Duration::from_secs(30);

// The whole output, so that another program's banner cannot supply a version.
regex!(
    CLI_VERSION,
    r"^(?:codex-cli[ \t]+)?v?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)[ \t]*(?:\r?\n)?$"
);

/// One Codex account of the settings.
#[derive(Debug)]
pub struct CodexAccount {
    settings: CodexSettings,
    env: Env,
    launch: Launch,
    layout: HomeLayout,
    setup: ServerProviderSetup,
    /// Set for an account that signs in to Vanish with ChatGPT instead of to Codex.
    plan: Option<Plan>,
    process: Kept,
}

/// The app-server answering questions about the account. It stops shortly after the last one.
#[derive(Default)]
struct Kept(std::sync::Arc<tokio::sync::Mutex<Option<(Codex, u64)>>>);

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Kept")
    }
}

impl Kept {
    /// The running process, or a new one. `fresh` always starts one: a process answers with the
    /// sign-in and the config it started with.
    async fn get(&self, launch: &Launch, fresh: bool) -> Result<Codex, Error> {
        let mut kept = self.0.lock().await;
        let uses = match &mut *kept {
            Some((codex, uses)) if !fresh => {
                *uses += 1;
                let (codex, uses) = (codex.clone(), *uses);
                self.stop_later(uses);
                return Ok(codex);
            }
            Some((_, uses)) => *uses + 1,
            None => 0,
        };
        *kept = None;
        let (codex, _) = Codex::spawn(launch).await?;
        *kept = Some((codex.clone(), uses));
        self.stop_later(uses);
        Ok(codex)
    }

    fn stop_later(&self, used: u64) {
        let kept = std::sync::Arc::downgrade(&self.0);
        tokio::spawn(async move {
            tokio::time::sleep(KEPT_FOR).await;
            if let Some(kept) = kept.upgrade() {
                kept.lock().await.take_if(|(_, uses)| *uses == used);
            }
        });
    }

    async fn stop(&self) {
        *self.0.lock().await = None;
    }
}

struct Report {
    account: GetAccountResponse,
    version: Option<String>,
    /// `None` when Codex did not list them in time.
    models: Option<Vec<ServerProviderModel>>,
    config: Option<Value>,
    /// Whether requests spend the plan of the sign-in.
    native: bool,
    usage: Option<Result<AccountUsage, String>>,
    skills: Vec<ServerProviderSkill>,
    modes: Option<Vec<RuntimeMode>>,
}

/// Where the config sends model requests. `Err` when that cannot be read, `Ok(None)` for
/// OpenAI's own address.
fn base_url(config: &Value) -> Result<Option<&str>, ()> {
    let text = |value: &'_ Value| value.is_null() || value.is_string();
    let provider = &config["model_provider"];
    let own = &config["openai_base_url"];
    if !config.is_object() || !text(provider) || !text(own) {
        return Err(());
    }
    let provider = provider.as_str().unwrap_or("openai");
    if provider == "openai" {
        return Ok(own.as_str().filter(|url| !url.is_empty()));
    }
    let entry = config["model_providers"]
        .get(provider)
        .filter(|entry| entry.is_object())
        .ok_or(())?;
    if text(&entry["base_url"]) {
        Ok(entry["base_url"].as_str())
    } else {
        Err(())
    }
}

fn is_openai(config: &Value) -> bool {
    match base_url(config) {
        Err(()) => false,
        Ok(None) => true,
        Ok(Some(url)) => Url::parse(url).is_ok_and(|url| {
            url.scheme() == "https"
                && matches!(url.host_str(), Some("api.openai.com" | "chatgpt.com"))
        }),
    }
}

fn custom_endpoint(config: &Value) -> Option<String> {
    let url = Url::parse(base_url(config).ok()??).ok()?;
    (matches!(url.scheme(), "http" | "https") && !is_openai(config))
        .then(|| url.origin().ascii_serialization())
}

/// A stored sign-in does not mean that requests spend its plan.
fn spends_plan(account: &GetAccountResponse, config: &Value) -> bool {
    account.requires_openai_auth
        && !matches!(account.account, Some(Login::ApiKey))
        && is_openai(config)
}

fn plan_label(plan: &str) -> Option<&'static str> {
    Some(match plan {
        "free" => "ChatGPT Free Subscription",
        "go" => "ChatGPT Go Subscription",
        "plus" => "ChatGPT Plus Subscription",
        "pro" => "ChatGPT Pro 200 Subscription",
        "prolite" => "ChatGPT Pro 100 Subscription",
        "promax" => "ChatGPT Pro 500 Subscription",
        "self_serve_business_prolite" => "ChatGPT Business Premium Subscription",
        "team" | "self_serve_business_usage_based" | "business" => "ChatGPT Business Subscription",
        "ent26" | "enterprise_cbp_automation" | "enterprise_cbp_usage_based" | "enterprise" => {
            "ChatGPT Enterprise Subscription"
        }
        "edu" | "edu_plus" | "edu_pro" => "ChatGPT Edu Subscription",
        "unknown" => "ChatGPT Subscription",
        _ => return None,
    })
}

/// Who is signed in. The plan of a usage answer is newer than the one in the sign-in.
fn signed_in_as(account: &Login, usage: Option<&AccountUsage>) -> ServerProviderAuth {
    let (kind, label, email) = match account {
        Login::ApiKey => ("apiKey", Some("OpenAI API Key"), None),
        Login::AmazonBedrock { .. } => ("amazonBedrock", Some("Amazon Bedrock"), None),
        Login::Gcp => ("gcp", Some("Google Cloud Vertex AI"), None),
        Login::Chatgpt {
            email, plan_type, ..
        } => {
            let newer = usage
                .and_then(|usage| usage.plan_type.as_deref())
                .filter(|plan| *plan != "unknown")
                .and_then(plan_label);
            (
                "chatgpt",
                newer.or_else(|| plan_label(plan_type.as_str())),
                email.clone(),
            )
        }
        Login::Unknown => return snapshot::auth(Auth::Authenticated),
    };
    ServerProviderAuth {
        r#type: Some(kind.to_owned()),
        label: label.map(str::to_owned),
        email: email.filter(|email| !email.is_empty()),
        workspace_id: usage
            .and_then(|usage| usage.account_id.as_deref())
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
        ..snapshot::auth(Auth::Authenticated)
    }
}

fn usage_failure(error: &Error) -> String {
    match error {
        Error::Request { code, .. } => format!("Codex could not read usage (JSON-RPC {code})."),
        Error::Spawn { .. } => "Codex could not be started to read usage.".to_owned(),
        Error::Exited { .. } => "Codex exited before it could report usage.".to_owned(),
        _ => "Codex did not answer the usage request.".to_owned(),
    }
}

/// The modes whose sandbox an organization's rules allow.
fn runtime_modes(allowed: &[String]) -> Option<Vec<RuntimeMode>> {
    let sandbox = |mode| match mode {
        RuntimeMode::ApprovalRequired => "read-only",
        RuntimeMode::AutoAcceptEdits | RuntimeMode::Auto => "workspace-write",
        RuntimeMode::FullAccess => "danger-full-access",
    };
    let modes: Vec<_> = RuntimeMode::ALL
        .iter()
        .copied()
        .filter(|mode| allowed.iter().any(|allowed| allowed == sandbox(*mode)))
        .collect();
    (!modes.is_empty()).then_some(modes)
}

fn skill(skill: SkillMetadata) -> ServerProviderSkill {
    let text = |text: Option<String>| text.filter(|text| !text.is_empty());
    let (display_name, short) = skill.interface.map_or((None, None), |shown| {
        (shown.display_name, shown.short_description)
    });
    ServerProviderSkill {
        name: skill.name,
        description: text(Some(skill.description)),
        path: skill.path,
        scope: Some(skill.scope.as_str().to_owned()),
        enabled: skill.enabled,
        display_name: text(display_name),
        short_description: text(skill.short_description.or(short)),
        user_invocation_only: None,
        user_invocable: None,
    }
}

fn slash_commands() -> Vec<ServerProviderSlashCommand> {
    let command = |name: &str, description: &str, hint: &str| ServerProviderSlashCommand {
        name: name.to_owned(),
        description: Some(description.to_owned()),
        input: Some(ServerProviderSlashCommandInput {
            hint: hint.to_owned(),
        }),
    };
    vec![
        snapshot::compact_command(),
        command(
            "goal",
            "Set a goal Codex keeps working toward until it is done",
            "Objective, or pause, resume, clear",
        ),
    ]
}

/// The listed models with the user's own. Those borrow the options of the first listed one.
fn with_own_models(
    listed: Vec<ServerProviderModel>,
    own: &[CustomModelSetting],
    service_tier: Option<&str>,
) -> Vec<ServerProviderModel> {
    let borrowed = listed.iter().find_map(|model| model.capabilities.clone());
    let mut models = with_custom_models(listed, own, borrowed.as_ref());
    for model in models.iter_mut().filter(|model| model.is_custom) {
        let Some(options) = model
            .capabilities
            .as_mut()
            .and_then(|c| c.option_descriptors.as_mut())
        else {
            continue;
        };
        options.retain(|option| {
            !matches!(option, ProviderOptionDescriptor::Select(select) if select.id == "cyberAccessProgram")
        });
        for option in options {
            let ProviderOptionDescriptor::Select(select) = option else {
                continue;
            };
            let Some(tier) = service_tier.filter(|_| select.id == "serviceTier") else {
                continue;
            };
            let wanted = |id: &str| id == tier || (tier == "fast" && id == "priority");
            let Some(tier) = select
                .options
                .iter()
                .map(|o| &o.id)
                .find(|id| wanted(id))
                .cloned()
            else {
                continue;
            };
            for choice in &mut select.options {
                choice.is_default = (choice.id == tier).then_some(true);
            }
            select.current_value = Some(tier);
        }
    }
    models
}

/// Waits for an answer until `limit`; `None` when it is late.
async fn in_time<T>(
    limit: Instant,
    answer: impl Future<Output = Result<T, Error>>,
) -> Result<Option<T>, Error> {
    timeout_at(limit, answer).await.ok().transpose()
}

impl CodexAccount {
    /// # Errors
    /// When the account's folder cannot be set up.
    pub(crate) fn new(
        instance: &Instance,
        settings: &CodexSettings,
        base: &Env,
        folder: &Path,
        plans: &Path,
    ) -> Result<Self, HomeError> {
        let variables = instance.config.environment.as_deref().unwrap_or_default();
        let mut env = env::for_instance(base, variables);
        env::add_vendor_folders(&mut env);
        let user = env::home(base);
        let home = Some(settings.home_path.as_str())
            .filter(|home| !home.trim().is_empty())
            .or_else(|| env::get(&env, "CODEX_HOME"))
            .unwrap_or_default();
        let id = instance.id.as_str();
        let managed = settings.setup_mode == Some(CodexSettingsSetupMode::Managed);
        // Two ids can differ in case only, which Windows folders do not.
        let own = managed.then(|| {
            plans.join(format!(
                "{}-{}",
                id.to_lowercase(),
                &crate::short_hash(id.as_bytes())[..8]
            ))
        });
        let shadow = match &own {
            // Such an account keeps nothing of its own in the folder that others use.
            Some(own) if settings.shadow_home_path.trim().is_empty() && id != "codex" => {
                own.join("codex").to_string_lossy().into_owned()
            }
            _ => settings.shadow_home_path.clone(),
        };
        let layout = HomeLayout::new(home, &shadow, &user);
        if instance.enabled {
            layout.materialize()?;
        }
        let binary = settings.binary_path.trim();
        let mut launch = Launch {
            binary: env::expand_home(binary, &user)
                .to_string_lossy()
                .into_owned(),
            launch_args: settings.launch_args.clone(),
            env: env.clone().into_iter().collect(),
            clear_env: true,
            ..Launch::new(folder)
        };
        layout.apply(&mut launch);
        Ok(Self {
            setup: ServerProviderSetup {
                can_authenticate: true,
                // The vendor's installer puts `codex` on PATH and fills no other place.
                can_install: matches!(binary, "" | "codex"),
                documentation_url: None,
            },
            settings: settings.clone(),
            env,
            launch,
            layout,
            plan: own
                .filter(|_| instance.enabled)
                .map(|own| Plan::open(&own.join("chatgpt"))),
            process: Kept::default(),
        })
    }

    /// How to start `codex` for this account in a folder.
    #[must_use]
    pub fn launch(&self, folder: &Path) -> Launch {
        Launch {
            cwd: folder.to_owned(),
            ..self.launch.clone()
        }
    }

    pub(crate) fn environment(&self) -> &Env {
        &self.env
    }

    pub(crate) fn program_name(&self) -> &str {
        if self.launch.binary.is_empty() {
            "codex"
        } else {
            &self.launch.binary
        }
    }

    fn limit(&self, usual: Duration) -> Duration {
        process::limit("CODEX", usual, self.environment())
    }

    pub(crate) fn plan(&self) -> Option<&Plan> {
        self.plan.as_ref()
    }

    /// How to start `codex` for work of this account, as [`Self::launch`], with the token of a
    /// ChatGPT sign-in where the account has one. Start it right away: the token does not last.
    ///
    /// # Errors
    ///
    /// When the user has to sign in first.
    pub async fn ready(&self, folder: &Path) -> Result<Launch, Error> {
        let launch = self.launch(folder);
        match &self.plan {
            Some(plan) => Ok(plan.ready(launch).await?.launch),
            None => Ok(launch),
        }
    }

    fn probe_launch(&self) -> Launch {
        let mut launch = self.launch.clone();
        launch.env = env::for_probe(&launch.env.into_iter().collect())
            .into_iter()
            .collect();
        launch
    }

    /// Accounts with the same key can continue each other's threads.
    #[must_use]
    pub fn continuation_key(&self) -> String {
        self.layout.continuation_key()
    }

    /// Without a shadow home, whose layout makes both folders.
    pub(crate) fn own_folder(&self) -> Option<PathBuf> {
        let settings = &self.settings;
        let alone =
            !settings.home_path.trim().is_empty() && settings.shadow_home_path.trim().is_empty();
        (alone && self.plan.is_none()).then(|| self.sign_in_folder())
    }

    /// The file with the user's own settings for `codex`, which accounts can share.
    #[must_use]
    pub fn config_file(&self) -> PathBuf {
        self.layout.shared_home().join("config.toml")
    }

    /// The folder whose sign-in the account uses.
    #[must_use]
    pub fn sign_in_folder(&self) -> PathBuf {
        self.launch
            .home
            .clone()
            .unwrap_or_else(|| self.layout.shared_home().to_owned())
    }

    /// Ends the process that answers questions about the account, before the program is
    /// replaced or the sign-in changes.
    pub(crate) async fn release(&self) {
        self.process.stop().await;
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
        provider.models = with_own_models(Vec::new(), &self.settings.custom_models, None);
        provider.slash_commands = slash_commands();
        provider
    }

    /// What is shown before the first check.
    pub(crate) fn pending(&self, provider: ServerProvider) -> ServerProvider {
        with_shipped_models(ServerProvider {
            message: Some(
                "Codex provider status has not been checked in this session yet.".to_owned(),
            ),
            ..self.blank(provider)
        })
    }

    pub(crate) fn disabled(&self, provider: ServerProvider) -> ServerProvider {
        with_shipped_models(ServerProvider {
            enabled: false,
            status: State::Disabled,
            message: Some("Codex is disabled in Vanish settings.".to_owned()),
            slash_commands: Vec::new(),
            ..self.blank(provider)
        })
    }

    async fn ask(&self, limit: Instant) -> Result<Report, Error> {
        let mut launch = self.probe_launch();
        if let Some(plan) = &self.plan {
            launch = plan.ready(launch).await?.launch;
        }
        let codex = self.process.get(&launch, true).await?;
        let account = codex.account().await?;
        let version = codex.version().map(str::to_owned);
        if signed_out(&account) {
            return Ok(Report {
                account,
                version,
                models: Some(Vec::new()),
                config: None,
                native: false,
                usage: None,
                skills: Vec::new(),
                modes: None,
            });
        }
        let folder = launch.cwd.to_string_lossy().into_owned();
        let short = limit.min(Instant::now() + CONFIG_LIMIT);
        let (skills, models, (config, native, usage), modes) = tokio::try_join!(
            in_time(limit, codex.skills(&folder)),
            in_time(limit, codex.models()),
            async {
                // The shared list must not take over the config of some project.
                let config = in_time(short, codex.read_config(None)).await.ok().flatten();
                let native = config
                    .as_ref()
                    .is_some_and(|c| spends_plan(&account, &c.raw));
                let usage = if native {
                    Some(read_usage(&codex, limit).await)
                } else {
                    None
                };
                Ok((config.map(|config| config.raw), native, usage))
            },
            async {
                Ok(in_time(short, codex.allowed_sandbox_modes())
                    .await
                    .ok()
                    .flatten()
                    .flatten())
            },
        )?;
        Ok(Report {
            version,
            models: models.map(|models| models.iter().filter_map(listed_model).collect()),
            config,
            native,
            usage,
            skills: skills.unwrap_or_default().into_iter().map(skill).collect(),
            modes: modes.and_then(|modes| runtime_modes(&modes)),
            account,
        })
    }

    /// Checks an account that spends a ChatGPT plan.
    async fn check_plan(&self, plan: &Plan, provider: ServerProvider) -> ServerProvider {
        let mut provider = self.blank(provider);
        plan::without_unshared(&mut provider);
        provider.models = Vec::new();
        provider.runtime_paths = Some(ServerProviderRuntimePaths {
            home_path: self.layout.shared_home().to_string_lossy().into_owned(),
            shadow_home_path: self
                .launch
                .home
                .as_deref()
                .filter(|home| *home != self.layout.shared_home())
                .map(|home| home.to_string_lossy().into_owned()),
        });
        provider.status = State::Warning;
        provider.installed = process::locate(self.program_name(), &self.env).is_some();
        if !provider.installed {
            provider.auth = snapshot::auth(Auth::Unauthenticated);
            provider.message = Some("Set up Codex to get started.".to_owned());
            return provider;
        }
        provider.version = self.cli_version().await;
        if !plan.describe(&mut provider) {
            return provider;
        }
        let limit = Instant::now() + self.limit(CHECK_LIMIT);
        match timeout_at(limit, self.ask(limit - MARGIN)).await {
            Ok(Ok(report)) => {
                provider.status = State::Ready;
                provider.version = report.version.or(provider.version);
                provider.skills = report.skills;
                provider.supported_runtime_modes = report.modes;
                provider.models = with_own_models(
                    report.models.unwrap_or_default(),
                    &self.settings.custom_models,
                    None,
                );
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, "codex could not use a ChatGPT connection");
                provider.message = Some(PLAN_FAILED.to_owned());
            }
            Err(_) => {
                self.release().await;
                provider.message = Some(PLAN_FAILED.to_owned());
            }
        }
        let mut provider = with_shipped_models(provider);
        plan::without_unshared(&mut provider);
        provider
    }

    /// Asks the program how the account is doing.
    pub(crate) async fn check(&self, provider: ServerProvider) -> ServerProvider {
        if let Some(plan) = &self.plan {
            return self.check_plan(plan, provider).await;
        }
        let limit = Instant::now() + self.limit(CHECK_LIMIT);
        let mut provider = self.blank(provider);
        let report = match timeout_at(limit, self.ask(limit - MARGIN)).await {
            Ok(Ok(report)) => report,
            Ok(Err(error)) => {
                provider.status = State::Error;
                provider.installed = !matches!(error, Error::Spawn { .. });
                provider.version = if provider.installed {
                    self.cli_version().await
                } else {
                    None
                };
                provider.message = Some(self.failure(&error));
                return with_shipped_models(provider);
            }
            Err(_) => {
                self.release().await;
                provider.installed = true;
                provider.status = State::Error;
                provider.message =
                    Some("Timed out while checking Codex app-server provider status.".to_owned());
                return with_shipped_models(provider);
            }
        };
        provider.installed = true;
        provider.version = report.version;
        provider.skills = report.skills;
        provider.supported_runtime_modes = report.modes;
        provider.status = State::Ready;
        let usage = report.usage.as_ref().and_then(|usage| usage.as_ref().ok());
        provider.auth = match &report.account.account {
            Some(account) => signed_in_as(account, usage),
            None if signed_out(&report.account) => {
                provider.status = State::Error;
                provider.message = Some(self.signed_out_message());
                snapshot::auth(Auth::Unauthenticated)
            }
            None => snapshot::auth(Auth::Unknown),
        };
        provider.usage_limits = Some(usage_limits(
            &provider.checked_at,
            report.native,
            report.usage,
            provider.message.as_deref(),
        ));
        let signed_out = provider.auth.status == Auth::Unauthenticated;
        match &report.config {
            Some(config) => provider.auth.endpoint = custom_endpoint(config),
            None if signed_out => {}
            None => provider.auth.endpoint_unknown = Some(true),
        }
        if report.models.is_none() {
            provider.status = State::Warning;
            if provider.message.is_none() {
                provider.message =
                    Some("Codex did not return its model catalog in time.".to_owned());
            }
        }
        provider.models = with_own_models(
            report.models.unwrap_or_default(),
            &self.settings.custom_models,
            report
                .config
                .as_ref()
                .and_then(|config| config["service_tier"].as_str()),
        );
        with_shipped_models(provider)
    }

    fn failure(&self, error: &Error) -> String {
        if !matches!(error, Error::Spawn { .. }) {
            return format!("Codex app-server provider probe failed: {error}.");
        }
        let binary = &self.launch.binary;
        let hint = if binary == "codex" {
            "Installing ChatGPT or Codex desktop may not add codex to PATH."
        } else {
            "Make sure the configured executable exists and can be run."
        };
        format!(
            "Could not start Codex CLI (`{binary}`). Check Settings → Providers → Codex → Binary path on the server. {hint}"
        )
    }

    fn signed_out_message(&self) -> String {
        let start = "Codex CLI is not signed in. Sign in from Codex's provider settings, or run `codex login`";
        match &self.launch.home {
            Some(home) => format!(
                "{start} with CODEX_HOME set to {}.",
                Value::from(home.to_string_lossy().into_owned())
            ),
            None => format!("{start}."),
        }
    }

    /// Asked when the app-server stops before it says its version.
    async fn cli_version(&self) -> Option<String> {
        let command = self.probe_launch().program(["--version"]);
        let output = process::run(command, self.limit(VERSION_LIMIT))
            .await
            .inspect_err(|error| tracing::debug!(%error, "codex --version failed"))
            .ok()?;
        if output.code != Some(0) {
            return None;
        }
        let version = CLI_VERSION.captures(&output.stdout)?;
        Some(version[1].to_owned())
    }

    /// Reads only the usage and who it belongs to. `None` when nobody is signed in.
    pub(crate) async fn check_usage(
        &self,
    ) -> Option<(ServerProviderUsageLimits, Option<ServerProviderAuth>)> {
        let checked_at = now();
        if self.plan.is_some() {
            return Some((plan::limits(&checked_at), None));
        }
        let limit = Instant::now() + self.limit(CHECK_LIMIT);
        let failed = |message: String| {
            usage::unavailable(checked_at.clone(), usage::ProbeFailed, Some(message))
        };
        let work = async {
            let codex = self.process.get(&self.probe_launch(), false).await?;
            let (account, config) = tokio::join!(
                codex.account(),
                in_time(Instant::now() + CONFIG_LIMIT, codex.read_config(None))
            );
            let account = account?;
            if signed_out(&account) {
                return Ok(None);
            }
            let who = |usage| {
                account
                    .account
                    .as_ref()
                    .map(|account| signed_in_as(account, usage))
            };
            let Ok(Some(config)) = config else {
                return Ok(Some((
                    failed("Codex did not answer the config request.".to_owned()),
                    who(None),
                )));
            };
            if !spends_plan(&account, &config.raw) {
                let limits = usage::unavailable(checked_at.clone(), usage::Unsupported, None);
                return Ok(Some((limits, who(None))));
            }
            Ok(Some(match read_usage(&codex, limit - MARGIN).await {
                Ok(usage) => (usage::codex(checked_at.clone(), &usage), who(Some(&usage))),
                Err(failure) => (failed(failure), who(None)),
            }))
        };
        match timeout_at(limit, work).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(error)) => {
                self.release().await;
                Some((failed(usage_failure(&error)), None))
            }
            Err(_) => Some((
                failed("Codex did not answer the usage request.".to_owned()),
                None,
            )),
        }
    }

    /// The skills Codex finds in a folder, read from disk again.
    pub(crate) async fn skills(&self, folder: &str) -> Result<Vec<ServerProviderSkill>, Error> {
        let launch = self.probe_launch();
        let read = async |fresh| {
            self.process
                .get(&launch, fresh)
                .await?
                .reload_skills(folder)
                .await
        };
        let work = async {
            match read(false).await {
                // The process may have ended meanwhile.
                Err(_) => read(true).await,
                skills => skills,
            }
        };
        let skills = tokio::time::timeout(self.limit(CHECK_LIMIT), work)
            .await
            .map_err(|_| Error::Timeout {
                method: "skills/list".to_owned(),
            })??;
        Ok(skills.into_iter().map(skill).collect())
    }

    /// Spends one credit that resets a usage limit; only ever on the user's command.
    pub(crate) async fn consume_reset_credit(&self, key: &str) -> Result<String, Error> {
        self.process
            .get(&self.probe_launch(), false)
            .await?
            .consume_reset_credit(key)
            .await
    }
}

fn signed_out(account: &GetAccountResponse) -> bool {
    account.account.is_none() && account.requires_openai_auth
}

async fn read_usage(codex: &Codex, limit: Instant) -> Result<AccountUsage, String> {
    match in_time(limit, codex.usage()).await {
        Ok(Some(usage)) => Ok(usage),
        Ok(None) => Err("Codex did not answer the usage request.".to_owned()),
        Err(error) => {
            tracing::debug!(%error, "codex could not read usage");
            Err(usage_failure(&error))
        }
    }
}

fn listed_model(model: &vanish_codex::Model) -> Option<ServerProviderModel> {
    serde_json::to_value(model)
        .and_then(serde_json::from_value)
        .inspect_err(
            |error| tracing::warn!(%error, slug = model.slug, "a model of Codex was left out"),
        )
        .ok()
}

fn with_shipped_models(mut provider: ServerProvider) -> ServerProvider {
    let missing = codex_update_required(
        &provider.models,
        provider.version.as_deref(),
        snapshot::clock(),
    );
    provider.update_required_models = (!missing.is_empty()).then_some(missing);
    if let Some(catalog) = models::catalog("codex") {
        catalog.apply(&mut provider.models, codex_family);
    }
    provider
}

fn usage_limits(
    checked_at: &str,
    native: bool,
    usage: Option<Result<AccountUsage, String>>,
    problem: Option<&str>,
) -> ServerProviderUsageLimits {
    let checked_at = checked_at.to_owned();
    match usage {
        None if !native && problem.is_none() => {
            usage::unavailable(checked_at, usage::Unsupported, None)
        }
        None => usage::unavailable(checked_at, usage::ProbeFailed, problem.map(str::to_owned)),
        Some(Err(failure)) => usage::unavailable(checked_at, usage::ProbeFailed, Some(failure)),
        Some(Ok(usage)) => usage::codex(checked_at, &usage),
    }
}
