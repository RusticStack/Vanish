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
mod trim;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use tokio_util::sync::CancellationToken;
use vanish_contracts::{ProviderInstanceId, ProviderSessionId, ProviderThreadId, ThreadId};
use vanish_git::driver::GitDriver;

// The bridges use these crates.
use vanish_acp as _;
use vanish_claude as _;
use vanish_codex as _;

use self::ingest::Ingest;
use crate::Env;
use crate::model::{
    DomainEvent, Error, IngestInput, OpenSession, ProviderAdapter, ProviderFacts, ProviderSession,
    SessionFacts, StoredEvent, TurnInput,
};
use crate::streams::Live;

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

    /// The open session of `request`, opening it first when there is none.
    pub async fn open(
        &self,
        instance_id: &ProviderInstanceId,
        request: OpenSession,
    ) -> Result<Arc<dyn ProviderSession>, Error> {
        todo!("package F")
    }

    pub async fn get(&self, session_id: &ProviderSessionId) -> Option<Arc<dyn ProviderSession>> {
        todo!("package F")
    }

    /// Starts a turn on an open session and ingests its updates until it ends.
    pub async fn start_turn(
        &self,
        session_id: &ProviderSessionId,
        turn: TurnInput,
    ) -> Result<(), Error> {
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

    /// Closes the session and records it as stopped.
    pub async fn detach(
        &self,
        session_id: &ProviderSessionId,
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
