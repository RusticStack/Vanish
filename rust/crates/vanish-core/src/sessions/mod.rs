//! Open provider sessions and what comes out of them (`ProviderSessionManager.ts`,
//! `RunExecutionService.ts`, `ProviderEventIngestor.ts`, `ProviderCommitBatch.ts`), and the
//! bridges to the provider crates. Package F.
// Signatures from package 0. Package F implements them and removes this line.
#![allow(unused_variables, dead_code)]

pub mod attachments;
pub mod bridge;
pub mod claude;
pub mod codex;
pub mod instructions;
pub mod attachments;
pub mod bridge;
pub mod claude;
pub mod codex;
pub mod instructions;
pub mod mcp;
pub mod notification;
pub mod presentation;

use std::collections::BTreeMap;
use std::sync::Arc;

use vanish_contracts::{ProviderInstanceId, ProviderSessionId, ProviderThreadId, ThreadId};

// The bridges use these crates.
use vanish_acp as _;
use vanish_claude as _;
use vanish_codex as _;

use crate::Env;
use crate::model::{
    Error, IngestInput, OpenSession, ProviderAdapter, ProviderFacts, ProviderSession, SessionFacts,
    StoredEvent, TurnInput,
};
use crate::streams::Live;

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
        todo!("package F")
    }

    pub async fn shutdown(&self) {
        todo!("package F")
    }
}
