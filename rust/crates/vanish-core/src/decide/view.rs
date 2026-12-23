//! What a decision reads: a thread's records, loaded on first use and kept for this one
//! command. Other reads take [`View::conn`] and [`crate::store::reads`]. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2Checkpoint, OrchestrationV2CheckpointScope,
    OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RuntimeRequest,
    OrchestrationV2Subagent, OrchestrationV2TurnItem, ProjectId, ThreadId,
};
use vanish_db::rusqlite::Connection;

use crate::model::{Error, ProjectRecord};

/// Records of one kind, by thread.
type Cache<T> = RefCell<BTreeMap<ThreadId, Rc<[T]>>>;

pub struct View<'c> {
    conn: &'c Connection,
    threads: RefCell<BTreeMap<ThreadId, Option<Rc<OrchestrationV2AppThread>>>>,
    runs: Cache<OrchestrationV2Run>,
    run_attempts: Cache<OrchestrationV2RunAttempt>,
    nodes: Cache<OrchestrationV2ExecutionNode>,
    subagents: Cache<OrchestrationV2Subagent>,
    provider_sessions: Cache<OrchestrationV2ProviderSession>,
    provider_threads: Cache<OrchestrationV2ProviderThread>,
    provider_turns: Cache<OrchestrationV2ProviderTurn>,
    runtime_requests: Cache<OrchestrationV2RuntimeRequest>,
    messages: Cache<OrchestrationV2ConversationMessage>,
    plans: Cache<OrchestrationV2PlanArtifact>,
    turn_items: Cache<OrchestrationV2TurnItem>,
    checkpoint_scopes: Cache<OrchestrationV2CheckpointScope>,
    checkpoints: Cache<OrchestrationV2Checkpoint>,
    context_handoffs: Cache<OrchestrationV2ContextHandoff>,
    context_transfers: Cache<OrchestrationV2ContextTransfer>,
}

impl<'c> View<'c> {
    #[must_use]
    pub fn new(conn: &'c Connection) -> Self {
        Self {
            conn,
            threads: RefCell::default(),
            runs: RefCell::default(),
            run_attempts: RefCell::default(),
            nodes: RefCell::default(),
            subagents: RefCell::default(),
            provider_sessions: RefCell::default(),
            provider_threads: RefCell::default(),
            provider_turns: RefCell::default(),
            runtime_requests: RefCell::default(),
            messages: RefCell::default(),
            plans: RefCell::default(),
            turn_items: RefCell::default(),
            checkpoint_scopes: RefCell::default(),
            checkpoints: RefCell::default(),
            context_handoffs: RefCell::default(),
            context_transfers: RefCell::default(),
        }
    }

    #[must_use]
    pub fn conn(&self) -> &'c Connection {
        self.conn
    }

    pub fn thread(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<Rc<OrchestrationV2AppThread>>, Error> {
        todo!("package C")
    }

    pub fn project(&self, project_id: &ProjectId) -> Result<Option<ProjectRecord>, Error> {
        todo!("package C")
    }

    pub fn runs(&self, thread_id: &ThreadId) -> Result<Rc<[OrchestrationV2Run]>, Error> {
        todo!("package C")
    }

    pub fn run_attempts(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2RunAttempt]>, Error> {
        todo!("package C")
    }

    pub fn nodes(&self, thread_id: &ThreadId) -> Result<Rc<[OrchestrationV2ExecutionNode]>, Error> {
        todo!("package C")
    }

    pub fn subagents(&self, thread_id: &ThreadId) -> Result<Rc<[OrchestrationV2Subagent]>, Error> {
        todo!("package C")
    }

    pub fn provider_sessions(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2ProviderSession]>, Error> {
        todo!("package C")
    }

    pub fn provider_threads(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2ProviderThread]>, Error> {
        todo!("package C")
    }

    pub fn provider_turns(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2ProviderTurn]>, Error> {
        todo!("package C")
    }

    pub fn runtime_requests(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2RuntimeRequest]>, Error> {
        todo!("package C")
    }

    pub fn messages(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2ConversationMessage]>, Error> {
        todo!("package C")
    }

    pub fn plans(&self, thread_id: &ThreadId) -> Result<Rc<[OrchestrationV2PlanArtifact]>, Error> {
        todo!("package C")
    }

    pub fn turn_items(&self, thread_id: &ThreadId) -> Result<Rc<[OrchestrationV2TurnItem]>, Error> {
        todo!("package C")
    }

    pub fn checkpoint_scopes(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2CheckpointScope]>, Error> {
        todo!("package C")
    }

    pub fn checkpoints(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2Checkpoint]>, Error> {
        todo!("package C")
    }

    pub fn context_handoffs(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2ContextHandoff]>, Error> {
        todo!("package C")
    }

    pub fn context_transfers(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Rc<[OrchestrationV2ContextTransfer]>, Error> {
        todo!("package C")
    }
}
