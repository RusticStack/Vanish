//! What a turn start reads, and what follows from it (`ProviderTurnStartService.ts`). Every
//! function here is synchronous and reads at most the rows it names.

use std::collections::{HashMap, HashSet};

use serde_json::json;
use vanish_contracts::{
    ChatAttachment, MessageId, ModelSelection, OrchestrationV2AppThread,
    OrchestrationV2CheckpointScope, OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2TurnItem, RunAttemptId, RunId,
    ThreadId, TurnItemId,
};
use vanish_db::rusqlite::Connection;

use crate::decide::handoff::history::{attachment_token_allowance, historical_message};
use crate::decide::handoff::reads::{HistoryItem, ReadMode, history_items};
use crate::decide::items::TurnItemExt as _;
use crate::decide::thread_state::{context_boundary_ordinal, is_scheduled_fresh_run};
use crate::decide::view::View;
use crate::ids;
use crate::model::{Error, ProjectRecord};
use crate::store::reads;

use super::delivery::{
    estimate_text_tokens, is_slash_command, native_thread_id, omitted_ids, wire,
};

/// Everything a start needs from the database.
pub(super) struct Loaded {
    pub thread: OrchestrationV2AppThread,
    pub run: OrchestrationV2Run,
    pub root: OrchestrationV2ExecutionNode,
    pub attempt: OrchestrationV2RunAttempt,
    pub provider_thread: OrchestrationV2ProviderThread,
    pub message: OrchestrationV2ConversationMessage,
    pub scope: OrchestrationV2CheckpointScope,
    pub runs: Vec<OrchestrationV2Run>,
    pub attempts: Vec<OrchestrationV2RunAttempt>,
    pub turns: Vec<OrchestrationV2ProviderTurn>,
    pub provider_threads: Vec<OrchestrationV2ProviderThread>,
    pub handoffs: Vec<OrchestrationV2ContextHandoff>,
    pub transfers: Vec<OrchestrationV2ContextTransfer>,
    /// The rows of this run.
    pub run_items: Vec<OrchestrationV2TurnItem>,
    /// The prompts of the fresh-context runs, which tell scheduled ones apart.
    pub fresh_prompts: Vec<OrchestrationV2TurnItem>,
    /// The request of every run that has one; empty when no part of this start looks at them.
    pub messages: HashMap<MessageId, OrchestrationV2ConversationMessage>,
    pub session: Option<OrchestrationV2ProviderSession>,
    pub project: Option<ProjectRecord>,
}

pub(super) enum Load {
    /// The thread is gone or the run no longer waits for a start.
    Skip,
    /// Records a start needs are absent: no retry repairs it.
    MissingState,
    NoRun,
    Ready(Box<Loaded>),
}

pub(super) fn load(conn: &Connection, thread_id: &ThreadId, run_id: &RunId) -> Result<Load, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Err(Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        });
    };
    let runs = reads::runs(conn, thread_id)?;
    let Some(run) = runs.iter().find(|run| &run.id == run_id).cloned() else {
        return Ok(Load::NoRun);
    };
    if thread.deleted_at.is_some() || wire(&run.status) != "starting" {
        return Ok(Load::Skip);
    }
    let attempts = reads::run_attempts(conn, thread_id)?;
    let root = match &run.root_node_id {
        Some(node_id) => reads::node(conn, node_id)?,
        None => None,
    };
    let attempt = attempts
        .iter()
        .find(|attempt| Some(&attempt.id) == run.active_attempt_id.as_ref())
        .cloned();
    let provider_threads = reads::provider_threads(conn, thread_id)?;
    let provider_thread = match &run.provider_thread_id {
        Some(id) => reads::provider_thread(conn, id)?,
        None => None,
    };
    let message = reads::message(conn, &run.user_message_id)?;
    let scope = match root
        .as_ref()
        .and_then(|root| root.checkpoint_scope_id.as_ref())
    {
        Some(scope_id) => reads::checkpoint_scopes(conn, thread_id)?
            .into_iter()
            .find(|scope| &scope.id == scope_id),
        None => None,
    };
    let (Some(root), Some(attempt), Some(provider_thread), Some(message), Some(scope)) =
        (root, attempt, provider_thread, message, scope)
    else {
        return Ok(Load::MissingState);
    };
    if provider_thread.provider_session_id.is_none() {
        return Ok(Load::MissingState);
    }
    let view = View::new(conn);
    let run_items = view.run_turn_items(thread_id, run_id)?;
    let mut fresh_prompts = Vec::new();
    for fresh in runs
        .iter()
        .filter(|other| other.fresh_context == Some(true) && other.id != run.id)
    {
        fresh_prompts.extend(
            view.run_turn_items(thread_id, &fresh.id)?
                .into_iter()
                .filter(|item| item.item_type() == "user_message"),
        );
    }
    fresh_prompts.extend(
        run_items
            .iter()
            .filter(|item| item.item_type() == "user_message")
            .cloned(),
    );
    let handoffs = reads::context_handoffs(conn, thread_id)?;
    // Only handoffs, a resend and a slash command look at the requests of other runs, and reading
    // them all would make every start of a long chat pay for its whole length.
    let mut messages = HashMap::new();
    if !handoffs.is_empty()
        || run.manual_continuation_of_run_id.is_some()
        || message.text.trim_start().starts_with('/')
    {
        for source in &runs {
            if let Some(message) = reads::message(conn, &source.user_message_id)? {
                messages.insert(message.id.clone(), message);
            }
        }
    }
    let session = reads::provider_sessions(conn, thread_id)?
        .into_iter()
        .find(|session| Some(&session.id) == provider_thread.provider_session_id.as_ref());
    let project = reads::project(conn, &thread.project_id)?;
    Ok(Load::Ready(Box::new(Loaded {
        turns: reads::provider_turns(conn, thread_id)?,
        handoffs,
        transfers: reads::context_transfers(conn, thread_id)?,
        thread,
        run,
        root,
        attempt,
        provider_thread,
        message,
        scope,
        runs,
        attempts,
        provider_threads,
        run_items,
        fresh_prompts,
        messages,
        session,
        project,
    })))
}

/// Whether a run's request was a command to the provider, not a prompt.
pub(super) fn is_slash_request(message: &OrchestrationV2ConversationMessage) -> bool {
    wire(&message.role) == "user" && is_slash_command(&message.text)
}

pub(super) fn delivered(turn: &OrchestrationV2ProviderTurn) -> bool {
    turn.prompt_dropped.is_none()
}

/// The handoffs a start deals with, and which of them are the side chat's context.
pub(super) struct Handoffs {
    /// Pending for this run, delivered with its history.
    pub pending: Vec<OrchestrationV2ContextHandoff>,
    /// A handoff of the rewound history that this run takes over.
    pub rewound: Option<OrchestrationV2ContextHandoff>,
    pub side_chat: Option<OrchestrationV2ContextHandoff>,
    pub active_side_chat: Vec<OrchestrationV2ContextHandoff>,
    fork_transfers: HashSet<String>,
    boundary: u64,
}

impl Loaded {
    pub(super) fn run_by_id(&self, run_id: &RunId) -> Option<&OrchestrationV2Run> {
        self.runs.iter().find(|run| &run.id == run_id)
    }

    fn message_of(&self, run: &OrchestrationV2Run) -> Option<&OrchestrationV2ConversationMessage> {
        self.messages.get(&run.user_message_id)
    }

    pub(super) fn is_slash_run(&self, run: &OrchestrationV2Run) -> bool {
        self.message_of(run).is_some_and(is_slash_request)
    }

    pub(super) fn delivered_attempts(&self) -> HashSet<&RunAttemptId> {
        self.turns
            .iter()
            .filter(|turn| delivered(turn))
            .filter_map(|turn| turn.run_attempt_id.as_ref())
            .collect()
    }

    pub(super) fn delivered_runs(&self) -> HashSet<&RunId> {
        let attempts = self.delivered_attempts();
        self.attempts
            .iter()
            .filter(|attempt| attempts.contains(&attempt.id))
            .map(|attempt| &attempt.run_id)
            .collect()
    }

    pub(super) fn boundary(&self) -> u64 {
        context_boundary_ordinal(&self.runs, &self.fresh_prompts)
    }

    fn kept_accepted_after(&self, ordinal: u64) -> Vec<&OrchestrationV2Run> {
        let delivered = self.delivered_runs();
        self.runs
            .iter()
            .filter(|source| {
                source.provider_thread_id == self.run.provider_thread_id
                    && source.ordinal > ordinal
                    && source.ordinal < self.run.ordinal
                    && wire(&source.status) != "rolled_back"
                    && (wire(&source.status) == "completed" || delivered.contains(&source.id))
            })
            .collect()
    }

    /// The handoff that was for the run a rewind discarded at the start of this provider thread.
    fn handoff_at_rewind_boundary(&self) -> Option<&OrchestrationV2ContextHandoff> {
        let thread = &self.provider_thread;
        let first = thread.first_run_ordinal?;
        if self.run.fresh_context == Some(true)
            || first <= self.boundary().max(1)
            || self.handoffs.is_empty()
        {
            return None;
        }
        let predecessor = self.runs.iter().find(|run| run.ordinal == first - 1)?;
        let source = predecessor.provider_thread_id.as_ref()?;
        if wire(&predecessor.status) != "failed"
            || predecessor.checkpoint_id.is_some()
            || *source == thread.id
        {
            return None;
        }
        self.handoffs.iter().find(|handoff| {
            handoff.to_provider_thread_id == thread.id
                && handoff.from_provider_thread_ids.contains(source)
                && handoff.covered_run_ordinals.to == predecessor.ordinal
                && wire(&handoff.strategy) == "full_thread_summary"
                && wire(&handoff.status) == "ready"
        })
    }

    pub(super) fn handoffs(&self) -> Handoffs {
        let boundary = self.boundary();
        let subagent_results: HashSet<_> = self
            .transfers
            .iter()
            .filter(|transfer| wire(&transfer.r#type) == "subagent_result")
            .map(|transfer| transfer.id.as_str().to_owned())
            .collect();
        let fork_transfers: HashSet<String> = self
            .transfers
            .iter()
            .filter(|transfer| {
                wire(&transfer.r#type) == "fork" && transfer.target_thread_id == self.thread.id
            })
            .map(|transfer| transfer.id.as_str().to_owned())
            .collect();
        let first = self.handoff_at_rewind_boundary().filter(|handoff| {
            handoff
                .delivery
                .as_ref()
                .is_none_or(|delivery| wire(&delivery.status) == "pending")
                && self.runs.iter().any(|source| {
                    source.id == handoff.target_run_id && wire(&source.status) == "rolled_back"
                })
        });
        let kept = first.map(|handoff| self.kept_accepted_after(handoff.covered_run_ordinals.to));
        let rewound = first.filter(|_| kept.as_ref().is_some_and(Vec::is_empty));
        // Slash commands defer inline delivery, so the rewound handoff stays pending until a
        // prompt consumes it.
        let deferred = first.filter(|handoff| {
            handoff.delivery.is_none()
                && kept
                    .as_ref()
                    .is_some_and(|kept| kept.iter().all(|source| self.is_slash_run(source)))
        });
        let mut handoffs = Handoffs {
            pending: Vec::new(),
            rewound: rewound.cloned(),
            side_chat: None,
            active_side_chat: Vec::new(),
            fork_transfers,
            boundary,
        };
        let side_chat = self.thread.lineage.side_chat == Some(true);
        let is_side_chat = |handoff: &OrchestrationV2ContextHandoff| {
            side_chat
                && wire(&handoff.strategy) == "manual_context"
                && handoff.transfer_id.as_ref().is_some_and(Option::is_some)
        };
        let is_pending = |handoff: &OrchestrationV2ContextHandoff, any_thread: bool| {
            if wire(&handoff.status) != "ready" {
                return false;
            }
            let is = |other: Option<&OrchestrationV2ContextHandoff>| {
                other.is_some_and(|other| other.id == handoff.id)
            };
            if handoff.target_run_id == self.run.id
                || is(rewound)
                || is(deferred)
                || handoffs.is_fork_history_of_rewound_run(self, handoff)
            {
                return true;
            }
            (any_thread
                || Some(&handoff.to_provider_thread_id) == self.run.provider_thread_id.as_ref())
                && self.runs.iter().any(|source| {
                    if source.id != handoff.target_run_id {
                        return false;
                    }
                    let status = wire(&source.status);
                    // A settled delivery retires history of this thread: the session that took
                    // it holds it, and a fresh session starts from a full summary of the thread.
                    // That summary lacks another thread's history.
                    let settled = handoff
                        .delivery
                        .as_ref()
                        .is_some_and(|delivery| wire(&delivery.status) != "pending")
                        && !handoff.from_provider_thread_ids.is_empty()
                        && handoff
                            .from_provider_thread_ids
                            .iter()
                            .all(|id| self.provider_threads.iter().any(|thread| &thread.id == id));
                    (matches!(status.as_str(), "failed" | "interrupted" | "cancelled") && !settled)
                        || (status == "completed"
                            && handoff.delivery.is_none()
                            && self.is_slash_run(source))
                })
        };
        let subagent_result = |handoff: &OrchestrationV2ContextHandoff| {
            handoff
                .transfer_id
                .as_ref()
                .and_then(Option::as_ref)
                .is_some_and(|id| subagent_results.contains(id.as_str()))
        };
        let pending: Vec<_> = self
            .handoffs
            .iter()
            .filter(|handoff| {
                !is_side_chat(handoff) && !subagent_result(handoff) && is_pending(handoff, false)
            })
            .cloned()
            .collect();
        let active: Vec<_> = self
            .handoffs
            .iter()
            .filter(|handoff| is_side_chat(handoff) && wire(&handoff.status) == "ready")
            .cloned()
            .collect();
        let carried = (self.run.fresh_context != Some(true))
            .then(|| {
                active
                    .iter()
                    .find(|handoff| handoff.delivery.is_none() && is_pending(handoff, true))
                    .cloned()
            })
            .flatten();
        handoffs.pending = pending;
        handoffs.active_side_chat = active;
        handoffs.side_chat = carried;
        handoffs
    }

    /// The fork or merge-back of this thread that waits for its native session.
    pub(super) fn native_fork(&self) -> Option<&OrchestrationV2ContextTransfer> {
        self.transfers.iter().find(|transfer| {
            wire(&transfer.r#type) == "fork"
                && transfer.target_thread_id == self.thread.id
                && transfer.target_run_id.as_ref() == Some(&self.run.id)
                && wire(&transfer.status) == "pending"
                && transfer.resolution.is_none()
        })
    }

    pub(super) fn is_scheduled_fresh(&self) -> bool {
        is_scheduled_fresh_run(&self.run, &self.run_items)
    }

    /// Turns that runs ended without stopping: their session cannot be reused before they stop.
    pub(super) fn abandoned_turns(
        &self,
    ) -> Vec<(&OrchestrationV2ProviderTurn, &OrchestrationV2Run)> {
        let mut abandoned: HashMap<&RunAttemptId, &OrchestrationV2Run> = HashMap::new();
        for previous in &self.runs {
            if previous.ordinal >= self.run.ordinal
                || previous.provider_thread_id.as_ref() != Some(&self.provider_thread.id)
                || !matches!(
                    wire(&previous.status).as_str(),
                    "failed" | "interrupted" | "cancelled" | "rolled_back"
                )
            {
                continue;
            }
            if let Some(active) = &previous.active_attempt_id {
                abandoned.insert(active, previous);
            }
            for attempt in self
                .attempts
                .iter()
                .filter(|attempt| attempt.run_id == previous.id)
            {
                abandoned.insert(&attempt.id, previous);
            }
        }
        self.turns
            .iter()
            .filter(|turn| {
                turn.provider_thread_id == self.provider_thread.id
                    && wire(&turn.status) == "running"
            })
            .filter_map(|turn| {
                let run = abandoned.get(turn.run_attempt_id.as_ref()?)?;
                Some((turn, *run))
            })
            .collect()
    }

    /// The ordinal of the next provider turn. A turn sent before a Stop can be stored after a
    /// later attempt starts, so each started attempt after the newest stored one keeps its own.
    pub(super) fn next_turn_ordinal(&self) -> u64 {
        let thread = &self.provider_thread.id;
        let turns: Vec<_> = self
            .turns
            .iter()
            .filter(|turn| &turn.provider_thread_id == thread)
            .collect();
        let stored: HashSet<_> = turns
            .iter()
            .filter_map(|turn| turn.run_attempt_id.as_ref())
            .collect();
        let ordinals: HashMap<&RunId, u64> =
            self.runs.iter().map(|run| (&run.id, run.ordinal)).collect();
        let ordinal_of = |id: &RunId| ordinals.get(id).copied().unwrap_or(0);
        let mut started: Vec<_> = self
            .attempts
            .iter()
            .filter(|attempt| {
                &attempt.provider_thread_id == thread
                    && attempt.id != self.attempt.id
                    && attempt.started_at.is_some()
            })
            .collect();
        started.sort_by_key(|attempt| (ordinal_of(&attempt.run_id), attempt.attempt_ordinal));
        let unstored = started
            .iter()
            .rev()
            .take_while(|attempt| !stored.contains(&attempt.id))
            .count() as u64;
        turns.iter().map(|turn| turn.ordinal).max().unwrap_or(0) + 1 + unstored
    }

    /// The run whose unsent request a manual continuation sends again
    /// (`unsentManualContinuationSource`).
    pub(super) fn unsent_source(&self) -> Option<&OrchestrationV2Run> {
        let accepted = self.delivered_attempts();
        let mut source_id = self.run.manual_continuation_of_run_id.as_ref();
        let mut visited = HashSet::new();
        while let Some(id) = source_id {
            if !visited.insert(id) {
                return None;
            }
            let source = self.run_by_id(id)?;
            let latest = |matches: &dyn Fn(&OrchestrationV2RunAttempt) -> bool| {
                self.attempts
                    .iter()
                    .filter(|attempt| attempt.run_id == source.id && matches(attempt))
                    .map(|attempt| attempt.attempt_ordinal)
                    .max()
                    .unwrap_or(0)
            };
            let accepted = latest(&|attempt| accepted.contains(&attempt.id));
            // An accepted attempt delivered everything before it; only a later steering
            // restart's message is unsent.
            if latest(&|attempt| wire(&attempt.reason) == "steering_restart") > accepted {
                return Some(source);
            }
            if accepted > 0 {
                return None;
            }
            if source.manual_continuation_of_run_id.is_none() {
                return Some(source);
            }
            source_id = source.manual_continuation_of_run_id.as_ref();
        }
        None
    }

    /// Whether the native session holds none of the turns the thread kept: the newest accepted
    /// one was rewound, or ran under another native id.
    pub(super) fn native_session_misses_kept_turns(&self) -> bool {
        let Some(native) = native_thread_id(&self.provider_thread) else {
            return false;
        };
        let attempts = self.delivered_attempts();
        let accepted: Vec<_> = self
            .attempts
            .iter()
            .filter(|attempt| attempts.contains(&attempt.id))
            .collect();
        let ordinal_of = |id: &RunId| self.run_by_id(id).map_or(0, |run| run.ordinal);
        let Some(newest) = accepted
            .iter()
            .filter(|attempt| attempt.provider_thread_id == self.provider_thread.id)
            .max_by_key(|attempt| (ordinal_of(&attempt.run_id), attempt.attempt_ordinal))
        else {
            return false;
        };
        // Inherited fork history is kept even when every local run was rolled back.
        let keeps_history = self.thread.forked_from.as_ref().is_some_and(|from| {
            serde_json::to_value(from).is_ok_and(|from| from["type"] == json!("run"))
        }) || accepted.iter().any(|attempt| {
            self.run_by_id(&attempt.run_id).is_some_and(|source| {
                source.ordinal < self.run.ordinal && wire(&source.status) != "rolled_back"
            })
        });
        let rewound = self
            .run_by_id(&newest.run_id)
            .is_some_and(|run| wire(&run.status) == "rolled_back")
            || newest
                .native_thread_id
                .as_ref()
                .is_some_and(|id| *id != native);
        keeps_history && rewound && !self.holds_history(&native)
    }

    /// A handoff already reached the native session.
    fn holds_history(&self, native: &str) -> bool {
        self.handoffs.iter().any(|handoff| {
            handoff.to_provider_thread_id == self.provider_thread.id
                && handoff.delivery.as_ref().is_some_and(|delivery| {
                    delivery.native_thread_id == native && wire(&delivery.status) != "pending"
                })
        })
    }

    /// Whether anything was ever sent to the native session.
    pub(super) fn native_session_unprompted(&self) -> bool {
        let native = native_thread_id(&self.provider_thread);
        !self
            .attempts
            .iter()
            .any(|attempt| attempt.native_thread_id == native)
            && !self.handoffs.iter().any(|handoff| {
                handoff
                    .delivery
                    .as_ref()
                    .is_some_and(|delivery| Some(&delivery.native_thread_id) == native.as_ref())
            })
    }

    /// An injection into the native session whose outcome is unknown.
    pub(super) fn uncertain_delivery(&self) -> bool {
        let native = native_thread_id(&self.provider_thread);
        self.handoffs.iter().any(|handoff| {
            handoff.to_provider_thread_id == self.provider_thread.id
                && handoff.delivery.as_ref().is_some_and(|delivery| {
                    Some(&delivery.native_thread_id) == native.as_ref()
                        && wire(&delivery.status) == "pending"
                })
        })
    }

    /// The run before this one that the provider got and did not finish, when a codex session
    /// may still hold input that rejects every turn.
    pub(super) fn unfinished_delivered_run(&self) -> Option<&OrchestrationV2Run> {
        let accepted = self.delivered_attempts();
        let previous = self.runs.iter().rfind(|source| {
            source.provider_thread_id.as_ref() == Some(&self.provider_thread.id)
                && source.ordinal < self.run.ordinal
                && source
                    .active_attempt_id
                    .as_ref()
                    .is_some_and(|id| accepted.contains(id))
        })?;
        if !matches!(
            wire(&previous.status).as_str(),
            "failed" | "interrupted" | "cancelled"
        ) {
            return None;
        }
        let attempt = self
            .attempts
            .iter()
            .find(|attempt| Some(&attempt.id) == previous.active_attempt_id.as_ref())?;
        let native = native_thread_id(&self.provider_thread);
        if let Some(sent_to) = &attempt.native_thread_id {
            return (Some(sent_to) == native.as_ref()).then_some(previous);
        }
        let summarized = self.handoffs.iter().any(|handoff| {
            handoff.to_provider_thread_id == self.provider_thread.id
                && wire(&handoff.strategy) == "full_thread_summary"
                && handoff
                    .delivery
                    .as_ref()
                    .is_some_and(|delivery| Some(&delivery.native_thread_id) == native.as_ref())
                && handoff.covered_run_ordinals.to >= previous.ordinal
        });
        (!summarized).then_some(previous)
    }
}

impl Handoffs {
    /// Rewinding a fork to its start can swap in an empty native session, losing the turn that
    /// carried the source thread's history.
    pub(super) fn is_fork_history_of_rewound_run(
        &self,
        loaded: &Loaded,
        handoff: &OrchestrationV2ContextHandoff,
    ) -> bool {
        loaded.run.fresh_context != Some(true)
            && handoff
                .transfer_id
                .as_ref()
                .and_then(Option::as_ref)
                .is_some_and(|id| self.fork_transfers.contains(id.as_str()))
            && loaded.runs.iter().any(|source| {
                source.id == handoff.target_run_id
                    && wire(&source.status) == "rolled_back"
                    && source.ordinal >= self.boundary
            })
    }

    /// The side chat context a session still needs.
    pub(super) fn side_chat_for(
        &self,
        loaded: &Loaded,
        pending: &[OrchestrationV2ContextHandoff],
        target: &OrchestrationV2ProviderThread,
    ) -> Option<OrchestrationV2ContextHandoff> {
        if loaded.run.fresh_context == Some(true) {
            return None;
        }
        if self.side_chat.is_some() {
            return self.side_chat.clone();
        }
        if self.boundary > 0 {
            return None;
        }
        let full = pending
            .iter()
            .any(|handoff| wire(&handoff.strategy) == "full_thread_summary");
        let native = native_thread_id(target);
        // Native ids are only unique within one provider thread.
        let delivered_to_target = |handoff: &OrchestrationV2ContextHandoff| {
            handoff.to_provider_thread_id == target.id
                && handoff
                    .delivery
                    .as_ref()
                    .is_some_and(|delivery| Some(&delivery.native_thread_id) == native.as_ref())
        };
        self.active_side_chat
            .iter()
            .find(|handoff| {
                (full || self.is_fork_history_of_rewound_run(loaded, handoff))
                    && !delivered_to_target(handoff)
            })
            .cloned()
    }
}

/// What the native session already has, seen from one loaded provider thread.
pub(super) struct Native {
    pub same_thread: bool,
    pub delivered_items: HashSet<TurnItemId>,
    pub covered_items: HashSet<TurnItemId>,
    /// Runs covered up to an ordinal by rows a handoff never read.
    pub covered_runs: Vec<(RunId, f64)>,
    pub accepted_attempts: Vec<OrchestrationV2RunAttempt>,
    pub missed_runs: Vec<OrchestrationV2Run>,
}

impl Native {
    pub(super) fn covers(&self, id: &TurnItemId, run_id: Option<&RunId>, ordinal: u64) -> bool {
        self.covered_items.contains(id)
            || self
                .covered_runs
                .iter()
                .any(|(run, through)| Some(run) == run_id && (ordinal as f64) <= *through)
    }

    pub(super) fn of(loaded: &Loaded, target: &OrchestrationV2ProviderThread) -> Self {
        let native = native_thread_id(target);
        let settled: Vec<_> = loaded
            .handoffs
            .iter()
            .filter(|handoff| {
                handoff.to_provider_thread_id == loaded.provider_thread.id
                    && handoff.delivery.as_ref().is_some_and(|delivery| {
                        Some(&delivery.native_thread_id) == native.as_ref()
                            && wire(&delivery.status) != "pending"
                    })
            })
            .collect();
        let delivered_items: HashSet<TurnItemId> = settled
            .iter()
            .filter_map(|handoff| handoff.delivery.as_ref())
            .flat_map(|delivery| delivery.item_ids.iter().cloned())
            .collect();
        let mut covered_items = delivered_items.clone();
        covered_items.extend(settled.iter().flat_map(|handoff| omitted_ids(handoff)));
        let covered_runs = settled
            .iter()
            .filter_map(|handoff| handoff.history.as_ref())
            .filter_map(|history| history.omitted_runs.as_ref())
            .flatten()
            .map(|run| (run.run_id.clone(), run.through_ordinal))
            .collect();
        let accepted = loaded.delivered_attempts();
        let dropped: HashSet<&RunAttemptId> = loaded
            .turns
            .iter()
            .filter(|turn| !delivered(turn))
            .filter_map(|turn| turn.run_attempt_id.as_ref())
            .collect();
        let accepted_attempts = loaded
            .attempts
            .iter()
            .filter(|attempt| {
                attempt.provider_thread_id == loaded.provider_thread.id
                    && accepted.contains(&attempt.id)
            })
            .cloned()
            .collect();
        let missed_runs = loaded
            .runs
            .iter()
            .filter(|source| {
                let status = wire(&source.status);
                let attempt = source.active_attempt_id.as_ref();
                source.ordinal < loaded.run.ordinal
                    && source.provider_thread_id.as_ref() == Some(&loaded.provider_thread.id)
                    && (status == "failed"
                        || status == "interrupted"
                        || (status == "cancelled"
                            && attempt.is_some_and(|id| dropped.contains(id))))
                    && !attempt.is_some_and(|id| accepted.contains(id))
            })
            .cloned()
            .collect();
        Self {
            same_thread: native == native_thread_id(&loaded.provider_thread),
            delivered_items,
            covered_items,
            covered_runs,
            accepted_attempts,
            missed_runs,
        }
    }
}

/// The history of the runs a resumed session never got, without what it holds already.
pub(super) fn missed_history(
    conn: &Connection,
    thread_id: &ThreadId,
    native: &Native,
) -> Result<Vec<HistoryItem>, Error> {
    if native.missed_runs.is_empty() {
        return Ok(Vec::new());
    }
    let run_ids: Vec<Option<RunId>> = native
        .missed_runs
        .iter()
        .map(|run| Some(run.id.clone()))
        .collect();
    Ok(
        history_items(conn, thread_id, Some(&run_ids), ReadMode::Switch)?
            .into_iter()
            .filter(|item| match item {
                HistoryItem::Skipped { .. } => false,
                HistoryItem::Unread {
                    id,
                    run_id,
                    ordinal,
                } => !native.covers(id, run_id.as_ref(), *ordinal),
                HistoryItem::Item(item) => {
                    !native.covers(item.item_id(), item.item_run_id(), item.item_ordinal())
                        && historical_message(item).is_some()
                }
            })
            .collect(),
    )
}

/// The files of the user requests among some rows.
pub(super) fn request_attachments<'a>(
    items: impl Iterator<Item = &'a OrchestrationV2TurnItem>,
    mut wanted: impl FnMut(&RunId) -> bool,
) -> Vec<ChatAttachment> {
    let mut attachments = Vec::new();
    for item in items {
        if let OrchestrationV2TurnItem::UserMessage(message) = item
            && message.run_id.as_ref().is_some_and(&mut wanted)
        {
            attachments.extend(message.attachments.iter().cloned());
        }
    }
    attachments
}

/// What the native thread is estimated to hold when it reported no usage: every accepted input.
pub(super) fn native_context_estimate(
    conn: &Connection,
    loaded: &Loaded,
    native: &Native,
    target: &OrchestrationV2ProviderThread,
) -> Result<u64, Error> {
    if !native.same_thread {
        return Ok(0);
    }
    let native_id = native_thread_id(target);
    let runs_where = |matches: &dyn Fn(Option<&String>) -> bool| -> HashSet<&RunId> {
        native
            .accepted_attempts
            .iter()
            .filter(|attempt| matches(attempt.native_thread_id.as_ref()))
            .map(|attempt| &attempt.run_id)
            .collect()
    };
    let sent_here = runs_where(&|id| id.is_some() && id == native_id.as_ref());
    let sent_unnamed = runs_where(&|id| id.is_none());
    let recovered: HashSet<&RunId> = loaded
        .runs
        .iter()
        .filter(|source| {
            source.provider_thread_id.as_ref() == Some(&loaded.provider_thread.id)
                && loaded.handoffs.iter().any(|handoff| {
                    handoff.to_provider_thread_id == loaded.provider_thread.id
                        && handoff.delivery.as_ref().is_some_and(|delivery| {
                            Some(&delivery.native_thread_id) == native_id.as_ref()
                                && wire(&delivery.status) != "pending"
                        })
                        && wire(&handoff.strategy) == "full_thread_summary"
                        && handoff
                            .from_provider_thread_ids
                            .contains(&loaded.provider_thread.id)
                        && source.ordinal >= handoff.covered_run_ordinals.from
                        && source.ordinal <= handoff.covered_run_ordinals.to
                })
        })
        .map(|run| &run.id)
        .collect();
    let rolled_back: HashSet<&RunId> = loaded
        .runs
        .iter()
        .filter(|run| wire(&run.status) == "rolled_back")
        .map(|run| &run.id)
        .collect();
    let mut total = 0;
    for entry in history_items(conn, &loaded.thread.id, None, ReadMode::All)? {
        let Some(item) = entry.item() else {
            continue;
        };
        let run_id = item.item_run_id();
        let native_input = item.item_provider_thread_id() == Some(&loaded.provider_thread.id)
            && run_id.is_some_and(|run| {
                sent_here.contains(run)
                    || (sent_unnamed.contains(run)
                        && !native.covers(item.item_id(), run_id, item.item_ordinal())
                        && !recovered.contains(run)
                        && !rolled_back.contains(run))
            });
        if run_id == Some(&loaded.run.id)
            || (!native_input && !native.delivered_items.contains(item.item_id()))
        {
            continue;
        }
        total += historical_message(item).map_or(0, |message| estimate_text_tokens(&message.text));
        if native_input && let OrchestrationV2TurnItem::UserMessage(message) = item {
            total += attachment_token_allowance(&message.attachments);
        }
    }
    Ok(total)
}

/// The selection the native session last ran with.
pub(super) fn previous_selection<'a>(
    loaded: &'a Loaded,
    measured: Option<&'a ModelSelection>,
) -> Option<&'a ModelSelection> {
    measured.or_else(|| {
        loaded
            .runs
            .iter()
            .rfind(|source| {
                source.ordinal < loaded.run.ordinal
                    && source.started_at.is_some()
                    && source.provider_thread_id.as_ref() == Some(&loaded.provider_thread.id)
            })
            .map(|run| &run.model_selection)
    })
}

/// The row a turn start writes about itself, placed after the run's rows.
pub(super) fn after_run_rows(items: &[OrchestrationV2TurnItem], run_id: &RunId) -> u64 {
    items
        .iter()
        .filter(|item| item.item_run_id() == Some(run_id))
        .map(|item| item.item_ordinal())
        .max()
        .unwrap_or(0)
        + 1
}

pub(super) fn signal_item_id(run_id: &RunId, signal: &str) -> TurnItemId {
    ids::run_signal_turn_item(run_id, signal)
}
