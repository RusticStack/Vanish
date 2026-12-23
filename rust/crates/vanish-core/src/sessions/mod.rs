//! Open provider sessions and what comes out of them (`ProviderSessionManager.ts`,
//! `RunExecutionService.ts`, `ProviderEventIngestor.ts`, `ProviderCommitBatch.ts`), and the
//! bridges to the provider crates. Package F.
// Signatures from package 0. Package F implements them and removes this line.
#![allow(unused_variables, dead_code)]

pub mod bridge;
pub mod claude;
pub mod codex;
pub mod instructions;
mod batch;
mod ingest;
mod run;
mod trim;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    OrchestrationV2ContextHandoff, OrchestrationV2ProviderSession, OrchestrationV2ProviderThread,
    ProviderDriverKind, ProviderInstanceId, ProviderSessionId, ProviderThreadId, ThreadId,
};
use vanish_git::driver::GitDriver;

// The bridges use these crates.
use vanish_acp as _;
use vanish_claude as _;
use vanish_codex as _;

use self::ingest::Ingest;
use crate::Env;
use crate::model::{
    ContinuationRequest, DomainEvent, Error, IngestInput, OpenSession, ProviderAdapter,
    ProviderError, ProviderFacts, ProviderSession, SessionFacts, StoredEvent, TurnInput,
};
#[cfg(doc)]
use crate::model::ProviderErrorKind;
use crate::streams::Live;

/// What [`Sessions::open`] gives back.
#[derive(Clone)]
pub struct OpenedSession {
    pub session: Arc<dyn ProviderSession>,
    pub provider_thread: Box<OrchestrationV2ProviderThread>,
    pub provider_session: Box<OrchestrationV2ProviderSession>,
}

/// See [`Sessions::hold`].
pub struct SessionHold {}

pub struct Sessions {
    env: Env,
    live: Arc<Live>,
    adapters: BTreeMap<ProviderInstanceId, Arc<dyn ProviderAdapter>>,
    git: OnceLock<GitDriver>,
}

impl Sessions {
    #[must_use]
    pub fn new(env: Env, live: Arc<Live>, adapters: Vec<Arc<dyn ProviderAdapter>>) -> Arc<Self> {
        let adapters = adapters
            .into_iter()
            .map(|adapter| (adapter.instance_id().clone(), adapter))
            .collect();
        Arc::new(Self {
            env,
            live,
            adapters,
            git: OnceLock::new(),
        })
    }

    /// Lets ingestion see that git renamed a branch while a child thread was being created.
    pub fn use_git(&self, git: GitDriver) {
        let _ = self.git.set(git);
    }

    #[must_use]
    pub fn adapter(&self, instance_id: &ProviderInstanceId) -> Option<Arc<dyn ProviderAdapter>> {
        self.adapters.get(instance_id).cloned()
    }

    /// The provider part of [`crate::model::Facts`], as it is now.
    pub async fn facts(
        &self,
    ) -> (
        BTreeMap<ProviderInstanceId, ProviderFacts>,
        BTreeMap<ProviderSessionId, SessionFacts>,
    ) {
        todo!("package F")
    }

    /// The thread's session, opening or resuming it first when there is none that matches
    /// `request`. A failed resume is the adapter's [`Error::Provider`] and leaves nothing open.
    /// `fork_native_session` of the request is set here.
    pub async fn open(
        &self,
        instance_id: &ProviderInstanceId,
        request: OpenSession,
    ) -> Result<OpenedSession, Error> {
        todo!("package F")
    }

    /// The open session of the thread; asking counts as activity.
    pub async fn get(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
    ) -> Option<Arc<dyn ProviderSession>> {
        todo!("package F")
    }

    pub fn is_live(&self, session_id: &ProviderSessionId) -> bool {
        todo!("package F")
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
        turn: TurnInput,
        inline_handoffs: Vec<OrchestrationV2ContextHandoff>,
    ) -> Result<(), Error> {
        todo!("package F")
    }

    /// Ends the run of a turn that could not be started.
    pub async fn fail_turn(
        &self,
        session_id: &ProviderSessionId,
        turn: &TurnInput,
        error: &ProviderError,
    ) -> Result<(), Error> {
        todo!("package F")
    }

    /// Keeps the thread's session from closing while the guard lives.
    pub async fn hold(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
    ) -> Option<SessionHold> {
        todo!("package F")
    }

    /// The requests of sessions whose agent went on by itself. Given out once.
    pub fn continuation_requests(
        &self,
    ) -> Option<mpsc::UnboundedReceiver<(ProviderDriverKind, ContinuationRequest)>> {
        todo!("package F")
    }

    /// No run will ever start for the continuation a session asked for: tells the session of
    /// that provider thread ([`ProviderSession::release_continuation`]).
    pub async fn release_continuation(
        &self,
        thread_id: &ThreadId,
        provider_thread_id: &ProviderThreadId,
    ) {
        todo!("package F")
    }

    /// Takes the thread off the session, which stops it, and records that.
    pub async fn detach(
        &self,
        session_id: &ProviderSessionId,
        thread_id: &ThreadId,
        detail: Option<String>,
    ) -> Result<(), Error> {
        todo!("package F")
    }

    /// Stores one update (`ingestNormalized`).
    pub async fn ingest(&self, input: IngestInput) -> Result<Vec<StoredEvent>, Error> {
        let ingest = self.ingestor();
        let input = Arc::new(input);
        let (writer, update) = (ingest.clone(), Arc::clone(&input));
        let mut stored = self
            .env
            .store
            .transact(move |tx| writer.apply(tx, &update))
            .await?;
        if let Some((thread_id, worktree, branch)) = created_in_worktree(&stored) {
            match self.current_branch(worktree).await {
                Some(current) if current != branch => {
                    let written = self
                        .env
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

    fn ingestor(&self) -> Ingest {
        Ingest {
            clock: Arc::clone(&self.env.clock),
            ids: Arc::clone(&self.env.ids),
        }
    }

    async fn current_branch(&self, worktree: PathBuf) -> Option<String> {
        let git = self.git.get()?;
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

    /// Closes every session without ending their runs: recovery does that at the next start.
    pub async fn shutdown(&self) {
        todo!("package F")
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
