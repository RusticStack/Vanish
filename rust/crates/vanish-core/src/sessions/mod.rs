//! Open provider sessions and what comes out of them (`ProviderSessionManager.ts`,
//! `RunExecutionService.ts`, `ProviderEventIngestor.ts`, `ProviderCommitBatch.ts`), and the
//! bridges to the provider crates. Package F.
// Signatures from package 0. Package F implements them and removes this line.
#![allow(unused_variables, dead_code)]

pub mod bridge;
pub mod claude;
pub mod codex;
pub mod instructions;

use std::collections::BTreeMap;
use std::sync::Arc;

use vanish_contracts::{
    OrchestrationV2ContextHandoff, OrchestrationV2ProviderSession, OrchestrationV2ProviderThread,
    ProviderInstanceId, ProviderSessionId, ProviderThreadId, ThreadId,
};

// The bridges use these crates.
use vanish_acp as _;
use vanish_claude as _;
use vanish_codex as _;

use crate::Env;
use crate::model::{
    Error, IngestInput, OpenSession, ProviderAdapter, ProviderError, ProviderFacts,
    ProviderSession, SessionFacts, StoredEvent, TurnInput,
};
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
        })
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
        todo!("package F")
    }

    pub async fn shutdown(&self) {
        todo!("package F")
    }
}
