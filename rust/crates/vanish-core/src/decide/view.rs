//! What a decision reads: a thread's records, loaded on first use and kept for this one command.
//! The methods that return a whole list load the whole thread; the narrow ones read only the rows
//! their rule needs, so a long chat costs a command no more than a short one.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::rc::Rc;

use serde::de::DeserializeOwned;
use vanish_contracts::{
    MessageId, NodeId, OrchestrationV2AppThread, OrchestrationV2Checkpoint,
    OrchestrationV2CheckpointScope, OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RunStatus,
    OrchestrationV2RuntimeRequest, OrchestrationV2Subagent, OrchestrationV2TurnItem, ProjectId,
    ProviderInstanceId, RunId, ThreadId, TurnItemId,
};
use vanish_db::rusqlite::{Connection, Params};

use super::queue;
use crate::model::{Effect, EffectStatus, Error, ProjectRecord};
use crate::store::reads;

fn decode<T: DeserializeOwned>(table: &'static str, body: &str) -> Result<T, Error> {
    serde_json::from_str(body).map_err(|error| Error::StoredRecord {
        table,
        cause: error.to_string(),
    })
}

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
        Ok(reads::run(self.conn, run_id)?.filter(|run| run.thread_id == *thread_id))
    }

    /// The runs as commands see them: the latest started run still reads `waiting` until its
    /// turn-end capture commits, so steers and queued turns line up behind it.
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

    pub fn turn_item(
        &self,
        item_id: &TurnItemId,
    ) -> Result<Option<OrchestrationV2TurnItem>, Error> {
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

    /// The runs a dispatch reads: those queued or working, the newest, the last that ran and
    /// those named. By ordinal, with the capture hold of [`Self::command_runs`].
    pub fn run_window(
        &self,
        thread_id: &ThreadId,
        keep: &[&RunId],
    ) -> Result<Vec<OrchestrationV2Run>, Error> {
        // Ids are strings, so the list is always writable.
        let keep = serde_json::to_string(&keep.iter().map(|id| id.as_str()).collect::<Vec<_>>())
            .unwrap_or_else(|_| "[]".to_owned());
        let mut runs: Vec<OrchestrationV2Run> = self.bodies(
            "runs",
            "SELECT body FROM runs WHERE thread_id = ?1 AND id IN (
               SELECT id FROM runs WHERE thread_id = ?1
                 AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
               UNION SELECT id FROM (
                 SELECT id FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 1)
               UNION SELECT id FROM (
                 SELECT id FROM runs WHERE thread_id = ?1 AND status <> 'queued'
                   AND NOT (status = 'cancelled' AND json_extract(body, '$.startedAt') IS NULL)
                 ORDER BY completed_at IS NULL DESC, completed_at DESC, ordinal DESC LIMIT 1)
               UNION SELECT value FROM json_each(?2)
             ) ORDER BY ordinal",
            [thread_id.as_str(), keep.as_str()],
        )?;
        if let Some(latest) = queue::latest_started_run(&runs)
            && self.awaits_checkpoint_capture(latest)?
        {
            let id = latest.id.clone();
            for run in runs.iter_mut().filter(|run| run.id == id) {
                run.status = OrchestrationV2RunStatus::Waiting;
                run.completed_at = None;
            }
        }
        Ok(runs)
    }

    /// The run with the highest ordinal, queued ones too.
    pub fn newest_run(&self, thread_id: &ThreadId) -> Result<Option<OrchestrationV2Run>, Error> {
        Ok(self
            .bodies(
                "runs",
                "SELECT body FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 1",
                [thread_id.as_str()],
            )?
            .pop())
    }

    /// The thread's records of one kind that belong to a run.
    pub fn run_records<T: DeserializeOwned>(
        &self,
        thread_id: &ThreadId,
        kind: &str,
        run_id: &RunId,
    ) -> Result<Vec<T>, Error> {
        self.bodies(
            "records",
            "SELECT body FROM records WHERE run_id = ?1 AND kind = ?2 AND thread_id = ?3",
            [run_id.as_str(), kind, thread_id.as_str()],
        )
    }

    /// The thread's records of one kind that are not settled (the `records_open` index).
    pub fn open_records<T: DeserializeOwned>(
        &self,
        thread_id: &ThreadId,
        kind: &str,
    ) -> Result<Vec<T>, Error> {
        self.bodies(
            "records",
            "SELECT body FROM records WHERE thread_id = ?1 AND kind = ?2
               AND status IN ('pending', 'starting', 'running', 'waiting', 'active')",
            [thread_id.as_str(), kind],
        )
    }

    /// One record of a kind.
    pub fn record<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>, Error> {
        Ok(self
            .bodies(
                "records",
                "SELECT body FROM records WHERE id = ?1 AND kind = ?2",
                [id, kind],
            )?
            .pop())
    }

    pub fn subagent(&self, task_id: &NodeId) -> Result<Option<OrchestrationV2Subagent>, Error> {
        Ok(self
            .bodies(
                "subagents",
                "SELECT body FROM subagents WHERE id = ?1",
                [task_id.as_str()],
            )?
            .pop())
    }

    /// The tasks a run started.
    pub fn run_subagents(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<Vec<OrchestrationV2Subagent>, Error> {
        self.bodies(
            "subagents",
            "SELECT body FROM subagents WHERE thread_id = ?1 AND run_id = ?2",
            [thread_id.as_str(), run_id.as_str()],
        )
    }

    /// Whether Stop reached the run: it keeps reading as running until its provider stops.
    pub fn stop_reached(&self, thread_id: &ThreadId, run_id: &RunId) -> Result<bool, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT 1 FROM items WHERE run_id = ?2 AND thread_id = ?1
               AND type = 'run_interrupt_request' AND status <> 'cancelled' LIMIT 1",
        )?;
        Ok(statement.exists([thread_id.as_str(), run_id.as_str()])?)
    }

    /// The items of one type one run made.
    pub fn run_items_of_type(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        item_type: &str,
    ) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
        self.bodies(
            "items",
            "SELECT body FROM items WHERE run_id = ?1 AND thread_id = ?2 AND type = ?3
             ORDER BY ordinal",
            [run_id.as_str(), thread_id.as_str(), item_type],
        )
    }

    /// The runs the context boundary and a provider thread's history turn on: those with a fresh
    /// context and those at `ordinals`, with the prompts of each.
    pub fn context_lineage(
        &self,
        thread_id: &ThreadId,
        ordinals: &[u64],
    ) -> Result<(Vec<OrchestrationV2Run>, Vec<OrchestrationV2TurnItem>), Error> {
        let ordinals = serde_json::to_string(ordinals).unwrap_or_else(|_| "[]".to_owned());
        let runs: Vec<OrchestrationV2Run> = self.bodies(
            "runs",
            "SELECT body FROM runs WHERE thread_id = ?1
               AND (json_extract(body, '$.freshContext') = 1
                    OR ordinal IN (SELECT value FROM json_each(?2)))
             ORDER BY ordinal",
            [thread_id.as_str(), ordinals.as_str()],
        )?;
        // Without a fresh run there is no boundary and no scheduled fresh session to tell apart.
        let prompts = if runs.iter().any(|run| run.fresh_context == Some(true)) {
            self.context_prompts(&runs)?
        } else {
            Vec::new()
        };
        Ok((runs, prompts))
    }

    /// Also match by prompt id for a run whose first prompt is stored without a run.
    pub(crate) fn context_prompts<'r>(
        &self,
        runs: impl IntoIterator<Item = &'r OrchestrationV2Run>,
    ) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
        let wanted: Vec<_> = runs
            .into_iter()
            .map(|run| (&run.thread_id, &run.id, &run.user_message_id))
            .collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let wanted = serde_json::to_string(&wanted).map_err(|error| Error::StoredRecord {
            table: "context prompts",
            cause: error.to_string(),
        })?;
        // The run index avoids scanning a run's tools. The message index also finds
        // imported prompts whose item id does not derive from their message id.
        self.bodies(
            "items",
            "SELECT body FROM items WHERE row IN (
                SELECT i.row FROM json_each(?1) wanted CROSS JOIN items AS i
                  ON i.run_id = json_extract(wanted.value, '$[1]')
                 AND +i.thread_id = json_extract(wanted.value, '$[0]') AND i.type = 'user_message'
                UNION ALL
                SELECT i.row FROM json_each(?1) wanted CROSS JOIN items AS i
                  ON i.thread_id = json_extract(wanted.value, '$[0]')
                 AND json_extract(i.body, '$.messageId') = json_extract(wanted.value, '$[2]')
                 AND i.type IN ('user_message', 'assistant_message')
            ) AND type = 'user_message' ORDER BY ordinal, id",
            [wanted],
        )
    }

    /// A run whose worktree preparation failed or was stopped before the run could start.
    pub fn has_unprepared_worktree_run(&self, thread_id: &ThreadId) -> Result<bool, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT 1 FROM runs WHERE thread_id = ?1 AND status IN ('failed', 'interrupted')
               AND json_extract(body, '$.startedAt') IS NULL
               AND json_extract(body, '$.workspacePreparation.type') = 'worktree' LIMIT 1",
        )?;
        Ok(statement.exists([thread_id.as_str()])?)
    }

    /// The run that started last.
    pub fn last_started_run(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<OrchestrationV2Run>, Error> {
        Ok(self
            .bodies(
                "runs",
                "SELECT body FROM runs WHERE thread_id = ?1
                   AND json_extract(body, '$.startedAt') IS NOT NULL
                 ORDER BY json_extract(body, '$.startedAt') DESC, ordinal DESC LIMIT 1",
                [thread_id.as_str()],
            )?
            .pop())
    }

    /// The runs that are neither queued nor rewound, the one that ran last first.
    pub fn each_run_from_latest(
        &self,
        thread_id: &ThreadId,
        mut visit: impl FnMut(&OrchestrationV2Run) -> Result<ControlFlow<()>, Error>,
    ) -> Result<(), Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT body FROM runs WHERE thread_id = ?1
               AND status NOT IN ('queued', 'rolled_back')
             ORDER BY completed_at IS NULL DESC, completed_at DESC, ordinal DESC",
        )?;
        let mut rows = statement.query([thread_id.as_str()])?;
        while let Some(row) = rows.next()? {
            let run = decode("runs", row.get_ref(0)?.as_str().unwrap_or_default())?;
            if visit(&run)?.is_break() {
                break;
            }
        }
        Ok(())
    }

    pub fn has_message(&self, thread_id: &ThreadId) -> Result<bool, Error> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT 1 FROM messages WHERE thread_id = ?1 LIMIT 1")?;
        Ok(statement.exists([thread_id.as_str()])?)
    }

    /// The thread's messages newest first, until `visit` has seen enough.
    pub fn each_message_from_latest(
        &self,
        thread_id: &ThreadId,
        mut visit: impl FnMut(&OrchestrationV2ConversationMessage) -> ControlFlow<()>,
    ) -> Result<(), Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT body FROM messages WHERE thread_id = ?1 ORDER BY created_at DESC",
        )?;
        let mut rows = statement.query([thread_id.as_str()])?;
        while let Some(row) = rows.next()? {
            let message = decode("messages", row.get_ref(0)?.as_str().unwrap_or_default())?;
            if visit(&message).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// The newest run that is not a queued one dropped before it could start.
    pub fn latest_counted_run(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<OrchestrationV2Run>, Error> {
        Ok(self
            .bodies(
                "runs",
                "SELECT body FROM runs WHERE thread_id = ?1
                   AND NOT (status = 'cancelled' AND json_extract(body, '$.startedAt') IS NULL)
                 ORDER BY ordinal DESC LIMIT 1",
                [thread_id.as_str()],
            )?
            .pop())
    }

    /// Whether a task this thread runs as a child of its own is `child`.
    pub fn has_app_owned_child(
        &self,
        thread_id: &ThreadId,
        child: &ThreadId,
    ) -> Result<bool, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT 1 FROM subagents WHERE thread_id = ?1
               AND json_extract(body, '$.childThreadId') = ?2
               AND json_extract(body, '$.origin') = 'app_owned' LIMIT 1",
        )?;
        Ok(statement.exists([thread_id.as_str(), child.as_str()])?)
    }

    /// The messages that open delegated completions are being delivered with.
    pub fn open_delivery_messages(&self, thread_id: &ThreadId) -> Result<Vec<MessageId>, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT json_extract(body, '$.delegatedCompletion.delivery.messageId') FROM runs
             WHERE thread_id = ?1
               AND json_extract(body, '$.delegatedCompletion.disposition') = 'open'
               AND json_extract(body, '$.delegatedCompletion.delivery.messageId') IS NOT NULL",
        )?;
        let mut rows = statement.query([thread_id.as_str()])?;
        let mut messages = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            messages.push(
                MessageId::new(id.as_str()).map_err(|error| Error::StoredRecord {
                    table: "runs",
                    cause: error.to_string(),
                })?,
            );
        }
        Ok(messages)
    }

    /// The turn items that have not settled.
    pub fn open_turn_items(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
        reads::open_turn_items(self.conn, thread_id)
    }

    /// The latest run of `instance` that left the queue and was not dropped before it started.
    pub fn latest_executed_run_of(
        &self,
        thread_id: &ThreadId,
        instance: &ProviderInstanceId,
    ) -> Result<Option<OrchestrationV2Run>, Error> {
        Ok(self
            .bodies(
                "runs",
                "SELECT body FROM runs WHERE thread_id = ?1 AND status <> 'queued'
                   AND NOT (status = 'cancelled' AND json_extract(body, '$.startedAt') IS NULL)
                   AND json_extract(body, '$.providerInstanceId') = ?2
                 ORDER BY completed_at IS NULL DESC, completed_at DESC, ordinal DESC LIMIT 1",
                [thread_id.as_str(), instance.as_str()],
            )?
            .pop())
    }

    /// Whether a run that left the queue after `ordinal` has a prompt in the transcript.
    pub fn has_prompted_run_after(
        &self,
        thread_id: &ThreadId,
        ordinal: u64,
    ) -> Result<bool, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT 1 FROM runs AS run WHERE run.thread_id = ?1 AND run.ordinal > ?2
               AND run.status <> 'queued' AND EXISTS (SELECT 1 FROM items AS item
                 WHERE item.run_id = run.id AND item.thread_id = ?1
                   AND item.type IN ('user_message', 'notification'))
             LIMIT 1",
        )?;
        Ok(statement.exists(vanish_db::rusqlite::params![
            thread_id.as_str(),
            ordinal.cast_signed()
        ])?)
    }

    /// The thread's messages that a monitor sent.
    pub fn monitor_messages(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Vec<OrchestrationV2ConversationMessage>, Error> {
        self.bodies(
            "messages",
            "SELECT body FROM messages WHERE thread_id = ?1
               AND json_extract(body, '$.notification.source.kind') = 'monitor'
             ORDER BY created_at",
            [thread_id.as_str()],
        )
    }

    /// The thread's queued and unfinished runs (the `runs_live` index).
    pub fn live_runs(&self, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2Run>, Error> {
        self.bodies(
            "runs",
            "SELECT body FROM runs WHERE thread_id = ?1
               AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
             ORDER BY ordinal",
            [thread_id.as_str()],
        )
    }

    /// The newest run that left the queue.
    pub fn latest_unqueued_run(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<OrchestrationV2Run>, Error> {
        Ok(self
            .bodies(
                "runs",
                "SELECT body FROM runs WHERE thread_id = ?1 AND status <> 'queued'
                 ORDER BY ordinal DESC LIMIT 1",
                [thread_id.as_str()],
            )?
            .pop())
    }

    /// The runs that still owe a delegated completion (the `runs_owing` index).
    pub fn owing_runs(&self, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2Run>, Error> {
        self.bodies(
            "runs",
            "SELECT body FROM runs WHERE thread_id = ?1 AND owes = 1 ORDER BY ordinal",
            [thread_id.as_str()],
        )
    }

    /// The thread's tasks that are pending, running or waiting (the `subagents_open` index).
    pub fn active_subagents(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Vec<OrchestrationV2Subagent>, Error> {
        self.bodies(
            "subagents",
            "SELECT body FROM subagents WHERE thread_id = ?1
               AND status IN ('pending', 'running', 'waiting') ORDER BY rowid",
            [thread_id.as_str()],
        )
    }

    /// Whether the thread delegated a task that has a thread of its own, here or remote.
    pub fn has_delegated_child(&self, thread_id: &ThreadId) -> Result<bool, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT 1 FROM subagents WHERE thread_id = ?1
               AND (child_thread_id IS NOT NULL OR remote = 1)
               AND json_extract(body, '$.origin') = 'app_owned' LIMIT 1",
        )?;
        Ok(statement.exists([thread_id.as_str()])?)
    }

    /// The runs a restart still has to continue from (`effect:restart-continuation:{run}`).
    pub fn pending_restart_continuations(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Vec<String>, Error> {
        let mut statement = self.conn.prepare_cached(
            "SELECT substr(id, 29) FROM outbox WHERE thread_id = ?1
               AND status IN ('pending', 'running') AND id LIKE 'effect:restart-continuation:%'",
        )?;
        let ids = statement
            .query_map([thread_id.as_str()], |row| row.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }

    /// The turn with the highest ordinal of a provider thread.
    pub fn latest_provider_turn(
        &self,
        thread_id: &ThreadId,
        provider_thread_id: &vanish_contracts::ProviderThreadId,
    ) -> Result<Option<OrchestrationV2ProviderTurn>, Error> {
        Ok(self
            .bodies(
                "records",
                "SELECT body FROM records WHERE owner_id = ?1 AND kind = 'provider_turn'
                   AND thread_id = ?2 ORDER BY json_extract(body, '$.ordinal') DESC LIMIT 1",
                [provider_thread_id.as_str(), thread_id.as_str()],
            )?
            .pop())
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
            records.push(decode(table, &body)?);
        }
        Ok(records)
    }
}
