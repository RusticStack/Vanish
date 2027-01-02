//! Open provider sessions and what comes out of them, and the bridges to the provider crates.

pub mod acp;
pub mod attachments;
mod batch;
pub mod bridge;
pub mod claude;
pub mod codex;
mod ingest;
pub mod instructions;
mod machine;
pub mod mcp;
mod media;
mod mentions;
pub mod notification;
pub(crate) mod orphans;
pub mod presentation;
mod pump;
mod release;
pub mod replay;
mod run;
mod shared;
mod sign_in;
mod stall;
mod suggestion;
mod trim;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use vanish_contracts::{
    AgentSession, OrchestrationV2ContextHandoff, OrchestrationV2ContextPart,
    OrchestrationV2DomainEventProviderSessionAttachedType, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderThread, ProviderDriverKind, ProviderInstanceId, ProviderSessionId,
    ProviderThreadId, ReleaseSessionInput, ReleaseSessionOutcome, RunId, RuntimeMode, ThreadId,
};
use vanish_git::driver::GitDriver;
use vanish_github::repo::Locator;
use vanish_github::source::SourceControl;

pub use self::batch::Viewed;
pub use self::machine::Machine;

use self::batch::Batcher;
use self::ingest::Ingest;
use self::pump::{Close, Command, Pump};
use self::release::Reason;
use self::run::{Deps, Run};
use self::shared::{Account, Entry, Key, Shared};
use crate::Env;
use crate::decide::FactScope;
use crate::effects::Launches;
#[cfg(doc)]
use crate::model::ProviderErrorKind;
use crate::model::{
    ContinuationRequest, Error, EventBody, EventMeta, ImportOrigin, IngestInput, OpenSession,
    Opened, ProviderAdapter, ProviderError, ProviderErrorKind as Kind, ProviderFacts,
    ProviderSession, SessionFacts, SessionWork, StoredEvent, TurnInput, Update, Write,
};
use crate::store::reads;
use crate::streams::Live;

/// Names the thread in the environment of its agent's processes, for the search for local servers.
const THREAD_ENV: &str = "VANISH_THREAD_ID";
/// How long an agent may take to say what fills its context.
const CONTEXT_ANSWER: Duration = Duration::from_secs(5);
const PROBE: Duration = Duration::from_secs(5);

/// What [`Sessions::open`] gives back.
#[derive(Clone)]
pub struct OpenedSession {
    pub session: Arc<dyn ProviderSession>,
    pub provider_thread: Box<OrchestrationV2ProviderThread>,
    pub provider_session: Box<OrchestrationV2ProviderSession>,
}

/// See [`Sessions::hold`].
pub struct SessionHold {
    token: Option<Arc<()>>,
    commands: mpsc::UnboundedSender<Command>,
}

impl Drop for SessionHold {
    fn drop(&mut self) {
        self.token = None;
        // The idle limit starts when the last hold goes.
        let _ = self.commands.send(Command::Touch);
    }
}

/// See [`Sessions::use_runtime_modes`].
pub type RuntimeModes = Arc<dyn Fn(&ProviderInstanceId) -> Vec<RuntimeMode> + Send + Sync>;

type Adapters = BTreeMap<ProviderInstanceId, Arc<dyn ProviderAdapter>>;

fn by_instance(adapters: Vec<Arc<dyn ProviderAdapter>>) -> Adapters {
    adapters
        .into_iter()
        .map(|adapter| (adapter.instance_id().clone(), adapter))
        .collect()
}

pub struct Sessions {
    shared: Arc<Shared>,
    adapters: RwLock<Adapters>,
    runtime_modes: OnceLock<RuntimeModes>,
    source: OnceLock<SourceControl>,
    continuations:
        Mutex<Option<mpsc::UnboundedReceiver<(ProviderDriverKind, ContinuationRequest)>>>,
}

fn key(session_id: &ProviderSessionId, thread_id: &ThreadId) -> Key {
    (session_id.clone(), thread_id.clone())
}

fn refused(kind: Kind, message: impl Into<String>) -> Error {
    Error::Provider(ProviderError::new(kind, message))
}

fn closed() -> Error {
    refused(Kind::SessionStopped, "The provider session is closed.")
}

impl Sessions {
    #[must_use]
    pub fn new(env: Env, live: Arc<Live>, adapters: Vec<Arc<dyn ProviderAdapter>>) -> Arc<Self> {
        let ingest = Ingest {
            clock: Arc::clone(&env.clock),
            ids: Arc::clone(&env.ids),
        };
        let deps = Deps {
            store: env.store.clone(),
            batcher: Batcher::new(env.store.clone(), ingest.clone()),
            ingest,
            git: Arc::default(),
            launches: Arc::default(),
        };
        let (continuations, requests) = mpsc::unbounded_channel();
        Arc::new(Self {
            shared: Shared::new(env, live, deps, continuations),
            adapters: RwLock::new(by_instance(adapters)),
            runtime_modes: OnceLock::new(),
            source: OnceLock::new(),
            continuations: Mutex::new(Some(requests)),
        })
    }

    /// Lets ingestion see that git renamed a branch while a child thread was being created.
    pub fn use_git(&self, git: GitDriver) {
        let _ = self.shared.deps.git.set(git);
    }

    /// Lets a turn name the CLI of its checkout's primary remote.
    pub fn use_source(&self, source: SourceControl) {
        let _ = self.source.set(source);
    }

    /// Where runs report how delegated starts went and which errors their accounts answered with.
    pub fn use_launches(&self, launches: Arc<Launches>) {
        let _ = self.shared.deps.launches.set(launches);
    }

    /// Who answers for the computer: servers agents left running, and the network.
    pub fn use_machine(&self, machine: Arc<dyn Machine>) {
        let _ = self.shared.machine.set(machine);
    }

    /// Tells which threads a client has open: their updates are written first, and their token
    /// usage as it comes.
    pub fn use_viewers(&self, viewed: Viewed) {
        self.shared.deps.batcher.use_viewers(viewed);
    }

    /// A client opened the thread: usage held for it is written now.
    pub fn viewed(&self, thread_id: &ThreadId) {
        for (key, entry) in &self.shared.registry().sessions {
            if key.1 == *thread_id {
                let _ = entry.commands.send(Command::Viewed);
            }
        }
    }

    /// Replaces the accounts, after the user added, changed or removed one. Sessions that are
    /// open keep the adapter they were opened with: [`Self::close_instances`] ends those of a
    /// changed or removed instance.
    pub fn use_adapters(&self, adapters: Vec<Arc<dyn ProviderAdapter>>) {
        let mut held = self
            .adapters
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        *held = by_instance(adapters);
    }

    /// Where the runtime modes an instance offers come from: its provider status.
    pub fn use_runtime_modes(&self, modes: RuntimeModes) {
        let _ = self.runtime_modes.set(modes);
    }

    #[must_use]
    pub fn adapter(&self, instance_id: &ProviderInstanceId) -> Option<Arc<dyn ProviderAdapter>> {
        self.adapters().get(instance_id).cloned()
    }

    fn adapters(&self) -> std::sync::RwLockReadGuard<'_, Adapters> {
        self.adapters.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn offered_modes(
        &self,
        instance_id: &ProviderInstanceId,
        driver: &ProviderDriverKind,
    ) -> Vec<RuntimeMode> {
        if let Some(modes) = self.runtime_modes.get() {
            modes(instance_id)
        } else if driver.as_str() == "antigravity" {
            // Antigravity has no mode that decides for itself.
            vec![
                RuntimeMode::ApprovalRequired,
                RuntimeMode::AutoAcceptEdits,
                RuntimeMode::FullAccess,
            ]
        } else {
            Vec::new()
        }
    }

    /// Whether one of these instances has a session that is opening, has a turn running, or
    /// still has background work or a running command.
    pub async fn are_working(&self, instance_ids: &[ProviderInstanceId]) -> bool {
        self.any_working(|_, id| instance_ids.contains(id)).await
    }

    /// Whether a move can leave this thread's local processes behind. Never opens or closes one.
    pub async fn can_move(&self, thread_id: &ThreadId) -> bool {
        !self.any_working(|key, _| &key.1 == thread_id).await
    }

    async fn any_working(&self, matches: impl Fn(&Key, &ProviderInstanceId) -> bool) -> bool {
        let open: Vec<_> = {
            let registry = self.shared.registry();
            if registry.opening.iter().any(|(key, id)| matches(key, id)) {
                return true;
            }
            registry
                .sessions
                .iter()
                .filter(|(key, entry)| matches(key, &entry.instance_id))
                .map(|(_, entry)| entry.commands.clone())
                .collect()
        };
        let deadline = tokio::time::Instant::now() + PROBE;
        for commands in open {
            let (reply, work) = oneshot::channel();
            if commands.send(Command::Working(reply)).is_err()
                || !matches!(tokio::time::timeout_at(deadline, work).await, Ok(Ok(false)))
            {
                return true;
            }
        }
        false
    }

    #[must_use]
    pub fn open_sessions(&self) -> Vec<(ProviderSessionId, ThreadId)> {
        self.shared.registry().sessions.keys().cloned().collect()
    }

    /// Live bindings only. A shared provider's status cannot identify them.
    #[must_use]
    pub fn attachments(&self) -> watch::Receiver<Vec<AgentSession>> {
        self.shared.attachments.subscribe()
    }

    /// Release a finished chat without stopping a turn, detaching history or starting a provider.
    pub async fn release_idle(&self, input: ReleaseSessionInput) -> ReleaseSessionOutcome {
        use ReleaseSessionOutcome as Outcome;
        let key = (input.provider_session_id, input.thread_id);
        let commands = {
            let registry = self.shared.registry();
            let Some(entry) = registry.sessions.get(&key) else {
                return Outcome::Changed;
            };
            if entry.provider_thread.id != input.provider_thread_id {
                return Outcome::Changed;
            }
            entry.commands.clone()
        };
        let (reply, result) = oneshot::channel();
        if commands
            .send(Command::Release(input.latest_run_id, reply))
            .is_err()
        {
            return Outcome::Unconfirmed;
        }
        result.await.unwrap_or(Outcome::Unconfirmed)
    }

    /// Whether the thread has an open session on this instance.
    #[must_use]
    pub fn is_open_on(&self, thread_id: &ThreadId, instance_id: &ProviderInstanceId) -> bool {
        let registry = self.shared.registry();
        let mut sessions = registry.sessions.iter();
        sessions.any(|((_, id), entry)| id == thread_id && entry.instance_id == *instance_id)
    }

    /// Closes the thread's session unless it has work, so that the next message opens it anew.
    /// Whether none is open now.
    pub async fn close_if_idle(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
        detail: &str,
    ) -> bool {
        let key = key(session_id, thread_id);
        let _lock = self.shared.lock(key.clone()).await;
        let Some((_, commands, _)) = self.handle(session_id, thread_id) else {
            return true;
        };
        let close = Close {
            unless_busy: true,
            ..Close::new(Reason::ManualShutdown, Some(detail.to_owned()))
        };
        let (reply, released) = oneshot::channel();
        if commands.send(Command::Close(close, reply)).is_ok() && released.await == Ok(false) {
            return false;
        }
        self.shared.remove(&key);
        true
    }

    /// Releases every open session of these instances, as a sign-in change does.
    pub async fn close_instances(&self, instance_ids: &[ProviderInstanceId], detail: &str) {
        for key in self.shared.keys() {
            let _lock = self.shared.lock(key.clone()).await;
            let commands = self
                .shared
                .registry()
                .sessions
                .get(&key)
                .filter(|entry| instance_ids.contains(&entry.instance_id))
                .map(|entry| entry.commands.clone());
            let Some(commands) = commands else {
                continue;
            };
            let close = Close::new(Reason::ManualShutdown, Some(detail.to_owned()));
            let (reply, released) = oneshot::channel();
            if commands.send(Command::Close(close, reply)).is_ok() {
                let _ = released.await;
            }
            self.shared.remove(&key);
        }
    }

    /// The provider part of [`crate::model::Facts`], as it is now.
    pub async fn facts(
        &self,
    ) -> (
        BTreeMap<ProviderInstanceId, ProviderFacts>,
        BTreeMap<ProviderSessionId, SessionFacts>,
    ) {
        self.facts_for(FactScope::All).await
    }

    pub(crate) async fn facts_for(
        &self,
        scope: FactScope<'_>,
    ) -> (
        BTreeMap<ProviderInstanceId, ProviderFacts>,
        BTreeMap<ProviderSessionId, SessionFacts>,
    ) {
        if matches!(scope, FactScope::Stored) {
            return Default::default();
        }
        let providers = self
            .adapters()
            .iter()
            .map(|(id, adapter)| {
                let driver = adapter.driver().clone();
                let facts = ProviderFacts {
                    supported_runtime_modes: self.offered_modes(id, &driver),
                    driver: Some(driver),
                    continuation_key: adapter.continuation_key(),
                    enabled: adapter.enabled(),
                    capabilities: Some(Box::new(adapter.capabilities())),
                };
                (id.clone(), facts)
            })
            .collect();
        if matches!(scope, FactScope::Providers) {
            return (providers, BTreeMap::new());
        }
        let mut sessions: BTreeMap<ProviderSessionId, SessionFacts> = BTreeMap::new();
        // After a restart a peer can already be live while this thread has yet to reopen.
        // If membership cannot be read, check all live sessions as before.
        let selected = if let FactScope::Thread(thread) = scope {
            let peers = self
                .shared
                .registry()
                .sessions
                .keys()
                .any(|(_, owner)| owner != thread);
            if peers {
                let id = thread.clone();
                self.shared
                    .env
                    .store
                    .read(move |conn| reads::bound_session_ids(conn, &id))
                    .await
                    .ok()
            } else {
                Some(Default::default())
            }
        } else {
            None
        };
        let open = {
            let registry = self.shared.registry();
            // A provider can have many native threads sharing the same session record.
            let mut open = BTreeMap::new();
            for ((id, owner), entry) in &registry.sessions {
                if let (FactScope::Thread(thread), Some(selected)) = (scope, &selected)
                    && owner != thread
                    && !selected.contains(id.as_str())
                {
                    continue;
                }
                let (_, _, peers) = open
                    .entry(id.clone())
                    .or_insert_with(|| (entry.driver.clone(), entry.record.clone(), Vec::new()));
                peers.push(Arc::clone(&entry.session));
            }
            open
        };
        let deadline = tokio::time::Instant::now() + PROBE;
        for (session_id, (driver, record, peers)) in open {
            let Some(first) = peers.first() else {
                continue;
            };
            let mut facts = SessionFacts {
                provider_session: record,
                background_tasks_end_with_process: first.background_tasks_end_with_process(),
                idle_timeout: first.idle_timeout(),
                running_detached_command: None,
                has_background_work: false,
                reports_steer_acceptance: matches!(driver.as_str(), "claudeAgent" | "codex"),
            };
            for peer in peers {
                // One budget for the decision. An unasked or unresponsive peer counts as busy.
                if tokio::time::Instant::now() >= deadline {
                    facts.has_background_work = true;
                    break;
                }
                let work = tokio::time::timeout_at(deadline, peer.work())
                    .await
                    .ok()
                    .flatten();
                facts.has_background_work |= work.is_none_or(|work| work.background == Some(true));
                facts.running_detached_command = facts
                    .running_detached_command
                    .max(work.and_then(|work| work.detached));
            }
            sessions.insert(session_id, facts);
        }
        (providers, sessions)
    }

    /// The thread's session, opening or resuming it first when there is none that matches
    /// `request`. A failed resume is the adapter's [`Error::Provider`] and leaves nothing open.
    /// `fork_native_session` of the request is set here.
    pub async fn open(
        &self,
        instance_id: &ProviderInstanceId,
        mut request: OpenSession,
    ) -> Result<OpenedSession, Error> {
        let adapter = self.adapter(instance_id).ok_or_else(|| {
            refused(
                Kind::OpenSession,
                format!("Provider instance {instance_id} is not available."),
            )
        })?;
        if let Some(cwd) = &request.runtime_policy.cwd
            && is_missing_directory(cwd).await
        {
            return Err(refused(
                Kind::OpenSession,
                format!(
                    "This thread's workspace folder no longer exists or is not a directory: {cwd}"
                ),
            ));
        }
        let key = key(&request.provider_session_id, &request.thread_id);
        let _lock = self.shared.lock(key.clone()).await;
        let _opening = self.shared.opening(key.clone(), instance_id.clone());
        self.drop_dead_connection(&key).await;
        if let Some(open) = self
            .reusable(&key, instance_id, adapter.driver(), &request)
            .await?
        {
            return Ok(open);
        }
        let native = (request.provider_thread.as_deref())
            .and_then(|thread| thread.native_thread_ref.as_ref()?.native_id.clone())
            .or_else(|| request.initial_native_thread_id.clone());
        request.fork_native_session = match native {
            Some(native_session_id) => {
                let origin = ImportOrigin {
                    driver: adapter.driver().clone(),
                    native_session_id,
                };
                let thread_id = request.thread_id.clone();
                let store = &self.shared.env.store;
                store
                    .read(move |conn| reads::import_fork_pending(conn, &thread_id, &origin))
                    .await?
            }
            None => false,
        };
        let cwd = request.runtime_policy.cwd.clone();
        let forking = request.fork_native_session;
        let thread_id = request.thread_id.clone();
        let session_id = request.provider_session_id.clone();
        if let Some(machine) = self.shared.machine.get() {
            machine.forget_agent(&thread_id);
        }
        // A fresh native conversation may arrive with an adapter-generated id. The
        // first turn already has its stored id, which its terminal event will use.
        let stored_id = request
            .provider_thread
            .as_ref()
            .filter(|thread| thread.native_thread_ref.is_none())
            .map(|thread| thread.id.clone());
        let Opened {
            session,
            mut provider_thread,
            provider_session,
            updates,
        } = adapter.open(request).await?;
        if let Some(id) = stored_id {
            provider_thread.id = id;
        }
        if let Err(error) = self
            .record_attached(&thread_id, instance_id, &provider_session)
            .await
        {
            let _ = session.close().await;
            return Err(error);
        }
        if forking {
            // The first turn opened a copy of the imported session: later turns resume it.
            let driver = adapter.driver().clone();
            if let Err(error) = self
                .record_fork(
                    &session_id,
                    instance_id,
                    &thread_id,
                    driver,
                    &provider_thread,
                )
                .await
            {
                let _ = session.close().await;
                return Err(error);
            }
        }
        let (commands, receiver) = mpsc::unbounded_channel();
        // Asked after the opening, so that it is the sign-in the process has read.
        let account = Account {
            login: adapter.login(),
            adapter: Arc::clone(&adapter),
        };
        let login = account.login.clone();
        self.shared.registry().sessions.insert(
            key.clone(),
            Entry {
                session: Arc::clone(&session),
                account,
                commands,
                instance_id: instance_id.clone(),
                driver: adapter.driver().clone(),
                cwd,
                record: provider_session.clone(),
                provider_thread: provider_thread.clone(),
                holds: Arc::new(()),
                internet_address: (self.shared.machine.get())
                    .and_then(|machine| machine.internet_address()),
            },
        );
        self.shared.attach(&key);
        let pump = Pump::new(
            Arc::clone(&self.shared),
            key,
            instance_id.clone(),
            Arc::clone(&session),
            login,
            updates,
            receiver,
        );
        tokio::spawn(pump.run());
        Ok(OpenedSession {
            session,
            provider_thread,
            provider_session,
        })
    }

    /// After a network change an agent waits minutes for an answer on its dead connection. An idle
    /// session is closed instead, so that the turn that comes now opens a new one; one that has to
    /// stay open waits this once.
    async fn drop_dead_connection(&self, key: &Key) {
        let Some(machine) = self.shared.machine.get() else {
            return;
        };
        let last = (self.shared.registry().sessions.get(key)).map(|entry| entry.internet_address);
        let (Some(last), Some(now)) = (last, machine.internet_address()) else {
            return;
        };
        if last.is_some_and(|last| !machine::connections_died(machine.as_ref(), last, now)) {
            return;
        }
        let commands = {
            let mut registry = self.shared.registry();
            let Some(entry) = registry.sessions.get_mut(key) else {
                return;
            };
            entry.internet_address = Some(now);
            (last.is_some() && entry.session.releases_on_network_change())
                .then(|| entry.commands.clone())
        };
        if let Some(commands) = commands {
            let (reply, closed) = oneshot::channel();
            if commands.send(Command::Disconnected(reply)).is_ok() {
                let _ = closed.await;
            }
        }
    }

    /// The open session of the key when it still fits `request`; else it is closed first.
    async fn reusable(
        &self,
        key: &Key,
        instance_id: &ProviderInstanceId,
        driver: &ProviderDriverKind,
        request: &OpenSession,
    ) -> Result<Option<OpenedSession>, Error> {
        let (open, commands, stale) = {
            let registry = self.shared.registry();
            let Some(entry) = registry.sessions.get(key) else {
                return Ok(None);
            };
            if entry.driver != *driver {
                return Err(refused(
                    Kind::OpenSession,
                    "This thread belongs to a different provider integration. Choose another \
                     provider to continue.",
                ));
            }
            let native = |thread: &OrchestrationV2ProviderThread| {
                thread
                    .native_thread_ref
                    .as_ref()
                    .and_then(|native| native.native_id.clone())
            };
            let stale = if entry.cwd != request.runtime_policy.cwd {
                Some("The thread's working directory changed.".to_owned())
            } else if entry.instance_id != *instance_id {
                Some(format!(
                    "Provider instance {} was reconfigured.",
                    entry.instance_id
                ))
            } else if request
                .provider_thread
                .as_deref()
                .and_then(native)
                .is_some_and(|wanted| Some(wanted) != native(&entry.provider_thread))
            {
                Some("The thread moved to another native session.".to_owned())
            } else {
                None
            };
            let open = OpenedSession {
                session: Arc::clone(&entry.session),
                provider_thread: entry.provider_thread.clone(),
                provider_session: entry.record.clone(),
            };
            (open, entry.commands.clone(), stale)
        };
        let Some(detail) = stale else {
            let _ = commands.send(Command::Touch);
            return Ok(Some(open));
        };
        let close = Close {
            unless_busy: true,
            ..Close::new(Reason::ManualShutdown, Some(detail))
        };
        let (reply, released) = oneshot::channel();
        // A task that is gone has released the session already.
        if commands.send(Command::Close(close, reply)).is_ok() && released.await == Ok(false) {
            return Err(refused(
                Kind::OpenSession,
                "The session is still busy in the previous working directory. Retry when the \
                 turn finishes.",
            ));
        }
        self.shared.remove(key);
        Ok(None)
    }

    async fn record_attached(
        &self,
        thread_id: &ThreadId,
        instance_id: &ProviderInstanceId,
        record: &OrchestrationV2ProviderSession,
    ) -> Result<(), Error> {
        let env = &self.shared.env;
        let (ids, at) = (Arc::clone(&env.ids), env.clock.now());
        let (thread_id, instance_id) = (thread_id.clone(), instance_id.clone());
        let record = record.clone();
        env.store
            .transact(move |tx| {
                let deleted = reads::thread(tx.conn(), &thread_id)?
                    .is_none_or(|thread| thread.deleted_at.is_some());
                if deleted {
                    return Err(refused(
                        Kind::OpenSession,
                        format!("Thread {thread_id} was deleted while its session opened."),
                    ));
                }
                let id = orphans::event_id(ids.as_ref())?;
                let mut meta = EventMeta::new(id, thread_id.clone(), at);
                meta.driver = Some(record.driver.clone());
                meta.provider_instance_id = Some(instance_id);
                let event = meta.event(EventBody::ProviderSession(
                    OrchestrationV2DomainEventProviderSessionAttachedType::ProviderSessionAttached,
                    Box::new(record),
                ));
                tx.write(Write {
                    events: vec![event],
                    thread_id: Some(thread_id),
                    ..Write::default()
                })?;
                Ok(())
            })
            .await
    }

    async fn record_fork(
        &self,
        session_id: &ProviderSessionId,
        instance_id: &ProviderInstanceId,
        thread_id: &ThreadId,
        driver: ProviderDriverKind,
        provider_thread: &OrchestrationV2ProviderThread,
    ) -> Result<(), Error> {
        let input = IngestInput {
            provider_session_id: session_id.clone(),
            provider_instance_id: instance_id.clone(),
            command_id: None,
            thread_id: thread_id.clone(),
            run_id: None,
            node_id: None,
            update: Update::ProviderThreadUpdated {
                driver,
                provider_thread: Box::new(provider_thread.clone()),
                pending_background_work: None,
                session_scoped: Some(true),
                retained_native_turn_ids: None,
            },
            write_if_run_current: None,
            write_if_provider_thread_owner: None,
        };
        let ingest = self.shared.deps.ingest.clone();
        let thread_id = thread_id.clone();
        self.shared
            .env
            .store
            .transact(move |tx| {
                ingest.apply(tx, &input)?;
                tx.import_forked(&thread_id)
            })
            .await
    }

    /// The open session of the thread; asking counts as activity.
    pub async fn get(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
    ) -> Option<Arc<dyn ProviderSession>> {
        let registry = self.shared.registry();
        let entry = registry.sessions.get(&key(session_id, thread_id))?;
        let _ = entry.commands.send(Command::Touch);
        Some(Arc::clone(&entry.session))
    }

    /// What fills the context of the thread's agent; `None` when none runs or it cannot tell.
    ///
    /// # Errors
    ///
    /// When the store cannot be read or the agent does not answer.
    pub async fn context_parts(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<Vec<OrchestrationV2ContextPart>>, Error> {
        let id = thread_id.clone();
        let session_id = self
            .shared
            .env
            .store
            .read(move |conn| {
                let active =
                    reads::thread(conn, &id)?.and_then(|thread| thread.active_provider_thread_id);
                let Some(active) = active else {
                    return Ok(None);
                };
                Ok(reads::provider_thread(conn, &active)?
                    .and_then(|thread| thread.provider_session_id))
            })
            .await?;
        let Some(session_id) = session_id else {
            return Ok(None);
        };
        let Some(session) = self.get(&session_id, thread_id).await else {
            return Ok(None);
        };
        tokio::time::timeout(CONTEXT_ANSWER, session.context_parts())
            .await
            .map_err(|_| ProviderError::new(Kind::Protocol, "no answer in time"))?
            .map_err(Into::into)
    }

    #[must_use]
    pub fn is_live(&self, session_id: &ProviderSessionId) -> bool {
        self.shared.is_live(session_id)
    }

    fn handle(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
    ) -> Option<(
        Arc<dyn ProviderSession>,
        mpsc::UnboundedSender<Command>,
        Account,
    )> {
        let registry = self.shared.registry();
        let entry = registry.sessions.get(&key(session_id, thread_id))?;
        Some((
            Arc::clone(&entry.session),
            entry.commands.clone(),
            entry.account.clone(),
        ))
    }

    /// Never resolve a host for an idle session or a replay.
    async fn primary_repository(
        &self,
        session_id: &ProviderSessionId,
        turn: &TurnInput,
    ) -> Option<Locator> {
        let source = self.source.get()?;
        let cwd = Path::new(turn.runtime_policy.cwd.as_deref()?);
        {
            let registry = self.shared.registry();
            let entry = registry
                .sessions
                .get(&key(session_id, &turn.app_thread.id))?;
            if entry.driver.as_str() == "devReplay" {
                return None;
            }
        }
        source.turn_repository(cwd).await
    }

    /// Starts a turn on an open session and ingests its updates from then on. The run, attempt
    /// and root node are stored as running already.
    ///
    /// `Ok`: the provider accepted the turn, or its failed end is stored.
    /// [`ProviderErrorKind::ResumeThread`]: the native session was gone before the prompt and
    /// nothing was written, so the caller can open a fresh one, or call [`Self::fail_turn`].
    /// [`ProviderErrorKind::SessionStopped`]: the session closed meanwhile; open it again.
    pub async fn start_turn(
        &self,
        session_id: &ProviderSessionId,
        mut turn: TurnInput,
        inline_handoffs: Vec<OrchestrationV2ContextHandoff>,
    ) -> Result<(), Error> {
        let (session, commands, account) = self
            .handle(session_id, &turn.app_thread.id)
            .ok_or_else(closed)?;
        let Some(run) = Run::open(
            self.shared.deps.clone(),
            self.shared.env.settings.settings(),
            Arc::clone(&session),
            account,
            session_id.clone(),
            &turn,
            inline_handoffs,
        )
        .await?
        else {
            return Ok(());
        };
        let run_id = turn.run_id.clone();
        let attempt_id = turn.attempt_id.clone();
        let (reply, registered) = oneshot::channel();
        commands
            .send(Command::Start(Box::new(run), reply))
            .map_err(|_| closed())?;
        registered.await.map_err(|_| closed())?;
        let compact = turn.message.attachments.is_empty()
            && turn.message.text.trim().eq_ignore_ascii_case("/compact");
        let started = if compact {
            session.compact(turn).await
        } else {
            turn.primary_repository =
                tokio::time::timeout(PROBE, self.primary_repository(session_id, &turn))
                    .await
                    .ok()
                    .flatten();
            session.start_turn(turn).await
        };
        let launches = self.shared.deps.launches.get();
        let Err(error) = started else {
            if let Some(launches) = launches {
                launches.accepted(&attempt_id);
            }
            return Ok(());
        };
        if let Some(launches) = launches {
            launches.finish(&attempt_id, false);
        }
        let run = take(&commands, run_id).await;
        match error.kind {
            Kind::ResumeThread | Kind::SessionStopped => Err(error.into()),
            _ => {
                if let Some(run) = run {
                    run.fail_start(&error.message).await?;
                }
                Ok(())
            }
        }
    }

    /// Ends the run of a turn that could not be started.
    pub async fn fail_turn(
        &self,
        session_id: &ProviderSessionId,
        turn: &TurnInput,
        error: &ProviderError,
    ) -> Result<(), Error> {
        if let Some((_, commands, _)) = self.handle(session_id, &turn.app_thread.id)
            && let Some(run) = take(&commands, turn.run_id.clone()).await
        {
            return run.fail_start(&error.message).await;
        }
        run::fail_unstarted(&self.shared.deps, turn, &error.message).await
    }

    /// Keeps the thread's session from closing while the guard lives.
    pub async fn hold(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
    ) -> Option<SessionHold> {
        let registry = self.shared.registry();
        let entry = registry.sessions.get(&key(session_id, thread_id))?;
        entry.commands.send(Command::Touch).ok()?;
        Some(SessionHold {
            token: Some(Arc::clone(&entry.holds)),
            commands: entry.commands.clone(),
        })
    }

    /// The requests of sessions whose agent went on by itself. Given out once.
    pub fn continuation_requests(
        &self,
    ) -> Option<mpsc::UnboundedReceiver<(ProviderDriverKind, ContinuationRequest)>> {
        self.continuations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// No run will ever start for the continuation a session asked for: tells the session of
    /// that provider thread ([`ProviderSession::release_continuation`]).
    pub async fn release_continuation(
        &self,
        thread_id: &ThreadId,
        provider_thread_id: &ProviderThreadId,
    ) {
        let asking: Vec<Arc<dyn ProviderSession>> = self
            .shared
            .registry()
            .sessions
            .iter()
            .filter(|(key, entry)| {
                key.1 == *thread_id && entry.provider_thread.id == *provider_thread_id
            })
            .map(|(_, entry)| Arc::clone(&entry.session))
            .collect();
        for session in asking {
            session
                .release_continuation(provider_thread_id.clone())
                .await;
        }
    }

    /// Takes the thread off the session, which stops it, and records that.
    pub async fn detach(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
        detail: Option<String>,
    ) -> Result<(), Error> {
        let key = key(session_id, thread_id);
        let _lock = self.shared.lock(key.clone()).await;
        let Some((_, commands, _)) = self.handle(session_id, thread_id) else {
            return Ok(());
        };
        let close = Close {
            detach: true,
            ..Close::new(Reason::ManualShutdown, detail)
        };
        let (reply, released) = oneshot::channel();
        if commands.send(Command::Close(close, reply)).is_ok() {
            let _ = released.await;
        }
        self.shared.remove(&key);
        Ok(())
    }

    /// Waits until the provider snapshots queued for the thread are stored. A write that changes
    /// the thread's records comes after them.
    pub async fn barrier(&self, thread_id: &ThreadId) {
        self.shared.deps.batcher.barrier(thread_id).await;
    }

    /// Stores one update, as a session's task does.
    pub async fn ingest(&self, input: IngestInput) -> Result<Vec<StoredEvent>, Error> {
        self.shared.deps.ingest_input(input).await
    }

    /// Closes every session without ending their runs: recovery does that at the next start.
    pub async fn shutdown(&self) {
        let open: Vec<(Key, mpsc::UnboundedSender<Command>)> = self
            .shared
            .registry()
            .sessions
            .iter()
            .map(|(key, entry)| (key.clone(), entry.commands.clone()))
            .collect();
        let mut closing = Vec::new();
        for (key, commands) in open {
            let lock = self.shared.lock(key).await;
            let (reply, released) = oneshot::channel();
            let close = Close::new(Reason::ServerShutdown, None);
            if commands.send(Command::Close(close, reply)).is_ok() {
                closing.push((lock, released));
            }
        }
        for (_lock, released) in closing {
            let _ = released.await;
        }
    }
}

async fn work_within(session: &dyn ProviderSession, within: Duration) -> Option<SessionWork> {
    tokio::time::timeout(within, session.work())
        .await
        .ok()
        .flatten()
}

/// Replacing the session to recover a turn must not kill work it may still have.
pub(crate) async fn has_background_work(session: &dyn ProviderSession) -> bool {
    work_within(session, PROBE)
        .await
        .is_none_or(|work| work.background == Some(true) || work.detached == Some(true))
}

/// Takes a run back from the session's task.
async fn take(commands: &mpsc::UnboundedSender<Command>, run_id: RunId) -> Option<Box<Run>> {
    let (reply, run) = oneshot::channel();
    commands.send(Command::Take(run_id, reply)).ok()?;
    run.await.ok().flatten()
}

/// Only a path that is surely not a directory: one that cannot be looked at is left to the
/// provider.
async fn is_missing_directory(cwd: &str) -> bool {
    match tokio::fs::metadata(Path::new(cwd)).await {
        Ok(found) => !found.is_dir(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    }
}
