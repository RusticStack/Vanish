//! The accounts as `vanish-core` runs chats on them. Replaces the adapter parts of the drivers and
//! `ProviderAdapterRegistry.ts`.
//!
//! An adapter belongs to an id of the settings, not to an account: it asks for the account each time
//! a chat opens, so a changed account is used from the next chat on.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::{AbortHandle, JoinHandle};
use vanish_acp::{Agent, SessionInfo, SessionOptions};
use vanish_claude::event::RateLimit;
use vanish_codex::{Codex, Events, Launch, UsageWindow};
use vanish_contracts::{
    ClaudeSettingsIdleCompaction, CodexMcpToolApproval, ModelSelection,
    OrchestrationV2ProviderCapabilities, ProviderDriverKind, ProviderInstanceId,
    ServerProviderAuth, ServerProviderModel, ThreadId,
};
use vanish_core::model::{
    BoxFuture, OpenSession, Opened, ProviderAdapter, ProviderError, ProviderErrorKind,
    ProviderResult, SessionLogin,
};
use vanish_core::sessions::Sessions;
use vanish_core::sessions::acp::{AcpAdapter, AcpConfig, AcpHost};
use vanish_core::sessions::claude::{ClaudeAdapter, ClaudeApp, ClaudeConfig, CompiledModel, Skill};
use vanish_core::sessions::codex::{CodexAdapter, CodexConfig, CodexHost, SampleUsage};
use vanish_core::sessions::mcp::{McpSession, McpSessions, McpStartupFailure};

use crate::claude::launch::Chat;
use crate::registry::{Account, OpenSessions, Providers, lock};
use crate::usage::{self, Login};

const WORK_CHECK: Duration = Duration::from_secs(30);

/// What chats need from the server around the accounts.
pub trait ChatHost: McpSessions + 'static {
    /// The folder of attached files.
    fn attachments_dir(&self) -> PathBuf;

    /// The replay agent, on a server that offers it.
    fn replay(&self) -> Option<Arc<dyn ProviderAdapter>> {
        None
    }

    /// Saves an approved tool of Vanish for its project. `false` when it could not be saved.
    fn remember_tool_approval(&self, approval: CodexMcpToolApproval) -> BoxFuture<'_, bool> {
        let _ = approval;
        Box::pin(std::future::ready(false))
    }

    /// Counts a `thread/sample` request of a Codex account: it leaves no rollout to read.
    fn record_sample(&self, instance_id: &ProviderInstanceId, sample: SampleUsage<'_>) {
        let _ = (instance_id, sample);
    }
}

/// The sign-in the process of a bridge was started with.
type Started = Arc<Mutex<Option<Arc<Login>>>>;

/// One account as its bridge sees the app.
#[derive(Clone)]
struct Link {
    providers: Providers,
    account: Arc<Account>,
    host: Arc<dyn ChatHost>,
    /// Ends the process before its token does.
    renewal: Arc<Mutex<Option<AbortHandle>>>,
    /// Set for Codex, whose process outlives a new sign-in of its account.
    login: Started,
}

impl Link {
    fn new(providers: &Providers, account: &Arc<Account>, host: &Arc<dyn ChatHost>) -> Self {
        Self {
            providers: providers.clone(),
            account: account.clone(),
            host: host.clone(),
            renewal: Arc::default(),
            login: Arc::default(),
        }
    }

    fn opened_login(&self) -> Option<OpenedLogin> {
        let login = lock(&self.login).clone()?;
        Some(OpenedLogin {
            login,
            providers: self.providers.clone(),
            id: self.account.id().clone(),
        })
    }

    /// Closes the account's chats when their token is about to expire: the next message opens them
    /// with a new one.
    fn renew_after(&self, lasts: Duration) {
        let (providers, id) = (self.providers.clone(), self.account.id().clone());
        let task = tokio::spawn(async move {
            tokio::time::sleep(lasts).await;
            let ids = [id];
            while providers.has_working_sessions(&ids, WORK_CHECK).await {}
            providers
                .close_sessions(&ids, "The ChatGPT connection is renewed.")
                .await;
        });
        if let Some(before) = lock(&self.renewal).replace(task.abort_handle()) {
            before.abort();
        }
    }
}

/// The sign-in an open chat runs on.
struct OpenedLogin {
    login: Arc<Login>,
    providers: Providers,
    id: ProviderInstanceId,
}

impl SessionLogin for OpenedLogin {
    fn is_current(&self, retry_login: Option<&ServerProviderAuth>) -> bool {
        self.providers.account(&self.id).is_some_and(|account| {
            let now = account.live().login.clone();
            self.login.is_current(&now, retry_login)
        })
    }

    fn changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.login.replaced())
    }
}

impl McpSessions for Link {
    fn mcp_session<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        self.host.mcp_session(thread_id)
    }

    fn report_mcp_startup(
        &self,
        thread_id: &ThreadId,
        instance_id: &ProviderInstanceId,
        server: &str,
        failure: Option<McpStartupFailure>,
    ) {
        self.host
            .report_mcp_startup(thread_id, instance_id, server, failure);
    }

    fn has_pending_wake<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        self.host.has_pending_wake(thread_id)
    }
}

impl AcpHost for Link {
    fn connect<'a>(
        &'a self,
        options: &'a SessionOptions,
    ) -> BoxFuture<'a, Result<(Agent, SessionInfo), vanish_acp::Error>> {
        Box::pin(async move {
            let result = Agent::start(options).await;
            if let Some(antigravity) = self.account.antigravity() {
                match &result {
                    Ok((_, info)) => {
                        let resumed = options.resume.is_some() || options.fork.is_some();
                        antigravity.session_started(Some(&options.cwd), info, resumed);
                    }
                    Err(vanish_acp::Error::AuthRequired(_)) => antigravity.signed_out(),
                    Err(_) => return result,
                }
                self.providers.show_antigravity(&self.account);
            }
            result
        })
    }

    fn attachments_dir(&self) -> PathBuf {
        self.host.attachments_dir()
    }

    fn session_changed(&self, cwd: &Path, info: &SessionInfo) {
        if self
            .account
            .antigravity()
            .is_some_and(|antigravity| antigravity.session_changed(cwd, info))
        {
            self.providers.show_antigravity(&self.account);
        }
    }
}

impl CodexHost for Link {
    fn connect<'a>(
        &'a self,
        launch: &'a Launch,
    ) -> BoxFuture<'a, Result<(Codex, Events), vanish_codex::Error>> {
        Box::pin(async move {
            // Before it starts: it reads the sign-in once.
            let account = self.providers.account(self.account.id());
            let login = account
                .as_ref()
                .unwrap_or(&self.account)
                .live()
                .login
                .clone();
            *lock(&self.login) = Some(login);
            let Some(plan) = self.account.codex().and_then(|codex| codex.plan()) else {
                return Codex::spawn(launch).await;
            };
            let ready = plan.ready(launch.clone()).await?;
            let started = Codex::spawn(&ready.launch).await?;
            self.renew_after(ready.lasts);
            Ok(started)
        })
    }

    fn remember_tool_approval(&self, approval: CodexMcpToolApproval) -> BoxFuture<'_, bool> {
        self.host.remember_tool_approval(approval)
    }

    fn attachments_dir(&self) -> PathBuf {
        self.host.attachments_dir()
    }

    fn models(&self) -> Vec<ServerProviderModel> {
        self.providers
            .snapshot(self.account.id())
            .map(|provider| provider.models)
            .unwrap_or_default()
    }

    fn sample_usage(&self, sample: SampleUsage<'_>) {
        self.host.record_sample(self.account.id(), sample);
    }

    fn usage_limits(&self, windows: &[UsageWindow]) {
        // A process goes on with the sign-in it started with, and reports the limits of that one.
        if self
            .opened_login()
            .is_some_and(|login| !login.is_current(None))
        {
            return;
        }
        self.providers.report_usage(
            self.account.id(),
            windows.iter().map(usage::codex_window).collect(),
        );
    }
}

/// A chat of a Claude account in its folder.
struct ClaudeLink {
    link: Link,
    cwd: Option<PathBuf>,
}

impl McpSessions for ClaudeLink {
    fn mcp_session<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        self.link.mcp_session(thread_id)
    }

    fn report_mcp_startup(
        &self,
        thread_id: &ThreadId,
        instance_id: &ProviderInstanceId,
        server: &str,
        failure: Option<McpStartupFailure>,
    ) {
        self.link
            .report_mcp_startup(thread_id, instance_id, server, failure);
    }

    fn has_pending_wake<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        self.link.has_pending_wake(thread_id)
    }
}

impl ClaudeApp for ClaudeLink {
    fn model(&self, selection: &ModelSelection) -> CompiledModel {
        let Some(account) = self.link.account.claude() else {
            return CompiledModel::plain(selection);
        };
        let options = selection
            .options
            .as_ref()
            .map(|options| options.0.as_slice())
            .unwrap_or_default();
        let found = account
            .catalog(self.cwd.as_deref())
            .compile(&selection.model, options);
        CompiledModel {
            api_model: found.api_model,
            effort: found.effort,
            ultrathink: found.ultrathink,
            thinking: found.thinking,
            fast_mode: found.fast_mode,
            ultracode: found.ultracode,
            pinned_alias: found.pinned_alias,
            context_window: found.context_window,
        }
    }

    fn skills<'a>(&'a self, cwd: Option<&'a str>) -> BoxFuture<'a, HashMap<String, Skill>> {
        let (account, cwd) = (self.link.account.clone(), cwd.map(PathBuf::from));
        Box::pin(async move {
            let read = move || {
                let skills = account
                    .claude()
                    .map(|claude| claude.skills(cwd.as_deref()))
                    .unwrap_or_default();
                let skill = |path, only| Skill {
                    path,
                    user_invocation_only: only,
                };
                skills
                    .into_iter()
                    .filter(|found| found.enabled)
                    .map(|found| {
                        (
                            found.name,
                            skill(found.path, found.user_invocation_only == Some(true)),
                        )
                    })
                    .collect()
            };
            tokio::task::spawn_blocking(read)
                .await
                .unwrap_or_else(|error| {
                    tracing::error!(%error, "could not read the skills of a chat");
                    HashMap::new()
                })
        })
    }

    fn usage_limit(&self, limit: &RateLimit) {
        let shown = self
            .link
            .providers
            .snapshot(self.link.account.id())
            .and_then(|provider| provider.usage_limits);
        if let Some(window) = usage::claude_event(limit, shown.as_ref()) {
            self.link
                .providers
                .report_usage(self.link.account.id(), vec![window]);
        }
    }

    fn session_started(&self, cwd: &str) {
        let (providers, cwd) = (self.link.providers.clone(), cwd.to_owned());
        tokio::spawn(async move { providers.rescan_folder(&cwd).await });
    }
}

type Bridge = Arc<dyn ProviderAdapter>;

/// The chats of one id of the settings.
struct Chats {
    id: ProviderInstanceId,
    kind: ProviderDriverKind,
    providers: Providers,
    env: vanish_core::Env,
    host: Arc<dyn ChatHost>,
    capabilities: OrchestrationV2ProviderCapabilities,
    /// The bridge of the account it was made for. Codex keeps one process for all its chats.
    bridge: Mutex<Option<Kept>>,
}

struct Kept {
    account: Arc<Account>,
    bridge: Bridge,
    link: Link,
}

fn refused(message: impl Into<String>) -> ProviderError {
    ProviderError::new(ProviderErrorKind::OpenSession, message)
}

/// The bridge of an account, for the chats of one folder where that matters.
fn bridge(
    link: Link,
    env: vanish_core::Env,
    cwd: Option<&Path>,
    chat: Chat,
) -> ProviderResult<Bridge> {
    let account = link.account.clone();
    let id = account.id().clone();
    if let Some(codex) = account.codex() {
        let config = CodexConfig {
            instance_id: id,
            launch: codex.launch(&link.providers.0.options.folder),
            subscription_sharing: codex.plan().is_some(),
            continuation_key: codex.continuation_key(),
            enabled: account.enabled(),
        };
        let providers = link.providers.clone();
        let adapter = CodexAdapter::new(env, Arc::new(link), config);
        providers.keep_codex(adapter.downgrade());
        return Ok(Arc::new(adapter));
    }
    if let Some(claude) = account.claude() {
        let config = ClaudeConfig {
            instance_id: id,
            claude: claude.worker().clone(),
            account: claude.account().clone(),
            executable: claude.executable(),
            settings: chat.settings,
            attachments_dir: link.host.attachments_dir(),
            additional_directories: chat.folders,
            permission_mode: chat.permission_mode,
            extra_args: chat.others,
            plugins: chat.plugins,
            append_system_prompt: chat.system_prompt,
            subagent_prompt_cache_ttl: claude.subagent_cache(cwd),
            resume_compaction: claude.claude_settings().idle_compaction
                != ClaudeSettingsIdleCompaction::Off,
        };
        let app = Arc::new(ClaudeLink {
            link,
            cwd: cwd.map(Path::to_owned),
        });
        let bridge =
            ClaudeAdapter::new(env, config, app).map_err(|error| refused(error.to_string()))?;
        return Ok(Arc::new(bridge));
    }
    if let Some(antigravity) = account.antigravity() {
        let config = AcpConfig {
            instance_id: id,
            launch: antigravity.launch().map_err(refused)?,
            default_model: antigravity.default_model(),
            continuation_key: Some(antigravity.continuation_key()),
            enabled: account.enabled(),
        };
        return Ok(Arc::new(AcpAdapter::new(env, Arc::new(link), config)));
    }
    if account.replay().is_some()
        && let Some(agent) = link.host.replay()
    {
        return Ok(agent);
    }
    Err(refused("Vanish cannot run chats on this provider yet."))
}

impl Chats {
    fn account(&self) -> Option<Arc<Account>> {
        self.providers.account(&self.id)
    }

    fn link(&self, account: &Arc<Account>) -> Link {
        Link::new(&self.providers, account, &self.host)
    }

    /// The account's bridge; a new one for each folder where the folder decides how to start.
    fn bridge(&self, account: &Arc<Account>, cwd: Option<&Path>) -> ProviderResult<Bridge> {
        if let Some(claude) = account.claude() {
            let chat = claude
                .chat(cwd)
                .map_err(|error| refused(error.to_string()))?;
            return bridge(self.link(account), self.env.clone(), cwd, chat);
        }
        if account.antigravity().is_some() {
            // The default model is known better after each chat.
            return bridge(self.link(account), self.env.clone(), None, Chat::default());
        }
        let mut kept = lock(&self.bridge);
        if let Some(kept) = kept
            .as_ref()
            .filter(|kept| Arc::ptr_eq(&kept.account, account))
        {
            return Ok(kept.bridge.clone());
        }
        let link = self.link(account);
        let bridge = bridge(link.clone(), self.env.clone(), None, Chat::default())?;
        *kept = Some(Kept {
            account: account.clone(),
            bridge: bridge.clone(),
            link,
        });
        Ok(bridge)
    }

    async fn open_chat(&self, request: OpenSession) -> ProviderResult<Opened> {
        let account = self
            .account()
            .filter(|account| account.enabled())
            .ok_or_else(|| {
                refused(format!(
                    "The provider account '{}' is turned off or gone.",
                    self.id
                ))
            })?;
        if account.sign_in.is_changing() {
            return Err(refused(
                "This provider's sign-in is changing. Try again after it finishes.",
            ));
        }
        if let Some(folder) = account.missing_folder().await {
            return Err(refused(format!(
                "The folder {} of this account does not exist. Sign in to the account in Settings, then send the message again.",
                folder.display()
            )));
        }
        let _using = self.providers.use_program(&self.id).await;
        // Waiting for an update can take long.
        if !self
            .account()
            .is_some_and(|now| Arc::ptr_eq(&now, &account))
        {
            return Err(refused(
                "Provider configuration changed before session start.",
            ));
        }
        let cwd = request.runtime_policy.cwd.clone().map(PathBuf::from);
        self.bridge(&account, cwd.as_deref())?.open(request).await
    }
}

impl ProviderAdapter for Chats {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.id
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.kind
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        self.capabilities.clone()
    }

    fn continuation_key(&self) -> Option<String> {
        self.account().map(|account| account.continuation_key())
    }

    fn enabled(&self) -> bool {
        self.account().is_some_and(|account| account.enabled())
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        Box::pin(self.open_chat(request))
    }

    fn login(&self) -> Option<Arc<dyn SessionLogin>> {
        let login = lock(&self.bridge).as_ref()?.link.opened_login()?;
        Some(Arc::new(login))
    }

    fn limit_reached(&self) {
        let (providers, id) = (self.providers.clone(), self.id.clone());
        tokio::spawn(async move { providers.refresh_usage(Some(&id)).await });
    }
}

impl OpenSessions for std::sync::Weak<Sessions> {
    fn working<'a>(
        &'a self,
        instances: &'a [ProviderInstanceId],
    ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            match self.upgrade() {
                Some(sessions) => sessions.are_working(instances).await,
                None => false,
            }
        })
    }

    fn close<'a>(
        &'a self,
        instances: &'a [ProviderInstanceId],
        detail: &'a str,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            if let Some(sessions) = self.upgrade() {
                sessions.close_instances(instances, detail).await;
            }
        })
    }
}

impl Providers {
    fn adapters(&self, env: &vanish_core::Env, host: &Arc<dyn ChatHost>) -> Vec<Bridge> {
        let chats = |account: Arc<Account>| -> Option<Bridge> {
            let link = Link::new(self, &account, host);
            let capabilities = match bridge(link, env.clone(), None, Chat::default()) {
                Ok(bridge) => bridge.capabilities(),
                Err(error) => {
                    tracing::debug!(instance = %account.id(), error = error.message, "no chats on this account");
                    return None;
                }
            };
            Some(Arc::new(Chats {
                capabilities,
                id: account.id().clone(),
                kind: account.driver().id(),
                providers: self.clone(),
                env: env.clone(),
                host: host.clone(),
                bridge: Mutex::default(),
            }))
        };
        self.accounts().into_iter().filter_map(chats).collect()
    }

    /// Lets chats run on the accounts, now and as the settings change, for as long as the returned
    /// task runs. Call it once.
    #[must_use]
    pub fn serve_chats(
        &self,
        sessions: &Arc<Sessions>,
        env: vanish_core::Env,
        host: Arc<dyn ChatHost>,
    ) -> JoinHandle<()> {
        let providers = self.clone();
        sessions.use_runtime_modes(Arc::new(move |id| providers.runtime_modes(id)));
        self.use_sessions(Arc::new(Arc::downgrade(sessions)));
        let mut changes = self.account_changes();
        // One that could not be started had no adapter, so being turned on counts as new.
        let known = |providers: &Providers| -> BTreeSet<(ProviderInstanceId, &'static str, bool)> {
            let can_start = |account: &Account| {
                account
                    .antigravity()
                    .is_none_or(|found| found.data_folder().is_some())
            };
            providers
                .accounts()
                .iter()
                .map(|account| {
                    let kind = account.driver().kind();
                    (account.id().clone(), kind, can_start(account))
                })
                .collect()
        };
        changes.mark_unchanged();
        let mut shown = known(self);
        sessions.use_adapters(self.adapters(&env, &host));
        let (providers, sessions) = (self.clone(), Arc::downgrade(sessions));
        tokio::spawn(async move {
            while changes.changed().await.is_ok() {
                let Some(sessions) = sessions.upgrade() else {
                    return;
                };
                let now = known(&providers);
                if now != shown {
                    sessions.use_adapters(providers.adapters(&env, &host));
                    shown = now;
                }
            }
        })
    }
}
