//! What the manager and the session tasks share: the open sessions and the way to the store.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use tokio::sync::{OwnedMutexGuard, mpsc, watch};
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    AgentSession, AgentSessionState, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionStatus, OrchestrationV2ProviderThread, ProviderDriverKind,
    ProviderInstanceId, ProviderSessionId, ThreadId,
};
use vanish_git::driver::GitDriver;

use super::machine::Machine;
use super::pump::Command;
use super::run::Deps;
use crate::Env;
use crate::model::{
    ContinuationRequest, DomainEvent, Error, IngestInput, ProviderAdapter, ProviderSession,
    SessionLogin, StoredEvent,
};
use crate::streams::Live;

/// A live session is one native thread of one session id.
pub(super) type Key = (ProviderSessionId, ThreadId);

/// The account behind a session, as it was when the session opened.
#[derive(Clone)]
pub(super) struct Account {
    pub adapter: Arc<dyn ProviderAdapter>,
    pub login: Option<Arc<dyn SessionLogin>>,
}

/// An open session, as its task and its callers see it.
pub(super) struct Entry {
    pub session: Arc<dyn ProviderSession>,
    pub account: Account,
    pub commands: mpsc::UnboundedSender<Command>,
    pub instance_id: ProviderInstanceId,
    pub driver: ProviderDriverKind,
    pub cwd: Option<String>,
    pub record: Box<OrchestrationV2ProviderSession>,
    pub provider_thread: Box<OrchestrationV2ProviderThread>,
    /// Cloned into each [`super::SessionHold`].
    pub holds: Arc<()>,
    /// Where its connections to the provider were opened from.
    pub internet_address: Option<IpAddr>,
}

#[derive(Default)]
pub(super) struct Registry {
    pub sessions: HashMap<Key, Entry>,
    /// Held while a session opens or closes.
    locks: HashMap<Key, Arc<tokio::sync::Mutex<()>>>,
    /// The threads that took up each session and were not detached, in the order they came.
    /// The session's status is reported to all of them.
    pub attached: HashMap<ProviderSessionId, Vec<ThreadId>>,
    /// The instance of each key that is being opened.
    pub opening: HashMap<Key, ProviderInstanceId>,
}

/// Lives as long as [`Registry::opening`] holds the key.
pub(super) struct Opening<'a> {
    shared: &'a Shared,
    key: Key,
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.shared.registry().opening.remove(&self.key);
    }
}

pub(super) struct Shared {
    pub env: Env,
    pub live: Arc<Live>,
    pub deps: Deps,
    pub continuations: mpsc::UnboundedSender<(ProviderDriverKind, ContinuationRequest)>,
    pub machine: OnceLock<Arc<dyn Machine>>,
    pub attachments: watch::Sender<Vec<AgentSession>>,
    registry: Mutex<Registry>,
}

/// The session's open lock. The entry goes when nobody waits for it.
pub(super) struct KeyLock {
    shared: Arc<Shared>,
    key: Key,
    guard: Option<OwnedMutexGuard<()>>,
}

impl Drop for KeyLock {
    fn drop(&mut self) {
        self.guard = None;
        let mut registry = self.shared.registry();
        if registry
            .locks
            .get(&self.key)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            registry.locks.remove(&self.key);
        }
    }
}

impl Shared {
    pub fn new(
        env: Env,
        live: Arc<Live>,
        deps: Deps,
        continuations: mpsc::UnboundedSender<(ProviderDriverKind, ContinuationRequest)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            env,
            live,
            deps,
            continuations,
            machine: OnceLock::new(),
            attachments: watch::Sender::default(),
            registry: Mutex::default(),
        })
    }

    pub fn registry(&self) -> MutexGuard<'_, Registry> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub async fn lock(self: &Arc<Self>, key: Key) -> KeyLock {
        let lock = Arc::clone(self.registry().locks.entry(key.clone()).or_default());
        let mut held = KeyLock {
            shared: Arc::clone(self),
            key,
            guard: None,
        };
        held.guard = Some(lock.lock_owned().await);
        held
    }

    /// An idle deadline must give way to a caller already opening or closing this chat.
    pub fn try_lock(self: &Arc<Self>, key: &Key) -> Option<KeyLock> {
        let guard = Arc::clone(self.registry().locks.entry(key.clone()).or_default())
            .try_lock_owned()
            .ok()?;
        Some(KeyLock {
            shared: Arc::clone(self),
            key: key.clone(),
            guard: Some(guard),
        })
    }

    pub fn attach(&self, key: &Key) {
        let mut registry = self.registry();
        if let Some(entry) = registry.sessions.get(key) {
            let attachment = AgentSession {
                thread_id: key.1.clone(),
                provider_thread_id: entry.provider_thread.id.clone(),
                provider_session_id: key.0.clone(),
                state: AgentSessionState::Retained,
            };
            self.attachments.send_modify(|current| {
                current.retain(|a| !(a.provider_session_id == key.0 && a.thread_id == key.1));
                current.push(attachment);
            });
        }
        let threads = registry.attached.entry(key.0.clone()).or_default();
        if !threads.contains(&key.1) {
            threads.push(key.1.clone());
        }
    }

    pub fn attachment(&self, key: &Key, state: Option<AgentSessionState>) {
        self.attachments.send_if_modified(|current| {
            let Some(i) = current
                .iter()
                .position(|a| a.provider_session_id == key.0 && a.thread_id == key.1)
            else {
                return false;
            };
            if let Some(state) = state {
                if current[i].state == state {
                    return false;
                }
                current[i].state = state;
            } else {
                current.swap_remove(i);
            }
            true
        });
    }

    pub fn attached(&self, session_id: &ProviderSessionId) -> Vec<ThreadId> {
        let registry = self.registry();
        registry
            .attached
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    /// Which threads hear that the session ended, now that the key's process is gone: none while
    /// another thread still runs it.
    pub fn released(&self, key: &Key, detached: bool) -> Vec<ThreadId> {
        let (session_id, thread_id) = key;
        let mut registry = self.registry();
        let live = registry.sessions.keys().any(|(id, _)| id == session_id);
        if detached && let Some(threads) = registry.attached.get_mut(session_id) {
            threads.retain(|attached| attached != thread_id);
        }
        if live {
            return Vec::new();
        }
        let threads = registry.attached.remove(session_id).unwrap_or_default();
        // The status needs a thread to be stored through, also when all have been detached.
        if threads.is_empty() && detached {
            vec![thread_id.clone()]
        } else {
            threads
        }
    }

    pub fn opening(&self, key: Key, instance_id: ProviderInstanceId) -> Opening<'_> {
        self.registry().opening.insert(key.clone(), instance_id);
        Opening { shared: self, key }
    }

    /// Every key with a session, or with one that is opening or closing now.
    pub fn keys(&self) -> HashSet<Key> {
        let registry = self.registry();
        let open = registry.sessions.keys();
        open.chain(registry.locks.keys()).cloned().collect()
    }

    pub fn remove(&self, key: &Key) -> Option<Entry> {
        self.registry().sessions.remove(key)
    }

    pub fn is_live(&self, session_id: &ProviderSessionId) -> bool {
        self.registry()
            .sessions
            .keys()
            .any(|(id, _)| id == session_id)
    }

    pub fn held(&self, key: &Key) -> bool {
        self.registry()
            .sessions
            .get(key)
            .is_some_and(|entry| Arc::strong_count(&entry.holds) > 1)
    }

    /// Whether the provider reported that it stopped the session.
    pub fn stopped(&self, key: &Key) -> bool {
        self.registry().sessions.get(key).is_some_and(|entry| {
            entry.record.status == OrchestrationV2ProviderSessionStatus::Stopped
        })
    }

    pub fn record(&self, key: &Key, record: &OrchestrationV2ProviderSession) {
        if let Some(entry) = self.registry().sessions.get_mut(key) {
            *entry.record = record.clone();
        }
    }

    pub fn provider_thread(&self, key: &Key, thread: &OrchestrationV2ProviderThread) {
        if let Some(entry) = self.registry().sessions.get_mut(key)
            && entry.provider_thread.id == thread.id
        {
            *entry.provider_thread = thread.clone();
        }
    }
}

impl Deps {
    pub async fn ingest_input(&self, input: IngestInput) -> Result<Vec<StoredEvent>, Error> {
        let ingest = self.ingest.clone();
        let input = Arc::new(input);
        let (writer, update) = (ingest.clone(), Arc::clone(&input));
        let mut stored = self
            .store
            .transact(move |tx| writer.apply(tx, &update))
            .await?;
        // Git renames a branch before it scans the committed threads, so a thread just created
        // in a worktree can hold the old name.
        if let Some((thread_id, worktree, branch)) = created_in_worktree(&stored) {
            match current_branch(&self.git, worktree).await {
                Some(current) if current != branch => {
                    let written = self
                        .store
                        .transact(move |tx| ingest.branch_renamed(tx, &input, &thread_id, current))
                        .await?;
                    stored.extend(written);
                }
                _ => {}
            }
        }
        Ok(stored)
    }
}

async fn current_branch(git: &OnceLock<GitDriver>, worktree: PathBuf) -> Option<String> {
    let git = git.get()?;
    let branch = git
        .current_branch("sessions.childBranch", &worktree, &CancellationToken::new())
        .await;
    match branch {
        Ok(branch) => branch,
        Err(error) => {
            tracing::warn!(%error, "native thread worktree branch recheck failed");
            None
        }
    }
}

/// A thread that was just created on a branch of its own checkout.
fn created_in_worktree(stored: &[StoredEvent]) -> Option<(ThreadId, PathBuf, String)> {
    stored.iter().find_map(|stored| match &stored.event {
        DomainEvent::ThreadCreated(event) => {
            let thread = &event.payload;
            Some((
                thread.id.clone(),
                PathBuf::from(thread.worktree_path.as_ref()?),
                thread.branch.clone()?,
            ))
        }
        _ => None,
    })
}
