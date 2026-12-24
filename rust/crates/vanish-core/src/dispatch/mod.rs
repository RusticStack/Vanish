//! A command's way through the core: receipt check, per-thread lock, facts,
//! [`crate::decide`], commit, follow-ups (`dispatchWithReceipt`,
//! `ThreadCommandExecutor.ts`, `ThreadManagementService.ts`, `ThreadLaunchService.ts`).
//! Package C.

mod command;
mod context;
pub mod launch;
mod limits;
mod locks;
mod outside;
mod project;
mod queue;
mod restore;

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use vanish_contracts::{RunId, ThreadId};
use vanish_setup::WorktreeSetups;
use vanish_workspace::taskfolders::TaskFolders;

pub use context::decide_context;
use locks::KeyedLocks;

use crate::Env;
use crate::decide::policy::{LiveRuntimePolicy, PolicyHost};
use crate::model::{
    BoxFuture, Command, DispatchOptions, DispatchResult, Error, Facts, ResolveRuntimePolicy,
};
use crate::sessions::Sessions;

/// Where effects and reactions send their commands.
pub trait CommandSink: Send + Sync {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>>;
}

/// The reaction that wakes a parent with its finished tasks. It holds the dispatcher, so the
/// dispatcher only borrows it back.
pub trait Completions: Send + Sync {
    fn offer<'a>(&'a self, parent_thread_id: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>>;
}

/// Why the queue of a thread is asked to start its next run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartQueued {
    pub latest_run_ended: bool,
    pub user_started: bool,
    pub queued_run_id: Option<RunId>,
}

/// A queued message that waits for a rewind of its thread.
#[derive(Debug, Clone)]
struct Rewind {
    run_id: RunId,
    /// A person picked this message, so it goes before the lanes.
    selected: bool,
    /// Tells a later wait for the same thread apart.
    token: u64,
}

#[derive(Default)]
struct State {
    threads: KeyedLocks,
    /// Messages to one thread keep their order while the first reads its lineage.
    intake: KeyedLocks,
    /// Threads that share one native provider thread are imported one at a time.
    imports: KeyedLocks,
    /// Held around anything that decides which threads' files are still needed.
    deletion: Arc<tokio::sync::Mutex<()>>,
    /// Project commands read every project.
    projects: tokio::sync::Mutex<()>,
    rewinds: Mutex<HashMap<ThreadId, Rewind>>,
    rewind_tokens: AtomicU64,
    completions: OnceLock<Weak<dyn Completions>>,
    host: OnceLock<Arc<dyn PolicyHost>>,
    /// The workspaces being set up, once launches exist.
    setups: OnceLock<WorktreeSetups>,
    task_folders: OnceLock<Arc<TaskFolders>>,
}

/// Clones share their locks.
#[derive(Clone)]
pub struct Dispatcher {
    env: Env,
    sessions: Arc<Sessions>,
    state: Arc<State>,
}

impl Dispatcher {
    #[must_use]
    pub fn new(env: Env, sessions: Arc<Sessions>) -> Self {
        Self {
            env,
            sessions,
            state: Arc::default(),
        }
    }

    /// The reactions, once they exist. A second call changes nothing.
    pub fn use_completions(&self, completions: Weak<dyn Completions>) {
        let _ = self.state.completions.set(completions);
    }

    /// Set by [`launch::Launches::new`].
    fn use_workspaces(&self, setups: WorktreeSetups, task_folders: Arc<TaskFolders>) {
        let _ = self.state.setups.set(setups);
        let _ = self.state.task_folders.set(task_folders);
    }

    /// Something still prepares or removes the thread's worktree.
    fn workspace_is_held(&self, thread_id: &ThreadId) -> bool {
        self.state
            .setups
            .get()
            .is_some_and(|setups| setups.workspace_is_held(thread_id))
    }

    /// What the runtime policy asks the server about instances and workspaces.
    pub fn use_policy_host(&self, host: Arc<dyn PolicyHost>) {
        let _ = self.state.host.set(host);
    }

    fn runtime_policy(&self) -> Arc<dyn ResolveRuntimePolicy> {
        let policy = LiveRuntimePolicy::new(Arc::clone(&self.env.settings));
        Arc::new(match self.state.host.get() {
            Some(host) => policy.with_host(Arc::clone(host)),
            None => policy,
        })
    }

    /// What every decision starts from.
    async fn facts(&self) -> Facts {
        let (providers, sessions) = self.sessions.facts().await;
        Facts {
            settings: self.env.settings.settings(),
            providers,
            sessions,
            missing_directories: Default::default(),
            held_for_limit_reset: Default::default(),
            runtime_policy: self.runtime_policy(),
        }
    }

    /// Until it is dropped only one command changes the thread. What its session reported before is
    /// stored first, so that the command decides on it.
    async fn lock_thread(&self, thread_id: &ThreadId) -> locks::KeyedGuard {
        let guard = self.state.threads.lock(thread_id.as_str()).await;
        self.sessions.barrier(thread_id).await;
        guard
    }

    fn rewinds(&self) -> MutexGuard<'_, HashMap<ThreadId, Rewind>> {
        self.state
            .rewinds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl CommandSink for Dispatcher {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>> {
        Box::pin(self.dispatch_with(command, DispatchOptions::default()))
    }
}
