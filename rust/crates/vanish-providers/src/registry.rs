//! The accounts of the settings, how each is doing, and who hears about it.
//!
//! Nothing runs by itself: an account is checked when it appears, when the user asks, after
//! something about it changed, and when the server's clock says so.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use indexmap::IndexMap;
use tokio::sync::{OwnedRwLockReadGuard, RwLock, watch};
use vanish_contracts::{
    McpStartupFailure, ProviderConsumeResetCreditOutcome, ProviderConsumeResetCreditResult,
    ProviderInstanceId, ProviderSetupError, RuntimeMode, ServerProvider, ServerProviderAuth,
    ServerProviderAuthStatus as Auth, ServerProviderContinuation, ServerProviderSkill,
    ServerProviderState as State, ServerProviderUpdateState, ServerProviderUpdateStatus,
    ServerProviderUsageLimits, ServerProviderUsageLimitsUnavailableReason as UsageMissing,
    ServerProviderUsageWindow, ServerProviderVersionAdvisoryStatus,
    ServerProviderWorkspaceSnapshot, ServerSettings,
};
use vanish_core::sessions::codex::{CodexAdapter, WeakCodexAdapter};

use crate::antigravity::AntigravityAccount;
use crate::auth::{self, Flow, setup_error};
use crate::claude::ClaudeAccount;
use crate::cli::CliAccount;
use crate::codex::CodexAccount;
use crate::env::Env;
use crate::install::Installs;
use crate::instances::{self, Driver, DriverSettings, Instance};
use crate::maintenance::{Maintenance, Want};
use crate::replay::{ReplayAccount, Scene};
use crate::snapshot::{self, blank, now};
use crate::usage::Live;
use crate::{compat, confine};

/// How long the commands and skills of a folder are good for.
const FOLDER_KEPT_MILLIS: i64 = 5 * 60 * 1000;
/// How long a caller waits for the answer whether there is a newer version.
const ADVISORY_LIMIT: Duration = Duration::from_secs(25);
/// How long a failed check of an account that was fine waits to be repeated before it is shown.
const REPEAT_AFTER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

/// What the accounts need from the server around them.
#[derive(Debug, Clone)]
pub struct Options {
    pub claude: vanish_claude::Claude,
    /// The environment programs are started with.
    pub env: Env,
    /// Reads that environment again, with folders added to the `PATH` since the server started.
    /// May take seconds. See [`Providers::look_again`].
    pub read_again: Option<fn() -> Env>,
    /// Where checks run.
    pub folder: PathBuf,
    /// Where the last check of each account is kept.
    pub cache: PathBuf,
    /// Where the folders of Antigravity accounts are.
    pub profiles: PathBuf,
    /// Offers the replay provider with these scenes, and no other. On development servers only.
    pub replay: Option<Vec<Scene>>,
    /// Refuses accounts that lead anywhere outside of this folder, and never looks for updates.
    /// For tests with fakes of the programs.
    pub only_in: Option<PathBuf>,
}

#[derive(Debug)]
pub(crate) enum Kind {
    Codex(CodexAccount),
    Claude(ClaudeAccount),
    Antigravity(AntigravityAccount),
    Cli(CliAccount),
    Replay(ReplayAccount),
}

/// One account of the settings that this server can use.
#[derive(Debug)]
pub struct Account {
    instance: Instance,
    pub(crate) kind: Kind,
    pub(crate) sign_in: Flow,
    check: Flight,
    usage: Flight,
    /// Whether the first check has ended, however it went.
    checked: AtomicBool,
    live: Mutex<Live>,
}

/// Lets requests that come while a check runs share the next one.
#[derive(Debug, Default)]
struct Flight {
    turn: tokio::sync::Mutex<()>,
    started: AtomicU64,
}

impl Flight {
    /// Runs `work` unless another caller started it after this one asked; then its end is enough.
    async fn run(&self, work: impl Future<Output = ()>) {
        let asked = self.started.load(Ordering::Acquire);
        let _turn = self.turn.lock().await;
        if self.started.load(Ordering::Acquire) == asked {
            self.started.fetch_add(1, Ordering::AcqRel);
            work.await;
        }
    }
}

impl Account {
    fn new(instance: Instance, options: &Options, env: &Env) -> Result<Self, String> {
        let refusal = options
            .only_in
            .as_ref()
            .and_then(|only| confine::refusal(&instance, env, only));
        if let Some(reason) = refusal {
            return Err(reason);
        }
        let folder = options.folder.as_path();
        let kind =
            match &instance.settings {
                // Its tests and screens must not start the user's programs.
                _ if options.replay.is_some() && instance.driver != Driver::Replay => {
                    return Err("This server only runs the replay agent.".to_owned());
                }
                DriverSettings::Codex(settings) => Kind::Codex(
                    CodexAccount::new(&instance, settings, env, folder)
                        .map_err(|error| error.to_string())?,
                ),
                DriverSettings::Claude(settings) => Kind::Claude(ClaudeAccount::new(
                    &instance,
                    settings,
                    env,
                    options.claude.clone(),
                    folder,
                )),
                DriverSettings::Antigravity(settings) => Kind::Antigravity(
                    AntigravityAccount::new(&instance, settings, env, &options.profiles, folder),
                ),
                DriverSettings::Cli(cli, settings) => {
                    Kind::Cli(CliAccount::new(*cli, settings, env, folder))
                }
                DriverSettings::Replay(_) => match &options.replay {
                    Some(scenes) => Kind::Replay(ReplayAccount::new(scenes.clone())),
                    None => {
                        return Err("The replay agent runs on development servers only.".to_owned());
                    }
                },
            };
        let sign_in = Flow::new(&instance.id, auth::methods(&kind));
        // There is nothing to ask.
        let replay = matches!(kind, Kind::Replay(_));
        Ok(Self {
            instance,
            kind,
            sign_in,
            check: Flight::default(),
            usage: Flight::default(),
            checked: AtomicBool::new(replay),
            live: Mutex::default(),
        })
    }

    #[must_use]
    pub fn id(&self) -> &ProviderInstanceId {
        &self.instance.id
    }

    #[must_use]
    pub fn driver(&self) -> Driver {
        self.instance.driver
    }

    #[must_use]
    pub fn enabled(&self) -> bool {
        self.instance.enabled
    }

    pub(crate) fn is_checked(&self) -> bool {
        self.checked.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn claude(&self) -> Option<&ClaudeAccount> {
        if let Kind::Claude(account) = &self.kind {
            Some(account)
        } else {
            None
        }
    }

    #[must_use]
    pub fn codex(&self) -> Option<&CodexAccount> {
        if let Kind::Codex(account) = &self.kind {
            Some(account)
        } else {
            None
        }
    }

    #[must_use]
    pub fn antigravity(&self) -> Option<&AntigravityAccount> {
        if let Kind::Antigravity(account) = &self.kind {
            Some(account)
        } else {
            None
        }
    }

    pub(crate) fn cli(&self) -> Option<&CliAccount> {
        if let Kind::Cli(account) = &self.kind {
            Some(account)
        } else {
            None
        }
    }

    #[must_use]
    pub fn replay(&self) -> Option<&ReplayAccount> {
        if let Kind::Replay(account) = &self.kind {
            Some(account)
        } else {
            None
        }
    }

    /// The environment the account's program is started with.
    #[must_use]
    pub fn environment(&self) -> &Env {
        static NONE: Env = Env::new();
        match &self.kind {
            Kind::Codex(account) => account.environment(),
            Kind::Claude(account) => account.environment(),
            Kind::Antigravity(account) => account.environment(),
            Kind::Cli(account) => &account.env,
            Kind::Replay(_) => &NONE,
        }
    }

    /// The program as the settings name it.
    pub(crate) fn program_name(&self) -> String {
        match &self.kind {
            Kind::Codex(account) => account.program_name().to_owned(),
            Kind::Claude(account) => account.program_name().to_owned(),
            Kind::Antigravity(account) => account.program_name().to_owned(),
            Kind::Cli(account) => account.binary.clone(),
            Kind::Replay(_) => String::new(),
        }
    }

    /// The program to start, looked up now.
    pub(crate) fn executable(&self) -> PathBuf {
        match &self.kind {
            Kind::Claude(account) => account.executable(),
            _ => crate::process::find(&self.program_name(), self.environment()),
        }
    }

    fn has_program(&self) -> bool {
        crate::process::locate(&self.program_name(), self.environment()).is_some()
    }

    /// Whether the vendor's installer would provide the program this account starts.
    pub(crate) fn can_install(&self) -> bool {
        self.enabled() && self.driver() != Driver::Replay && {
            let default = match self.driver() {
                Driver::Codex => "codex",
                Driver::Claude => "claude",
                Driver::Cli(cli) => cli.driver(),
                Driver::Antigravity | Driver::Replay => "agy",
            };
            self.program_name() == default
        }
    }

    /// Accounts with the same key can continue each other's chats.
    #[must_use]
    pub fn continuation_key(&self) -> String {
        match &self.kind {
            Kind::Codex(account) => account.continuation_key(),
            Kind::Claude(account) => account.continuation_key(),
            Kind::Antigravity(account) => account.continuation_key(),
            Kind::Cli(_) | Kind::Replay(_) => {
                format!("{}:instance:{}", self.driver().kind(), self.id())
            }
        }
    }

    /// What tells sign-ins apart: accounts with the same key are the same person at the vendor.
    pub(crate) fn sign_in_key(&self) -> String {
        match &self.kind {
            Kind::Codex(account) => format!("codex:{}", account.sign_in_folder().display()),
            Kind::Claude(account) => format!("claude:{}", account.sign_in_folder().display()),
            Kind::Antigravity(account) => account.continuation_key(),
            Kind::Cli(account) => account.cli.driver().to_owned(),
            Kind::Replay(_) => self.id().to_string(),
        }
    }

    fn start(&self) -> ServerProvider {
        blank(
            self.id(),
            &self.instance.config.driver,
            self.driver().display_name(),
            now(),
        )
    }

    fn stamp(&self, mut provider: ServerProvider) -> ServerProvider {
        let text = |text: &Option<String>| {
            text.as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        if let Some(name) = text(&self.instance.config.display_name) {
            provider.display_name = Some(name);
        }
        provider.accent_color = text(&self.instance.config.accent_color);
        provider.continuation = Some(ServerProviderContinuation {
            group_key: self.continuation_key(),
        });
        provider
    }

    /// What is shown before the first check.
    fn pending(&self) -> ServerProvider {
        let provider = self.start();
        let enabled = self.enabled();
        self.stamp(match &self.kind {
            Kind::Codex(account) if enabled => account.pending(provider),
            Kind::Codex(account) => account.disabled(provider),
            Kind::Claude(account) if enabled => account.pending(provider),
            Kind::Claude(account) => account.disabled(provider),
            Kind::Antigravity(account) if enabled => account.pending(provider),
            Kind::Antigravity(account) => account.disabled(provider),
            Kind::Cli(account) => account.pending(provider, enabled),
            Kind::Replay(account) => account.describe(
                provider,
                if enabled {
                    State::Warning
                } else {
                    State::Disabled
                },
            ),
        })
    }

    async fn ask(&self, fresh: bool) -> ServerProvider {
        if !self.enabled() {
            return self.pending();
        }
        if let Some(folder) = self.missing_folder().await {
            let name = self.driver().display_name();
            return ServerProvider {
                installed: crate::process::locate(&self.program_name(), self.environment())
                    .is_some(),
                status: State::Error,
                auth: snapshot::auth(Auth::Unauthenticated),
                message: Some(if is_new_account(&folder) {
                    format!("Sign in to {name} to use this account.")
                } else {
                    format!(
                        "Its folder {} no longer exists. Sign in again to use this account.",
                        folder.display()
                    )
                }),
                ..self.pending()
            };
        }
        let provider = self.start();
        self.stamp(match &self.kind {
            Kind::Codex(account) => account.check(provider).await,
            Kind::Claude(account) => account.check(provider, fresh).await,
            Kind::Antigravity(account) => account.check(provider).await,
            Kind::Cli(account) => account.check(provider).await,
            Kind::Replay(account) => account.describe(provider, State::Ready),
        })
    }

    /// The folder the settings give this account alone.
    pub(crate) fn own_folder(&self) -> Option<PathBuf> {
        match &self.kind {
            Kind::Codex(account) => account.own_folder(),
            Kind::Claude(account) => account.own_folder(),
            Kind::Antigravity(_) | Kind::Cli(_) | Kind::Replay(_) => None,
        }
    }

    /// The account's own folder when it is not there. No program may start then: it would make an
    /// empty one, and the account would look as if it had never been used.
    pub(crate) async fn missing_folder(&self) -> Option<PathBuf> {
        let folder = self.own_folder()?;
        // A folder that cannot be looked at is the program's to report.
        let there = tokio::fs::try_exists(&folder).await.unwrap_or(true);
        (!there).then_some(folder)
    }

    /// Ends processes that only answer questions, before the program or the sign-in changes.
    pub(crate) async fn release(&self) {
        match &self.kind {
            Kind::Codex(account) => account.release().await,
            Kind::Claude(account) => account.forget(),
            Kind::Antigravity(_) | Kind::Cli(_) | Kind::Replay(_) => {}
        }
    }

    pub(crate) fn live(&self) -> MutexGuard<'_, Live> {
        lock(&self.live)
    }
}

/// Every change under a lock of this crate replaces whole values, so a panic leaves none half done.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What an update of a program says about itself.
#[derive(Debug, Clone)]
pub(crate) struct Update {
    pub state: ServerProviderUpdateState,
    /// Set when the user asked for this version and not for the latest.
    pub target: Option<String>,
}

#[derive(Default)]
struct Shown {
    accounts: IndexMap<ProviderInstanceId, Arc<Account>>,
    providers: Vec<ServerProvider>,
    updates: HashMap<ProviderInstanceId, Update>,
    /// The MCP servers that did not start in the accounts' agents.
    mcp_failures: HashMap<ProviderInstanceId, Vec<McpStartupFailure>>,
    /// Folders being read: the account, the folder, and a channel that closes at the end.
    scans: Vec<(Arc<Account>, String, watch::Receiver<()>)>,
    checks_for_updates: bool,
}

impl Shown {
    fn provider(&self, id: &ProviderInstanceId) -> Option<&ServerProvider> {
        self.providers
            .iter()
            .find(|provider| provider.instance_id == *id)
    }

    fn folder(
        &self,
        id: &ProviderInstanceId,
        cwd: &str,
    ) -> Option<&ServerProviderWorkspaceSnapshot> {
        self.provider(id)?
            .workspace_snapshots
            .as_ref()?
            .iter()
            .find(|known| known.cwd == cwd)
    }

    fn is_current(&self, account: &Arc<Account>) -> bool {
        self.accounts
            .get(account.id())
            .is_some_and(|known| Arc::ptr_eq(known, account))
    }

    fn scan(&self, account: &Arc<Account>, cwd: &str) -> Option<watch::Receiver<()>> {
        self.scans
            .iter()
            .find(|(known, folder, _)| Arc::ptr_eq(known, account) && folder == cwd)
            .map(|(_, _, end)| end.clone())
    }
}

/// A folder's commands and skills, as asked for.
#[derive(Debug, Clone, Default)]
pub struct FolderRequest {
    /// The folder the chat is in.
    pub cwd: String,
    /// The folder to read, when `cwd` does not exist (yet).
    pub scan_cwd: Option<String>,
    /// Reads everything again, the account too.
    pub fresh: bool,
}

/// While it is held, no update and no sign-in of the program starts.
#[derive(Debug)]
pub struct ProgramUse {
    _using: Option<OwnedRwLockReadGuard<()>>,
}

pub(crate) struct Inner {
    pub(crate) options: Options,
    env: Mutex<Env>,
    shown: Mutex<Shown>,
    published: watch::Sender<Arc<[ServerProvider]>>,
    /// Counts changes of the accounts themselves.
    changed: watch::Sender<u64>,
    /// Marked after every change of what is known about the accounts.
    pub(crate) facts: watch::Sender<()>,
    all: Flight,
    programs: [Arc<RwLock<()>>; Driver::DEFAULTS.len()],
    pub(crate) maintenance: Maintenance,
    sessions: OnceLock<Arc<dyn OpenSessions>>,
    /// The Codex bridges that still have a chat, or may open one.
    codex: Mutex<Vec<WeakCodexAdapter>>,
    redemptions: Mutex<HashMap<String, Arc<tokio::sync::Mutex<Option<String>>>>>,
    /// Held while the cache files are written.
    caching: Mutex<()>,
    /// Held while a sign-in starts or ends, so that two accounts of one sign-in never both do.
    pub(crate) signing_in: Mutex<()>,
    pub(crate) installs: Installs,
}

/// The open chats of accounts, which the program's files may not change under.
pub trait OpenSessions: Send + Sync {
    /// Whether one of them works on something right now.
    fn working<'a>(
        &'a self,
        instances: &'a [ProviderInstanceId],
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

    fn close<'a>(
        &'a self,
        instances: &'a [ProviderInstanceId],
        detail: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>>;
}

/// The provider accounts of the server. Clones are the same accounts.
#[derive(Clone)]
pub struct Providers(pub(crate) Arc<Inner>);

impl std::fmt::Debug for Providers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Providers").finish_non_exhaustive()
    }
}

/// What a change of the settings did to the accounts.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Changes {
    /// Accounts whose open sessions run with settings that no longer hold.
    pub closed: Vec<ProviderInstanceId>,
    /// Whether the accounts for new sessions are others than before.
    pub accounts: bool,
}

impl Providers {
    /// The accounts of the settings, shown with what their last check said. Nothing is started
    /// until [`Providers::check_new`].
    #[must_use]
    pub fn new(options: Options, settings: &ServerSettings) -> Self {
        crate::antigravity::tidy(&options.profiles);
        let providers = Self(Arc::new(Inner {
            env: Mutex::new(options.env.clone()),
            shown: Mutex::default(),
            published: watch::Sender::new(Arc::from([])),
            changed: watch::Sender::new(0),
            all: Flight::default(),
            programs: Default::default(),
            maintenance: Maintenance::default(),
            sessions: OnceLock::new(),
            codex: Mutex::default(),
            facts: watch::Sender::new(()),
            redemptions: Mutex::default(),
            caching: Mutex::default(),
            signing_in: Mutex::default(),
            installs: Installs::default(),
            options,
        }));
        providers.reconcile(settings, true);
        providers
    }

    fn shown(&self) -> MutexGuard<'_, Shown> {
        lock(&self.0.shown)
    }

    #[cfg(test)]
    pub(crate) fn checks_for_updates(&self) -> bool {
        self.shown().checks_for_updates
    }

    /// All accounts, in the order of the app's list.
    #[must_use]
    pub fn snapshots(&self) -> Arc<[ServerProvider]> {
        self.0.published.borrow().clone()
    }

    #[must_use]
    pub fn snapshot(&self, id: &ProviderInstanceId) -> Option<ServerProvider> {
        self.shown().provider(id).cloned()
    }

    /// The accounts as they change. A slow reader sees only the newest state.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<Arc<[ServerProvider]>> {
        self.0.published.subscribe()
    }

    /// Changes whenever an account is added, removed or set up differently.
    pub(crate) fn account_changes(&self) -> watch::Receiver<u64> {
        self.0.changed.subscribe()
    }

    /// An account that can be used, also a disabled one.
    #[must_use]
    pub fn account(&self, id: &ProviderInstanceId) -> Option<Arc<Account>> {
        self.shown().accounts.get(id).cloned()
    }

    #[must_use]
    pub fn accounts(&self) -> Vec<Arc<Account>> {
        self.shown().accounts.values().cloned().collect()
    }

    /// The modes an account offers; empty when it does not restrict them.
    #[must_use]
    pub fn runtime_modes(&self, id: &ProviderInstanceId) -> Vec<RuntimeMode> {
        self.shown()
            .provider(id)
            .and_then(|provider| provider.supported_runtime_modes.clone())
            .unwrap_or_default()
    }

    /// Shows the MCP servers that did not start in the agents of the accounts.
    pub fn show_mcp_failures(&self, failures: HashMap<ProviderInstanceId, Vec<McpStartupFailure>>) {
        self.change(|shown| {
            for provider in &mut shown.providers {
                provider.mcp_startup_failures = failures.get(&provider.instance_id).cloned();
            }
            shown.mcp_failures = failures;
            Vec::new()
        });
    }

    pub(crate) fn program(&self, driver: Driver) -> Option<&Arc<RwLock<()>>> {
        let index = Driver::DEFAULTS.iter().position(|known| *known == driver)?;
        self.0.programs.get(index)
    }

    /// Waits until no update or sign-in changes the account's program, and keeps it that way.
    pub async fn use_program(&self, id: &ProviderInstanceId) -> ProgramUse {
        let driver = self.account(id).map(|account| account.driver());
        let program = driver.and_then(|driver| self.program(driver)).cloned();
        ProgramUse {
            _using: match program {
                Some(program) => Some(program.read_owned().await),
                None => None,
            },
        }
    }

    /// Changes what is shown and tells everyone. `change` says which accounts to keep on disk.
    fn change(&self, change: impl FnOnce(&mut Shown) -> Vec<ProviderInstanceId>) {
        let mut shown = self.shown();
        let kept = change(&mut shown);
        shown.providers.sort_by(snapshot::order);
        for provider in &mut shown.providers {
            compat::advise(provider);
        }
        let changed = **self.0.published.borrow() != *shown.providers;
        if !changed {
            return;
        }
        let providers: Arc<[ServerProvider]> = shown.providers.clone().into();
        // Under the lock, so that an older state never follows a newer one.
        self.0.published.send_replace(providers.clone());
        self.0.facts.send_replace(());
        drop(shown);
        if !providers
            .iter()
            .any(|provider| kept.contains(&provider.instance_id))
        {
            return;
        }
        let inner = self.0.clone();
        let write = move || {
            // One at a time, each with what is shown by then, so that the newest is written last.
            let _turn = lock(&inner.caching);
            let shown = inner.published.borrow().clone();
            for provider in shown
                .iter()
                .filter(|provider| kept.contains(&provider.instance_id))
            {
                if let Err(error) = snapshot::write_cache(&inner.options.cache, provider) {
                    tracing::warn!(instance = %provider.instance_id, %error, "could not keep a provider status");
                }
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(write)),
            Err(_) => write(),
        }
    }

    /// Shows a new answer about an account, unless the account was replaced meanwhile.
    fn put(&self, account: &Arc<Account>, next: ServerProvider) {
        self.change(|shown| {
            if !shown.is_current(account) {
                return Vec::new();
            }
            let id = account.id().clone();
            let current = next
                .version_advisory
                .as_ref()
                .map(|advisory| advisory.status)
                == Some(ServerProviderVersionAdvisoryStatus::Current);
            shown.updates.retain(|known, update| {
                // A failed update of an account that is up to date needs no attention.
                !(current
                    && *known == id
                    && update.target.is_none()
                    && matches!(
                        update.state.status,
                        ServerProviderUpdateStatus::Unchanged | ServerProviderUpdateStatus::Failed
                    ))
            });
            let next = self.settle(account, shown.provider(&id), next);
            let mut live = account.live();
            live.login_checked_at = Some(next.checked_at.clone());
            live.login.seen(&next.auth);
            drop(live);
            shown.set(next);
            vec![id]
        });
    }

    /// Completes an answer with what stays true of the one shown.
    fn settle(
        &self,
        account: &Account,
        previous: Option<&ServerProvider>,
        mut next: ServerProvider,
    ) -> ServerProvider {
        if let Some(previous) = previous {
            let differs = |a: Option<&String>, b: Option<&String>| {
                a.zip(b).is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
            };
            let switched = differs(next.auth.email.as_ref(), previous.auth.email.as_ref())
                || differs(
                    next.auth.workspace_id.as_ref(),
                    previous.auth.workspace_id.as_ref(),
                )
                || next.auth.status == Auth::Unauthenticated;
            if switched {
                *account.live() = Live::default();
                next.usage_limits = account.live().settle(None, next.usage_limits.take());
            } else {
                next.usage_limits = account
                    .live()
                    .settle(previous.usage_limits.clone(), next.usage_limits.take());
                if next.auth.workspace_id.is_none()
                    && next.usage_limits.is_some()
                    && next.auth.status == Auth::Authenticated
                    && next.auth.r#type == previous.auth.r#type
                {
                    next.auth
                        .workspace_id
                        .clone_from(&previous.auth.workspace_id);
                }
            }
            if next.version_advisory.is_none() && next.installed && next.version == previous.version
            {
                next.version_advisory.clone_from(&previous.version_advisory);
            }
        }
        snapshot::merge(previous, next)
    }

    /// Takes over the accounts of the settings.
    fn reconcile(&self, settings: &ServerSettings, starting: bool) -> Changes {
        let env = lock(&self.0.env).clone();
        let options = &self.0.options;
        let mut changes = Changes::default();
        self.change(|shown| {
            shown.checks_for_updates =
                settings.enable_provider_update_checks && options.only_in.is_none();
            let mut before = std::mem::take(&mut shown.accounts);
            let mut unavailable = Vec::new();
            let configured = instances::configured(settings, options.replay.is_some());
            let known: Vec<ProviderInstanceId> = configured.keys().cloned().collect();
            for (id, config) in configured {
                let known = before.shift_remove(&id);
                let read = Instance::read(&id, &config).map_err(|error| error.to_string());
                if let (Some(known), Ok(read)) = (&known, &read)
                    && known.instance == *read
                {
                    shown.accounts.extend(known_entry(known));
                    continue;
                }
                changes.accounts = true;
                let keeps = match (&known, &read) {
                    (Some(known), Ok(read)) => known.instance.keeps_sessions(read),
                    (None, _) => true,
                    (Some(_), Err(_)) => false,
                };
                if !keeps {
                    changes.closed.push(id.clone());
                }
                match read.and_then(|instance| Account::new(instance, options, &env)) {
                    Ok(account) => {
                        if keeps && let Some(known) = &known {
                            // The open chats still run on it.
                            account.live().login = std::mem::take(&mut known.live().login);
                        }
                        let next = account.first_view(
                            shown.provider(&id),
                            options,
                            keeps && known.is_some(),
                            starting,
                        );
                        shown.set(next);
                        shown.accounts.insert(id, Arc::new(account));
                    }
                    Err(reason) => unavailable.push(snapshot::unavailable(
                        &id,
                        &config.driver,
                        config.display_name.as_deref(),
                        config.accent_color.as_deref(),
                        &reason,
                        now(),
                    )),
                }
            }
            changes.accounts |= !before.is_empty();
            changes.closed.extend(before.into_keys());
            for provider in unavailable {
                shown.set(provider);
            }
            shown
                .providers
                .retain(|provider| known.contains(&provider.instance_id));
            shown.updates.retain(|id, _| known.contains(id));
            Vec::new()
        });
        if changes.accounts {
            self.0.changed.send_modify(|count| *count += 1);
        }
        changes
    }

    /// Takes over changed settings and checks what is new. The sessions of [`Changes::closed`]
    /// have to be closed.
    pub fn apply_settings(&self, settings: &ServerSettings) -> Changes {
        let before = self.accounts();
        let checked = self.shown().checks_for_updates;
        let changes = self.reconcile(settings, false);
        for account in before
            .iter()
            .filter(|account| !self.shown().is_current(account))
        {
            account.sign_in.close();
            let account = account.clone();
            tokio::spawn(async move { account.release().await });
        }
        let new = self.accounts().into_iter().filter(|account| {
            // Nothing watches the vendors' files, so a sign-in elsewhere shows after any change here.
            let signed_out = self.snapshot(account.id()).is_some_and(|provider| {
                provider.enabled && provider.auth.status == Auth::Unauthenticated
            });
            signed_out || !before.iter().any(|known| Arc::ptr_eq(known, account))
        });
        self.check_later(new);
        if !checked && self.shown().checks_for_updates {
            for account in self.accounts() {
                let providers = self.clone();
                tokio::spawn(async move { providers.advise(&account, Want::Show).await });
            }
        }
        changes
    }

    fn check_later(&self, accounts: impl IntoIterator<Item = Arc<Account>>) {
        for account in accounts.into_iter().filter(|account| account.enabled()) {
            let providers = self.clone();
            tokio::spawn(async move { providers.check_patiently(&account).await });
        }
    }

    /// Checks all accounts after the start of the server.
    pub fn check_new(&self) {
        self.check_later(self.accounts());
    }

    /// Follows the settings for as long as the returned task runs.
    #[must_use]
    pub fn follow(
        &self,
        settings: &vanish_settings::settings::Settings,
    ) -> tokio::task::JoinHandle<()> {
        let providers = self.clone();
        let mut changes = settings.subscribe();
        tokio::spawn(async move {
            loop {
                use tokio::sync::broadcast::error::RecvError;
                match changes.recv().await {
                    Ok(settings) => {
                        let changes = providers.apply_settings(&settings);
                        providers.close_changed(&changes.closed).await;
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => return,
                }
            }
        })
    }

    /// Tells where the open chats are. The first call counts.
    pub fn use_sessions(&self, sessions: Arc<dyn OpenSessions>) {
        if self.0.sessions.set(sessions).is_err() {
            tracing::warn!("the open sessions were set twice");
        }
    }

    async fn close_changed(&self, closed: &[ProviderInstanceId]) {
        for id in closed {
            self.close_sessions(
                std::slice::from_ref(id),
                &format!("Provider instance {id} was reconfigured."),
            )
            .await;
        }
    }

    pub(crate) fn keep_codex(&self, adapter: WeakCodexAdapter) {
        let mut kept = lock(&self.0.codex);
        kept.retain(|kept| kept.upgrade().is_some());
        kept.push(adapter);
    }

    fn codex(&self) -> Vec<CodexAdapter> {
        let kept = lock(&self.0.codex);
        kept.iter().filter_map(WeakCodexAdapter::upgrade).collect()
    }

    /// Which active Codex command matches the shared agent and its shell.
    #[cfg(unix)]
    pub async fn command_at(
        &self,
        launcher: u32,
        script: &str,
    ) -> Option<(vanish_contracts::ThreadId, String)> {
        for adapter in self.codex() {
            if let Some(command) = adapter.command_at(launcher, script).await {
                return Some(command);
            }
        }
        None
    }

    /// The user stopped the command of this item outside a turn: its end wakes nobody. Only the
    /// Codex chat that runs it takes note.
    pub async fn command_stopped(&self, item_id: &str) {
        for adapter in self.codex() {
            adapter.command_stopped(item_id.to_owned()).await;
        }
    }

    /// That stop did not happen: the command's end asks for a new turn again.
    pub async fn command_stop_abandoned(&self, item_id: &str) {
        for adapter in self.codex() {
            adapter.command_stop_abandoned(item_id.to_owned()).await;
        }
    }

    pub(crate) async fn close_sessions(&self, ids: &[ProviderInstanceId], detail: &str) {
        if let Some(sessions) = self.0.sessions.get() {
            sessions.close(ids, detail).await;
        }
    }

    /// Whether chats still work after waiting a moment for them to end.
    pub(crate) async fn has_working_sessions(
        &self,
        ids: &[ProviderInstanceId],
        wait: Duration,
    ) -> bool {
        let Some(sessions) = self.0.sessions.get() else {
            return false;
        };
        let end = tokio::time::Instant::now() + wait;
        while sessions.working(ids).await {
            if tokio::time::Instant::now() >= end {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        false
    }

    /// Whether the last check of an account did not find its program.
    fn is_missing(&self, account: &Account) -> bool {
        account.enabled()
            && account.is_checked()
            && !account.sign_in.is_changing()
            && self
                .snapshot(account.id())
                .is_some_and(|provider| !provider.installed)
    }

    /// Looks again for the programs that were missing, which may have been installed meanwhile.
    /// Nothing does so by the clock: call it when the app comes to the front, and with `asked` when
    /// the user waits for the program.
    pub async fn look_again(&self, asked: bool) {
        let Some(read) = self.0.options.read_again else {
            return;
        };
        if !self
            .accounts()
            .iter()
            .any(|account| self.is_missing(account))
        {
            return;
        }
        let providers = self.clone();
        let work = tokio::task::spawn_blocking(move || {
            // Elsewhere it takes a login shell, too much for every look at the app.
            let env = if cfg!(windows) || asked {
                read()
            } else {
                lock(&providers.0.env).clone()
            };
            providers.use_environment(env);
        });
        if let Err(error) = work.await {
            tracing::error!(%error, "looking for installed programs failed");
        }
    }

    /// Before a chat starts on an account.
    pub(crate) async fn before_start(&self, id: &ProviderInstanceId) {
        if self
            .account(id)
            .is_some_and(|account| self.is_missing(&account))
        {
            self.look_again(true).await;
        }
    }

    /// A chat did not start: its program may be gone, or somewhere else by now.
    pub(crate) fn start_failed(&self, account: &Arc<Account>) {
        if self.0.options.read_again.is_none() || account.has_program() {
            return;
        }
        let (providers, account) = (self.clone(), account.clone());
        tokio::spawn(async move {
            providers.check(&account, true).await;
            providers.look_again(true).await;
        });
    }

    /// Uses another environment for programs started from now on. Accounts whose missing program
    /// is found in it are checked; the others keep what they have.
    fn use_environment(&self, env: Env) {
        *lock(&self.0.env) = env.clone();
        let found: Vec<(Arc<Account>, Arc<Account>)> = self
            .accounts()
            .into_iter()
            .filter(|account| self.is_missing(account))
            .filter_map(|old| {
                let new = Account::new(old.instance.clone(), &self.0.options, &env).ok()?;
                new.has_program().then(|| (old, Arc::new(new)))
            })
            .collect();
        let mut replaced = Vec::new();
        self.change(|shown| {
            for (old, new) in found {
                // The settings may have changed meanwhile.
                if let Some(account) = shown.accounts.get_mut(old.id())
                    && Arc::ptr_eq(account, &old)
                {
                    *account = new.clone();
                    replaced.push(new);
                }
            }
            Vec::new()
        });
        if !replaced.is_empty() {
            self.0.changed.send_modify(|count| *count += 1);
            self.check_later(replaced);
        }
    }

    /// Checks the accounts whose state can have changed without Vanish. For a timer.
    pub async fn check_on_time(&self) {
        let mut checks = tokio::task::JoinSet::new();
        for account in self.accounts() {
            let can_change = account.enabled()
                && match (&account.kind, self.snapshot(account.id())) {
                    (Kind::Cli(_) | Kind::Replay(_), _) => false,
                    // Its program tells of changes while it runs, so only trouble is looked at.
                    (Kind::Codex(_), Some(provider)) => {
                        let lacks_usage = provider
                            .usage_limits
                            .as_ref()
                            .and_then(|limits| limits.unavailable.as_ref())
                            .is_some_and(|unavailable| {
                                unavailable.reason == UsageMissing::ProbeFailed
                            });
                        provider.auth.status != Auth::Unauthenticated
                            && (provider.status != State::Ready || lacks_usage)
                    }
                    _ => true,
                };
            if can_change {
                let providers = self.clone();
                checks.spawn(async move { providers.check_patiently(&account).await });
            }
        }
        while let Some(done) = checks.join_next().await {
            if let Err(error) = done {
                tracing::error!(%error, "a provider check failed");
            }
        }
    }

    /// As [`Self::check`], but a failure is looked at again: the first start of a program after an
    /// update or a restart of the computer can take longer than a check waits, and what it has
    /// loaded by then makes the next one fast. One failure of an account that was fine is not
    /// shown.
    async fn check_patiently(&self, account: &Arc<Account>) {
        let is_first = !account.is_checked();
        let was_fine = self
            .snapshot(account.id())
            .is_some_and(|provider| provider.status == State::Ready);
        for attempt in 1..=3 {
            let mut failed = false;
            let mut hidden = false;
            account
                .check
                .run(async {
                    let next = account.ask(false).await;
                    account.checked.store(true, Ordering::Release);
                    failed = next.status == State::Error
                        && next.auth.status != Auth::Unauthenticated
                        && (was_fine || (is_first && next.installed));
                    hidden = failed && was_fine && attempt == 1;
                    if !hidden {
                        self.put(account, next);
                    }
                })
                .await;
            if !hidden {
                self.advise(account, Want::Show).await;
            }
            if !failed {
                self.first_models(account).await;
            }
            if !failed || attempt == 3 || !self.shown().is_current(account) {
                break;
            }
            tokio::time::sleep(REPEAT_AFTER).await;
        }
    }

    /// Reads the models of an account that nobody signed in to here, once, when none are known
    /// from an earlier start.
    async fn first_models(&self, account: &Arc<Account>) {
        let is_unknown = self.snapshot(account.id()).is_some_and(|provider| {
            provider.installed
                && provider.status != State::Error
                && provider.auth.status == Auth::Unknown
        });
        if is_unknown
            && self.shown().is_current(account)
            && account
                .antigravity()
                .is_some_and(AntigravityAccount::wants_models)
        {
            // The account shows what went wrong.
            let _ = self.refresh_models(account.id()).await;
        }
    }

    pub(crate) async fn check(&self, account: &Arc<Account>, fresh: bool) {
        account
            .check
            .run(async {
                let next = account.ask(fresh).await;
                account.checked.store(true, Ordering::Release);
                self.put(account, next);
            })
            .await;
        // A fresh check is one that somebody asked for.
        let want = if fresh { Want::Compare } else { Want::Show };
        self.advise(account, want).await;
    }

    /// The program of an account that Vanish could update, by its path.
    pub(crate) async fn installation(&self, account: &Account) -> Option<String> {
        let path = self.0.maintenance.plan(account).await.path?;
        Some(path.to_string_lossy().into_owned())
    }

    /// Looks whether there is a newer version, when the user allows it.
    pub(crate) async fn advise(&self, account: &Arc<Account>, want: Want) {
        let Some(provider) = self
            .snapshot(account.id())
            .filter(|provider| provider.enabled && provider.installed)
        else {
            return;
        };
        let allowed = self.shown().checks_for_updates;
        let work = self.0.maintenance.advise(account, &provider, allowed, want);
        let Ok(advisory) = tokio::time::timeout(ADVISORY_LIMIT, work).await else {
            return;
        };
        self.change(|shown| {
            if !shown.is_current(account) {
                return Vec::new();
            }
            let id = account.id();
            match shown
                .providers
                .iter_mut()
                .find(|known| known.instance_id == *id)
            {
                Some(known) if known.version == provider.version => {
                    known.version_advisory = advisory;
                    if let Kind::Claude(claude) = &account.kind {
                        claude.catalog(None).scope_upgrade_message(
                            &mut known.message,
                            known.version.as_deref(),
                            known.version_advisory.as_ref(),
                        );
                    }
                    vec![id.clone()]
                }
                _ => Vec::new(),
            }
        });
    }

    /// Checks one account now. The check goes on when the caller goes away.
    pub async fn refresh_account(&self, id: &ProviderInstanceId) {
        let Some(account) = self.account(id) else {
            return;
        };
        let providers = self.clone();
        let work = tokio::spawn(async move { providers.check(&account, true).await });
        if let Err(error) = work.await {
            tracing::error!(%error, instance = %id, "a provider check failed");
        }
    }

    /// Checks all accounts now; a burst of requests shares one pass.
    pub async fn refresh(&self) {
        let providers = self.clone();
        let work = tokio::spawn(async move {
            let checks = async {
                let mut checks = tokio::task::JoinSet::new();
                for account in providers.accounts() {
                    let providers = providers.clone();
                    checks.spawn(async move { providers.check(&account, true).await });
                }
                while let Some(done) = checks.join_next().await {
                    if let Err(error) = done {
                        tracing::error!(%error, "a provider check failed");
                    }
                }
            };
            providers.0.all.run(checks).await;
        });
        if let Err(error) = work.await {
            tracing::error!(%error, "checking the providers failed");
        }
    }

    /// Reads how much of its limits an account has used, or all of them.
    pub async fn refresh_usage(&self, id: Option<&ProviderInstanceId>) {
        let mut reads = tokio::task::JoinSet::new();
        for account in self.accounts() {
            if account.enabled() && id.is_none_or(|id| id == account.id()) {
                let providers = self.clone();
                reads.spawn(async move { account.usage.run(providers.read_usage(&account)).await });
            }
        }
        while let Some(done) = reads.join_next().await {
            if let Err(error) = done {
                tracing::error!(%error, "reading provider usage failed");
            }
        }
    }

    async fn read_usage(&self, account: &Arc<Account>) {
        let shows_usage = self.snapshot(account.id()).is_some_and(|provider| {
            provider.installed && provider.auth.status != Auth::Unauthenticated
        });
        if !shows_usage {
            return;
        }
        if account.missing_folder().await.is_some() {
            return Box::pin(self.check(account, true)).await;
        }
        let answer = match &account.kind {
            Kind::Codex(codex) => codex.check_usage().await,
            Kind::Claude(claude) => Some(claude.check_usage().await),
            Kind::Antigravity(_) | Kind::Cli(_) | Kind::Replay(_) => return,
        };
        let Some((limits, who)) = answer else {
            // Nobody is signed in any more; a whole check says so.
            return Box::pin(self.check(account, true)).await;
        };
        self.put_usage(account, limits, who);
    }

    fn put_usage(
        &self,
        account: &Arc<Account>,
        limits: ServerProviderUsageLimits,
        who: Option<ServerProviderAuth>,
    ) {
        self.change(|shown| {
            if !shown.is_current(account) {
                return Vec::new();
            }
            let id = account.id();
            let Some(provider) = shown
                .providers
                .iter_mut()
                .find(|known| known.instance_id == *id)
            else {
                return Vec::new();
            };
            let other = who.as_ref().is_some_and(|who| {
                let known = provider.auth.email.as_deref();
                who.email
                    .as_deref()
                    .zip(known)
                    .is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
            });
            if other {
                *account.live() = Live::default();
                provider.usage_limits = account.live().settle(None, Some(limits));
                if let Kind::Claude(claude) = &account.kind {
                    claude.forget();
                }
            } else {
                let shown = provider.usage_limits.take();
                provider.usage_limits = account.live().settle(shown, Some(limits));
            }
            if let Some(who) = who {
                account.live().login_checked_at = Some(now());
                provider.auth.email = who.email.or_else(|| provider.auth.email.take());
                provider.auth.label = who.label.or_else(|| provider.auth.label.take());
                provider.auth.workspace_id = who
                    .workspace_id
                    .or_else(|| provider.auth.workspace_id.take());
                account.live().login.seen(&provider.auth);
            }
            vec![id.clone()]
        });
    }

    /// Takes over what a running session reports about the account's limits.
    pub fn report_usage(&self, id: &ProviderInstanceId, windows: Vec<ServerProviderUsageWindow>) {
        let Some(account) = self.account(id) else {
            return;
        };
        self.change(|shown| {
            let Some(provider) = shown
                .providers
                .iter_mut()
                .find(|known| known.instance_id == *id)
            else {
                return Vec::new();
            };
            match account
                .live()
                .report(provider.usage_limits.as_ref(), windows, &now())
            {
                Some(limits) => {
                    provider.usage_limits = Some(limits);
                    vec![id.clone()]
                }
                None => Vec::new(),
            }
        });
    }

    /// A session can list its models, commands and thinking options after startup.
    pub(crate) fn show_cli(
        &self,
        account: &Arc<Account>,
        session: Option<(&Path, &vanish_acp::SessionInfo)>,
    ) {
        let Some(cli) = account.cli() else { return };
        let Some(mut next) = self.snapshot(account.id()) else {
            return;
        };
        if !account.enabled() {
            return;
        }
        let before = next.clone();
        match session {
            Some((cwd, info)) => cli.learn(&mut next, info, Some(cwd)),
            None => cli.signed_out(&mut next),
        }
        if before != next {
            self.put(account, next);
        }
    }

    /// Shows what an Antigravity account knows by now, without asking its program.
    pub(crate) fn show_antigravity(&self, account: &Arc<Account>) {
        if let (Kind::Antigravity(antigravity), true) = (&account.kind, account.enabled()) {
            self.put(
                account,
                account.stamp(antigravity.describe(account.start())),
            );
        }
    }

    /// Spends one credit that resets a usage limit, on the user's command. Accounts of one
    /// sign-in take turns, and a request whose outcome is unknown is repeated with its own key,
    /// so that no credit is spent twice.
    ///
    /// # Errors
    ///
    /// What to tell the user.
    pub async fn consume_reset_credit(
        &self,
        id: &ProviderInstanceId,
    ) -> Result<ProviderConsumeResetCreditResult, ProviderSetupError> {
        self.redeem(id)
            .await
            .map_err(|detail| setup_error(id, "consume-reset-credit", detail))
    }

    async fn redeem(
        &self,
        id: &ProviderInstanceId,
    ) -> Result<ProviderConsumeResetCreditResult, String> {
        let unsupported = || "This provider has no reset credits to use from Vanish.".to_owned();
        let account = self
            .account(id)
            .filter(|account| account.enabled())
            .ok_or_else(unsupported)?;
        let codex = account.codex().ok_or_else(unsupported)?;
        let failed = "Codex could not redeem the reset credit.";
        if account.missing_folder().await.is_some() {
            return Err(failed.to_owned());
        }
        let turn = lock(&self.0.redemptions)
            .entry(account.sign_in_key())
            .or_default()
            .clone();
        let mut key = turn.lock().await;
        let _using = self.use_program(id).await;
        let request = match &*key {
            Some(key) => key.clone(),
            None => {
                let new = crate::random_id().map_err(|error| {
                    tracing::error!(%error, "no random numbers");
                    failed.to_owned()
                })?;
                key.insert(new).clone()
            }
        };
        let outcome = codex
            .consume_reset_credit(&request)
            .await
            .map_err(|error| {
                tracing::warn!(%error, instance = %id, "a reset credit was not used");
                // Codex answered, so the request is over.
                if matches!(error, vanish_codex::Error::Request { .. }) {
                    *key = None;
                }
                failed.to_owned()
            })?;
        *key = None;
        let before = self
            .snapshot(id)
            .and_then(|provider| provider.usage_limits)
            .map(|limits| limits.checked_at);
        self.read_usage(&account).await;
        let limits = self.snapshot(id).and_then(|provider| provider.usage_limits);
        let outcome = match outcome.as_str() {
            "reset" => ProviderConsumeResetCreditOutcome::Reset,
            "nothingToReset" => ProviderConsumeResetCreditOutcome::NothingToReset,
            "noCredit" => ProviderConsumeResetCreditOutcome::NoCredit,
            "alreadyRedeemed" => ProviderConsumeResetCreditOutcome::AlreadyRedeemed,
            _ => return Err(failed.to_owned()),
        };
        let confirmed = outcome != ProviderConsumeResetCreditOutcome::Reset
            || limits.is_some_and(|limits| {
                limits.unavailable.is_none() && Some(limits.checked_at) != before
            });
        let warning =
            "The reset was applied, but Codex could not confirm the new limits. Refresh to check.";
        Ok(ProviderConsumeResetCreditResult {
            outcome,
            warning: (!confirmed).then(|| warning.to_owned()),
        })
    }

    /// Reads the models again where only a session lists them.
    ///
    /// # Errors
    ///
    /// What to tell the user.
    pub async fn refresh_models(&self, id: &ProviderInstanceId) -> Result<(), String> {
        let Some(account) = self.account(id).filter(|account| account.enabled()) else {
            return Ok(());
        };
        let Some(antigravity) = account.antigravity() else {
            return Ok(());
        };
        let _using = self.use_program(id).await;
        let result = antigravity.refresh_models().await;
        self.show_antigravity(&account);
        result.map_err(|error| {
            tracing::warn!(?error, instance = %id, "could not read the models");
            error.message
        })
    }

    pub(crate) fn set_update(&self, ids: &[ProviderInstanceId], update: Option<&Update>) {
        self.change(|shown| {
            for id in ids {
                match update {
                    Some(update) => drop(shown.updates.insert(id.clone(), update.clone())),
                    None => drop(shown.updates.remove(id)),
                }
            }
            shown.stamp_updates();
            Vec::new()
        });
    }

    /// Checks the accounts of a program that was replaced.
    pub(crate) async fn refresh_driver(&self, driver: Driver) {
        let mut checks = tokio::task::JoinSet::new();
        for account in self
            .accounts()
            .into_iter()
            .filter(|account| account.driver() == driver)
        {
            let providers = self.clone();
            checks.spawn(async move {
                account.release().await;
                providers.check(&account, true).await;
            });
        }
        while let Some(done) = checks.join_next().await {
            if let Err(error) = done {
                tracing::error!(%error, "a provider check failed after an update");
            }
        }
    }

    /// Reads the commands and skills of a folder for an account, unless they are known and new.
    pub async fn refresh_folder(&self, id: &ProviderInstanceId, request: FolderRequest) {
        let providers = self.clone();
        let id = id.clone();
        // Goes on when the caller goes away: others may wait for the same folder.
        let work = tokio::spawn(async move { providers.read_folder(&id, &request, false).await });
        if let Err(error) = work.await {
            tracing::error!(%error, "reading a folder's skills failed");
        }
    }

    /// Reads a folder again for all accounts that showed it, after its skills changed.
    pub async fn rescan_folder(&self, cwd: &str) {
        for account in self.accounts() {
            let request = FolderRequest {
                cwd: cwd.to_owned(),
                ..FolderRequest::default()
            };
            self.read_folder(account.id(), &request, true).await;
        }
    }

    async fn read_folder(&self, id: &ProviderInstanceId, request: &FolderRequest, rescan: bool) {
        let cwd = request.cwd.as_str();
        let scan_cwd = request.scan_cwd.as_deref().unwrap_or(cwd);
        let fallback = (scan_cwd != cwd).then(|| scan_cwd.to_owned());
        if request.fresh {
            self.change(|shown| {
                for provider in shown
                    .providers
                    .iter_mut()
                    .filter(|provider| provider.instance_id != *id)
                {
                    if let Some(folders) = &mut provider.workspace_snapshots {
                        folders.retain(|folder| folder.cwd != cwd);
                    }
                }
                Vec::new()
            });
        }
        let (account, held, _end) = loop {
            let running = {
                let mut shown = self.shown();
                let enabled = shown.provider(id).is_some_and(|provider| provider.enabled);
                let Some(account) = shown.accounts.get(id).filter(|_| enabled).cloned() else {
                    return;
                };
                let known = shown.folder(id, cwd).cloned();
                match shown.scan(&account, cwd) {
                    Some(running) => running,
                    None => {
                        let good = known.as_ref().is_some_and(|known| {
                            (known.fallback_cwd.is_none() || known.fallback_cwd == fallback)
                                && known.slash_commands_pending != Some(true)
                                && known.models_pending != Some(true)
                                && is_new(&known.checked_at)
                        });
                        // A change never adds a folder nobody asked for.
                        if rescan && known.is_none() || !rescan && !request.fresh && good {
                            return;
                        }
                        let (end, running) = watch::channel(());
                        shown.scans.push((account.clone(), cwd.to_owned(), running));
                        let end = ScanEnd {
                            providers: self.clone(),
                            account: account.clone(),
                            cwd: cwd.to_owned(),
                            _end: end,
                        };
                        break (account, known, end);
                    }
                }
            };
            let mut running = running;
            // Ends when the scan drops its side.
            while running.changed().await.is_ok() {}
        };
        let scanned_at = now();
        if request.fresh {
            self.check(&account, true).await;
        }
        let scan = match self.scan(&account, cwd, scan_cwd).await {
            Ok(scan) => scan,
            Err(error) => {
                tracing::warn!(%error, instance = %id, cwd, "could not read a folder's skills");
                return;
            }
        };
        self.change(|shown| {
            if !shown.is_current(&account) {
                return Vec::new();
            }
            let Some(provider) = shown
                .providers
                .iter_mut()
                .find(|known| known.instance_id == *id)
            else {
                return Vec::new();
            };
            snapshot::put_workspace(
                provider,
                ServerProviderWorkspaceSnapshot {
                    cwd: cwd.to_owned(),
                    fallback_cwd: fallback,
                    checked_at: scanned_at.clone(),
                    slash_commands_pending: Some(scan.pending),
                    slash_commands: scan
                        .commands
                        .unwrap_or_else(|| provider.slash_commands.clone()),
                    skills: scan.skills,
                    option_descriptors: None,
                    models: None,
                    models_pending: None,
                },
            );
            let now_shown = provider
                .workspace_snapshots
                .iter()
                .flatten()
                .find(|known| known.cwd == cwd);
            let changed = held.as_ref().zip(now_shown).is_some_and(|(held, now)| {
                held.skills != now.skills || held.slash_commands != now.slash_commands
            });
            if rescan && changed {
                provider.workspace_rescanned_at = Some(scanned_at);
            }
            Vec::new()
        });
    }

    async fn scan(&self, account: &Account, cwd: &str, folder: &str) -> Result<Scan, String> {
        let machine = self.snapshot(account.id());
        let failing = machine
            .as_ref()
            .is_some_and(|provider| provider.status == State::Error);
        let known = |skills| Scan {
            skills,
            commands: None,
            pending: failing,
        };
        if account.missing_folder().await.is_some() {
            return Ok(known(Vec::new()));
        }
        match &account.kind {
            Kind::Claude(claude) => {
                let _using = self.use_program(account.id()).await;
                let scan = claude.scan(Path::new(folder)).await;
                Ok(Scan {
                    skills: scan.skills,
                    commands: scan.commands,
                    pending: scan.pending,
                })
            }
            Kind::Codex(codex) => {
                let _using = self.use_program(account.id()).await;
                codex
                    .skills(folder)
                    .await
                    .map(known)
                    .map_err(|error| format!("Failed to probe Codex skills for '{cwd}': {error}"))
            }
            Kind::Antigravity(antigravity) => {
                let (skills, commands) = antigravity
                    .scan(Path::new(folder))
                    .await
                    .map_err(|error| error.to_string())?;
                Ok(Scan {
                    commands: Some(commands),
                    ..known(skills)
                })
            }
            Kind::Cli(_) | Kind::Replay(_) => Ok(known(Vec::new())),
        }
    }
}

/// Whether a folder is where the app puts those of accounts that were just added.
fn is_new_account(folder: &Path) -> bool {
    folder
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == ".claude-accounts" || name == ".codex-accounts")
}

struct Scan {
    skills: Vec<ServerProviderSkill>,
    commands: Option<Vec<vanish_contracts::ServerProviderSlashCommand>>,
    pending: bool,
}

/// Removes a scan from the running ones, also when it is cut off.
struct ScanEnd {
    providers: Providers,
    account: Arc<Account>,
    cwd: String,
    _end: watch::Sender<()>,
}

impl Drop for ScanEnd {
    fn drop(&mut self) {
        self.providers
            .shown()
            .scans
            .retain(|(account, cwd, _)| !Arc::ptr_eq(account, &self.account) || *cwd != self.cwd);
    }
}

fn is_new(checked_at: &str) -> bool {
    vanish_contracts::DateTimeUtc::parse(checked_at)
        .is_some_and(|at| snapshot::clock().epoch_millis() - at.epoch_millis() < FOLDER_KEPT_MILLIS)
}

fn known_entry(account: &Arc<Account>) -> Option<(ProviderInstanceId, Arc<Account>)> {
    Some((account.id().clone(), account.clone()))
}

impl Shown {
    fn set(&mut self, mut provider: ServerProvider) {
        provider.update_state = self
            .updates
            .get(&provider.instance_id)
            .map(|update| update.state.clone());
        provider.mcp_startup_failures = self.mcp_failures.get(&provider.instance_id).cloned();
        match self
            .providers
            .iter_mut()
            .find(|known| known.instance_id == provider.instance_id)
        {
            Some(known) => *known = provider,
            None => self.providers.push(provider),
        }
    }

    fn stamp_updates(&mut self) {
        for provider in &mut self.providers {
            provider.update_state = self
                .updates
                .get(&provider.instance_id)
                .map(|update| update.state.clone());
        }
    }
}

impl Account {
    /// What is shown of a new account until its first check: the one it replaces while that is
    /// still true, else what an earlier server knew.
    fn first_view(
        &self,
        shown: Option<&ServerProvider>,
        options: &Options,
        same: bool,
        starting: bool,
    ) -> ServerProvider {
        let pending = self.pending();
        if same
            && self.enabled()
            && let Some(shown) = shown.filter(|shown| shown.enabled)
        {
            // Only its name, color or own models changed.
            let mut next = snapshot::hydrate(pending, shown.clone());
            next.models_incomplete = shown.models_incomplete;
            next.usage_limits.clone_from(&shown.usage_limits);
            next.version_advisory.clone_from(&shown.version_advisory);
            next.supported_runtime_modes
                .clone_from(&shown.supported_runtime_modes);
            next.workspace_snapshots
                .clone_from(&shown.workspace_snapshots);
            return next;
        }
        if !starting {
            return pending;
        }
        let Some(last) = snapshot::read_cache(&options.cache, self.id()) else {
            return pending;
        };
        if let Kind::Antigravity(antigravity) = &self.kind
            && last.driver == self.instance.config.driver
        {
            antigravity.remember(&last);
            return snapshot::hydrate(self.pending(), last);
        }
        snapshot::hydrate(pending, last)
    }
}
