//! What the commands that change one thread share: the thread they start from, the event with the
//! changed thread, and the end of the provider sessions a change replaces (the frame of today's
//! `dispatchThreadMutation`).

use std::rc::Rc;

use vanish_contracts::{
    CommandId, MessageId, OrchestrationV2Actor, OrchestrationV2AppThread,
    OrchestrationV2AppThreadSettledOverride as Settled,
    OrchestrationV2CommandMessageDispatch as MessageDispatch,
    OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2CommandMessageDispatchDispatchModeQueueAfterActive as QueueAfterActive,
    OrchestrationV2CreationSource, OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderSessionDetached,
    OrchestrationV2ProviderSessionStatus, OrchestrationV2ThreadHandoff, ThreadId, lit,
};

use super::{PlanBuilder, policy};
use crate::model::{Command, EffectRequest, Error, EventBody, PendingEffect};
use crate::store::reads;

/// One thread and the command that changes it. A cascade makes one per thread it reaches.
pub(super) struct Change {
    pub command_id: CommandId,
    pub command_type: String,
    pub thread_id: ThreadId,
    pub thread: Rc<OrchestrationV2AppThread>,
}

/// A command for a thread that was never stored.
pub(super) fn missing_thread(thread_id: &ThreadId) -> Error {
    Error::Projection {
        thread_id: thread_id.clone(),
        cause: Some(policy::thread_not_found(thread_id).to_string()),
    }
}

impl Change {
    /// The thread of `command`, which must not be deleted.
    pub fn of(plan: &PlanBuilder<'_>, command: &Command) -> Result<Self, Error> {
        Self::load(
            plan,
            command.command_id().clone(),
            command.type_name(),
            command.thread_id(),
        )
    }

    pub fn load(
        plan: &PlanBuilder<'_>,
        command_id: CommandId,
        command_type: String,
        thread_id: &ThreadId,
    ) -> Result<Self, Error> {
        let change = Self {
            command_id,
            command_type,
            thread_id: thread_id.clone(),
            thread: plan
                .thread(thread_id)?
                .ok_or_else(|| missing_thread(thread_id))?,
        };
        if change.thread.deleted_at.is_some() {
            return Err(change.refuse_thread("is deleted."));
        }
        Ok(change)
    }

    pub fn refuse(&self, cause: impl Into<String>) -> Error {
        policy::refused(&self.command_id, &self.command_type, cause)
    }

    /// A refusal that starts with the thread's name.
    pub fn refuse_thread(&self, why: &str) -> Error {
        self.refuse(format!("Thread {} {why}", self.thread_id))
    }

    pub fn ensure_not_archived(&self) -> Result<(), Error> {
        if self.thread.archived_at.is_some() {
            return Err(self.refuse_thread("is archived."));
        }
        Ok(())
    }

    pub fn is_settled(&self) -> bool {
        self.thread.settled_override == Some(Settled::Settled)
    }

    /// A thread that moves or moved to another machine goes on there.
    pub fn ensure_not_moved(&self) -> Result<(), Error> {
        let (label, departed) = match &self.thread.handoff {
            Some(OrchestrationV2ThreadHandoff::Departing(handoff)) => (&handoff.label, false),
            Some(OrchestrationV2ThreadHandoff::Departed(handoff)) => (&handoff.label, true),
            _ => return Ok(()),
        };
        Err(Error::ThreadMoved {
            command_id: self.command_id.clone(),
            thread_id: self.thread_id.clone(),
            label: label.clone(),
            departed,
        })
    }

    /// The event with the changed thread.
    pub fn commit(
        &self,
        plan: &mut PlanBuilder<'_>,
        kind: ThreadEvent,
        updated: OrchestrationV2AppThread,
    ) -> Result<(), Error> {
        let meta = plan
            .meta(&self.thread_id)?
            .instance(&updated.provider_instance_id);
        plan.push(meta, EventBody::Thread(kind, Box::new(updated)));
        Ok(())
    }

    /// Queues the effect `effect:<command>:<name>`.
    pub fn effect(&self, plan: &mut PlanBuilder<'_>, name: &str, request: EffectRequest) {
        plan.push_effect(PendingEffect {
            id: format!("effect:{}:{name}", self.command_id),
            command_id: self.command_id.clone(),
            thread_id: self.thread_id.clone(),
            request,
            available_at: None,
        });
    }

    /// The thread's sessions that can still run something.
    pub fn live_sessions(
        &self,
        plan: &PlanBuilder<'_>,
    ) -> Result<Vec<OrchestrationV2ProviderSession>, Error> {
        let sessions = plan.decision().view.provider_sessions(&self.thread_id)?;
        Ok(sessions
            .iter()
            .filter(|session| {
                !matches!(
                    session.status,
                    OrchestrationV2ProviderSessionStatus::Stopped
                        | OrchestrationV2ProviderSessionStatus::Error
                )
            })
            .cloned()
            .collect())
    }

    /// Detaching ends the work that runs inside a session.
    pub fn ensure_no_background_work(
        &self,
        plan: &PlanBuilder<'_>,
        sessions: &[OrchestrationV2ProviderSession],
    ) -> Result<(), Error> {
        let working = sessions
            .iter()
            .any(|session| policy::session_has_background_work(plan.decision(), &session.id));
        if working {
            return Err(self.refuse(
                "The current session is still running background agents or commands, and this change would end them. Wait for them to finish, or press Stop, then try again.",
            ));
        }
        Ok(())
    }

    /// Ends the sessions: the event for the state, the effect for the process.
    pub fn detach(
        &self,
        plan: &mut PlanBuilder<'_>,
        sessions: &[OrchestrationV2ProviderSession],
        reason: &str,
        revoke_mcp_credential: bool,
    ) -> Result<(), Error> {
        let now = plan.decision().now;
        for session in sessions {
            let meta = plan
                .meta(&self.thread_id)?
                .driver(&session.driver)
                .instance(&session.provider_instance_id);
            plan.push(
                meta,
                EventBody::ProviderSessionDetached(Box::new(
                    OrchestrationV2ProviderSessionDetached {
                        provider_session_id: session.id.clone(),
                        detached_at: now,
                        reason: Some(reason.to_owned()),
                    },
                )),
            );
            self.effect(
                plan,
                &format!("provider-session.detach:{}", session.id),
                EffectRequest::ProviderSessionDetach {
                    provider_session_id: session.id.clone(),
                    detail: Some(reason.to_owned()),
                    revoke_mcp_credential: revoke_mcp_credential.then_some(true),
                    handoff_provider_thread: None,
                    handoff_run_id: None,
                },
            );
        }
        Ok(())
    }

    /// Whether the thread has a run that is not over or a request that is not answered.
    pub fn has_unfinished_work(&self, plan: &PlanBuilder<'_>) -> Result<bool, Error> {
        let view = plan.decision().view;
        let mut statement = view.conn().prepare_cached(
            "SELECT 1 FROM runs WHERE thread_id = ?1
               AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting') LIMIT 1",
        )?;
        Ok(statement.exists([self.thread_id.as_str()])?
            || !reads::pending_runtime_requests(view.conn(), &self.thread_id)?.is_empty())
    }
}

/// A message the server or an agent sends into a thread with a command that does more than that.
/// It waits for the running turn.
pub(super) fn queued_message(
    command_id: &CommandId,
    thread_id: &ThreadId,
    message_id: MessageId,
    text: String,
) -> MessageDispatch {
    MessageDispatch {
        r#type: lit::MessageDispatch,
        notification: None,
        created_by: OrchestrationV2Actor::Agent,
        creation_source: OrchestrationV2CreationSource::Server,
        scheduled_task_id: None,
        sender_thread_id: None,
        linked_sender: None,
        idle_compaction: None,
        fresh_context: None,
        output_schema: None,
        command_id: command_id.clone(),
        thread_id: thread_id.clone(),
        message_id,
        text,
        context: None,
        attachments: Vec::new(),
        title_seed: None,
        model_selection: None,
        source_plan_ref: None,
        restart_continuation_of_run_id: None,
        usage_limit_continuation_of_run_id: None,
        manual_continuation_of_run_id: None,
        steer_follow_up_of_run_id: None,
        steer_follow_up_after_run_ordinal: None,
        usage_limit_recovery_request_id: None,
        delivery_intent: None,
        explicit_queue: None,
        delegated_completion: None,
        dispatch_mode: DispatchMode::QueueAfterActive(QueueAfterActive {
            r#type: lit::QueueAfterActive,
        }),
    }
}
