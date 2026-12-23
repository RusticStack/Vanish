//! What a decision reads: a thread's records, loaded on first use and kept for this one
//! command. The methods that return a whole list load the whole thread; the narrow ones read
//! only the rows their rule needs, so a long chat costs a command no more than a short one.
//! Package C.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde::de::DeserializeOwned;
use vanish_contracts::{
    MessageId, OrchestrationV2AppThread, OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2ExecutionNode, OrchestrationV2Subagent, OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn, OrchestrationV2RuntimeRequest, OrchestrationV2ConversationMessage, OrchestrationV2PlanArtifact, OrchestrationV2CheckpointScope, OrchestrationV2Checkpoint, OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2RunStatus, OrchestrationV2TurnItem, ProjectId, RunId, ThreadId, TurnItemId,
};
use vanish_db::rusqlite::{Connection, Params};

use super::queue;
use crate::model::{Effect, EffectStatus, Error, ProjectRecord};
use crate::store::reads;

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

macro_rules! cached {
    ($($(#[$doc:meta])* $name:ident: $type:ty,)*) => {
        $(
            $(#[$doc])*
            pub fn $name(&self, thread_id: &ThreadId) -> Result<Rc<[$type]>, Error> {
                if let Some(records) = self.$name.borrow().get(thread_id) {
                    return Ok(Rc::clone(records));
                }
                let records: Rc<[$type]> = reads::$name(self.conn, thread_id)?.into();
                self.$name.borrow_mut().insert(thread_id.clone(), Rc::clone(&records));
                Ok(records)
            }
        )*
    };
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
        if let Some(thread) = self.threads.borrow().get(thread_id) {
            return Ok(thread.clone());
        }
        let thread = reads::thread(self.conn, thread_id)?.map(Rc::new);
        self.threads
            .borrow_mut()
            .insert(thread_id.clone(), thread.clone());
        Ok(thread)
    }

    pub fn project(&self, project_id: &ProjectId) -> Result<Option<ProjectRecord>, Error> {
        reads::project(self.conn, project_id)
    }

    cached! {
        /// By ordinal.
        runs: OrchestrationV2Run,
        run_attempts: OrchestrationV2RunAttempt,
        nodes: OrchestrationV2ExecutionNode,
        subagents: OrchestrationV2Subagent,
        /// Those bound to the thread.
        provider_sessions: OrchestrationV2ProviderSession,
        provider_threads: OrchestrationV2ProviderThread,
        provider_turns: OrchestrationV2ProviderTurn,
        runtime_requests: OrchestrationV2RuntimeRequest,
        /// By creation time, then id.
        messages: OrchestrationV2ConversationMessage,
        plans: OrchestrationV2PlanArtifact,
        /// By position.
        turn_items: OrchestrationV2TurnItem,
        checkpoint_scopes: OrchestrationV2CheckpointScope,
        checkpoints: OrchestrationV2Checkpoint,
        context_handoffs: OrchestrationV2ContextHandoff,
        context_transfers: OrchestrationV2ContextTransfer,
    }

    pub fn run(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<Option<OrchestrationV2Run>, Error> {
        Ok(self
            .runs(thread_id)?
            .iter()
            .find(|run| run.id == *run_id)
            .cloned())
    }

    /// The runs as commands see them: the latest started run still reads `waiting` until its
    /// turn-end capture commits, so steers and queued turns line up behind it
    /// (`holdRunAwaitingCapture`).
    pub fn command_runs(&self, thread_id: &ThreadId) -> Result<Rc<[OrchestrationV2Run]>, Error> {
        let runs = self.runs(thread_id)?;
        let Some(latest) = queue::latest_started_run(&runs) else {
            return Ok(runs);
        };
        if !self.awaits_checkpoint_capture(latest)? {
            return Ok(runs);
        }
        let id = latest.id.clone();
        Ok(runs
            .iter()
            .map(|run| {
                let mut run = run.clone();
                if run.id == id {
                    run.status = OrchestrationV2RunStatus::Waiting;
                    run.completed_at = None;
                }
                run
            })
            .collect())
    }

    /// A run completes before its turn-end checkpoint capture.
    pub fn awaits_checkpoint_capture(&self, run: &OrchestrationV2Run) -> Result<bool, Error> {
        if run.status != OrchestrationV2RunStatus::Completed || run.checkpoint_id.is_some() {
            return Ok(false);
        }
        let capture = self.effect(&format!("effect:checkpoint.capture:{}", run.id))?;
        Ok(capture.is_some_and(|effect| {
            matches!(effect.status, EffectStatus::Pending | EffectStatus::Running)
        }))
    }

    pub fn effect(&self, effect_id: &str) -> Result<Option<Effect>, Error> {
        reads::effect(self.conn, effect_id)
    }

    pub fn message(
        &self,
        message_id: &MessageId,
    ) -> Result<Option<OrchestrationV2ConversationMessage>, Error> {
        reads::message(self.conn, message_id)
    }

    pub fn turn_item(&self, item_id: &TurnItemId) -> Result<Option<OrchestrationV2TurnItem>, Error> {
        reads::turn_item(self.conn, item_id)
    }

    /// The position after the thread's last turn item.
    pub fn next_turn_item_ordinal(&self, thread_id: &ThreadId) -> Result<u64, Error> {
        let next: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(ordinal), 0) + 1 FROM items WHERE thread_id = ?1",
            [thread_id.as_str()],
            |row| row.get(0),
        )?;
        Ok(u64::try_from(next).unwrap_or(1))
    }

    /// The turn items of one run, by position.
    pub fn run_turn_items(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
        self.bodies(
            "items",
            "SELECT body FROM items WHERE thread_id = ?1 AND run_id = ?2 ORDER BY ordinal",
            [thread_id.as_str(), run_id.as_str()],
        )
    }

    /// The turn items of one type, by position.
    pub fn turn_items_of_type(
        &self,
        thread_id: &ThreadId,
        item_type: &str,
    ) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
        self.bodies(
            "items",
            "SELECT body FROM items WHERE thread_id = ?1 AND type = ?2 ORDER BY ordinal",
            [thread_id.as_str(), item_type],
        )
    }

    /// Records from the JSON `body` column of a query.
    pub fn bodies<T: DeserializeOwned>(
        &self,
        table: &'static str,
        sql: &str,
        params: impl Params,
    ) -> Result<Vec<T>, Error> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut rows = statement.query(params)?;
        let mut records = Vec::new();
        while let Some(row) = rows.next()? {
            let body: String = row.get(0)?;
            records.push(
                serde_json::from_str(&body).map_err(|error| Error::StoredRecord {
                    table,
                    cause: error.to_string(),
                })?,
            );
        }
        Ok(records)
    }
}
