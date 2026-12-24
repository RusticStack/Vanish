use indexmap::IndexMap;
use serde_json::Value;
use vanish_contracts::{
    ChatAttachment, CommandId, MessageId, ModelSelection, OrchestrationV2Actor,
    OrchestrationV2AppThread, OrchestrationV2Command, OrchestrationV2CommandMessageDispatch,
    OrchestrationV2CommandMessageDispatchDeliveryIntent as Intent,
    OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2CommandMessageDispatchDispatchModeQueueAfterActive as QueueAfterActive,
    OrchestrationV2CommandMessageDispatchDispatchModeRestartActive as RestartActive,
    OrchestrationV2CommandMessageDispatchDispatchModeStartImmediately as StartImmediately,
    OrchestrationV2CommandMessageDispatchDispatchModeSteerActive as SteerActive,
    OrchestrationV2CommandQueuedMessagePromoteToSteer, OrchestrationV2ConversationMessage,
    OrchestrationV2CreationSource, OrchestrationV2LinkedSender, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus, OrchestrationV2TurnItemUserMessage,
    OrchestrationV2UserMessageInputIntent as InputIntent, RunId, ScheduledTaskId, ThreadId, lit,
};
use vanish_db::rusqlite::Connection;

use super::{ThreadError, Threads, instance_enabled, live};
use crate::decide::View;
use crate::decide::runs::output_request_problem;
use crate::decide::thread_state::is_compaction_command;
use crate::ids;
use crate::model::{DispatchResult, DomainEvent, Error};
use crate::store::reads;

/// How a message reaches a chat that may be working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendMode {
    /// Into the running turn when the provider takes it, else the next turn.
    Auto,
    Queue,
    Steer,
    Restart,
}

/// A message for a chat.
#[derive(Debug, Clone)]
pub struct Send {
    pub thread_id: ThreadId,
    pub command_id: CommandId,
    pub message_id: MessageId,
    pub text: String,
    pub attachments: Vec<ChatAttachment>,
    pub mode: SendMode,
    pub model_selection: Option<ModelSelection>,
    /// Starts the turn without the chat's history.
    pub fresh_context: bool,
    /// The turn owes a result of this shape.
    pub output_schema: Option<IndexMap<String, Value>>,
    pub scheduled_task_id: Option<ScheduledTaskId>,
    /// The chat whose agent sent the message.
    pub sender_thread_id: Option<ThreadId>,
    /// The same for a chat on another computer.
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Started,
    Queued,
    Steered,
    Restarted,
}

impl Delivery {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Queued => "queued",
            Self::Steered => "steered",
            Self::Restarted => "restarted",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Sent {
    pub dispatch: DispatchResult,
    pub message: OrchestrationV2ConversationMessage,
    /// The run that carries the message.
    pub run: OrchestrationV2Run,
    pub turn_item: Option<Box<OrchestrationV2TurnItemUserMessage>>,
    pub delivery: Delivery,
    /// For a steer: whether the provider has read it.
    pub read: Option<bool>,
}

struct Target {
    thread: OrchestrationV2AppThread,
    steerable: Option<RunId>,
}

/// The newest running run whose provider turn is running.
fn steerable_run(
    view: &View<'_>,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2Run>, Error> {
    let mut runs = view.live_runs(thread_id)?;
    runs.retain(|run| run.status == RunStatus::Running);
    runs.sort_by_key(|run| std::cmp::Reverse(run.ordinal));
    if runs.is_empty() {
        return Ok(None);
    }
    let turns: Vec<OrchestrationV2ProviderTurn> = view.open_records(thread_id, "provider_turn")?;
    Ok(runs.into_iter().find(|run| {
        run.active_attempt_id.is_some()
            && turns.iter().any(|turn| {
                turn.run_attempt_id == run.active_attempt_id
                    && turn.status == OrchestrationV2ProviderTurnStatus::Running
            })
    }))
}

/// The newest running turn a queued message may join by itself. Only a first look: the
/// dispatcher decides again.
fn joinable_run(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2Run>, Error> {
    let view = View::new(conn);
    let Some(run) = steerable_run(&view, thread_id)? else {
        return Ok(None);
    };
    if !reads::pending_runtime_requests(conn, thread_id)?.is_empty() {
        return Ok(None);
    }
    let thread = match &run.provider_thread_id {
        Some(id) => reads::provider_thread(conn, id)?,
        None => None,
    };
    let session = match thread.and_then(|thread| thread.provider_session_id) {
        Some(id) => reads::provider_sessions(conn, thread_id)?
            .into_iter()
            .find(|session| session.id == id),
        None => None,
    };
    Ok(session
        .is_some_and(|session| {
            let turns = &session.capabilities.turns;
            turns.supports_active_steering && turns.active_steering_interrupts_tools != Some(true)
        })
        .then_some(run))
}

fn sent_records(
    conn: &Connection,
    message_id: &MessageId,
) -> Result<
    (
        Option<OrchestrationV2ConversationMessage>,
        Option<OrchestrationV2Run>,
        Option<Box<OrchestrationV2TurnItemUserMessage>>,
    ),
    Error,
> {
    let view = View::new(conn);
    let message = view.message(message_id)?;
    let run = match message
        .as_ref()
        .and_then(|message| Some((message.thread_id.clone(), message.run_id.clone()?)))
    {
        Some((thread_id, run_id)) => view.run(&thread_id, &run_id)?,
        None => None,
    };
    let item = match view.turn_item(&ids::user_turn_item(message_id))? {
        Some(OrchestrationV2TurnItem::UserMessage(item)) => Some(item),
        _ => None,
    };
    Ok((message, run, item))
}

impl Threads {
    /// Sends a message and tells what became of it. A repeated command id sends nothing and
    /// answers for the first call.
    pub async fn send(&self, input: Send) -> Result<Sent, ThreadError> {
        // A fresh send, or one that asks for a result, never joins a running turn.
        let own_turn = input.fresh_context || input.output_schema.is_some();
        let mode = match input.mode {
            SendMode::Steer | SendMode::Restart if own_turn => SendMode::Queue,
            mode => mode,
        };
        let id = input.thread_id.clone();
        let target = self
            .env
            .store
            .read(move |conn| {
                let thread = match live(conn, &id) {
                    Ok(thread) => thread,
                    Err(error) => return Ok(Err(error)),
                };
                let steerable = if mode == SendMode::Queue {
                    None
                } else {
                    steerable_run(&View::new(conn), &id)?.map(|run| run.id)
                };
                Ok(Ok(Target { thread, steerable }))
            })
            .await??;
        let thread_id = &input.thread_id;
        if target.thread.archived_at.is_some() {
            return Err(ThreadError::Archived {
                thread_id: thread_id.clone(),
            });
        }
        let problem = input
            .output_schema
            .as_ref()
            .and_then(|schema| output_request_problem(schema, &input.text, &input.attachments));
        if let Some(problem) = problem {
            return Err(ThreadError::OutputRejected {
                thread_id: thread_id.clone(),
                problem,
                cause: None,
            });
        }
        let explicit = matches!(mode, SendMode::Steer | SendMode::Restart);
        let nothing_to_steer = explicit && target.steerable.is_none();
        // A command receipt outlives its target turn. The dispatcher validates and replays it.
        if nothing_to_steer && !self.has_receipt(&input.command_id).await? {
            return Err(ThreadError::NoSteerableRun {
                thread_id: thread_id.clone(),
                restart: mode == SendMode::Restart,
            });
        }
        let dispatch_mode = match target.steerable {
            Some(target_run_id) if !own_turn && mode == SendMode::Restart => {
                DispatchMode::RestartActive(RestartActive {
                    r#type: lit::RestartActive,
                    target_run_id,
                })
            }
            Some(target_run_id) if !own_turn && mode != SendMode::Queue => {
                DispatchMode::SteerActive(SteerActive {
                    r#type: lit::SteerActive,
                    target_run_id,
                })
            }
            steerable if mode == SendMode::Queue || (own_turn && steerable.is_some()) => {
                DispatchMode::QueueAfterActive(QueueAfterActive {
                    r#type: lit::QueueAfterActive,
                })
            }
            _ => DispatchMode::StartImmediately(StartImmediately {
                r#type: lit::StartImmediately,
            }),
        };
        // Turn start would fail on its own after the send reported success. A live steer, a
        // replay without its target turn and a compaction need no workspace.
        if !nothing_to_steer
            && !matches!(dispatch_mode, DispatchMode::SteerActive(_))
            && !is_compaction_command(&input.text, !input.attachments.is_empty())
            && let Err(cause) = self.host.restore_worktree(&target.thread).await
            && !self.has_receipt(&input.command_id).await?
        {
            return Err(ThreadError::WorktreeRestore {
                thread_id: thread_id.clone(),
                cause,
            });
        }
        self.deliver(input, mode, dispatch_mode).await
    }

    /// Moves a queued message into the running turn, as a scheduled task does. `false` when no
    /// turn takes it as it is; it then stays queued.
    pub async fn steer_queued(
        &self,
        thread_id: &ThreadId,
        command_id: CommandId,
        queued_run_id: &RunId,
    ) -> Result<bool, ThreadError> {
        let id = thread_id.clone();
        let found = self
            .env
            .store
            .read(move |conn| {
                Ok(match joinable_run(conn, &id)? {
                    Some(run) => reads::thread(conn, &id)?.map(|thread| (run, thread.project_id)),
                    None => None,
                })
            })
            .await?;
        let Some((run, project_id)) = found else {
            return Ok(false);
        };
        if !instance_enabled(
            &self.env.settings.settings(),
            Some(&project_id),
            &run.provider_instance_id,
        ) {
            return Ok(false);
        }
        self.dispatch(OrchestrationV2Command::QueuedMessagePromoteToSteer(
            OrchestrationV2CommandQueuedMessagePromoteToSteer {
                r#type: lit::QueuedMessagePromoteToSteer,
                command_id,
                thread_id: thread_id.clone(),
                queued_run_id: queued_run_id.clone(),
                target_run_id: run.id,
                unattended: Some(true),
            },
        ))
        .await?;
        Ok(true)
    }

    async fn deliver(
        &self,
        input: Send,
        mode: SendMode,
        dispatch_mode: DispatchMode,
    ) -> Result<Sent, ThreadError> {
        let (thread_id, message_id) = (input.thread_id.clone(), input.message_id.clone());
        let dispatch = self
            .dispatch(OrchestrationV2Command::MessageDispatch(Box::new(
                OrchestrationV2CommandMessageDispatch {
                    r#type: lit::MessageDispatch,
                    notification: None,
                    created_by: input.created_by,
                    creation_source: input.creation_source,
                    scheduled_task_id: input.scheduled_task_id,
                    sender_thread_id: input.sender_thread_id,
                    linked_sender: input.linked_sender,
                    idle_compaction: None,
                    fresh_context: input.fresh_context.then_some(true),
                    output_schema: input.output_schema,
                    command_id: input.command_id,
                    thread_id: input.thread_id,
                    message_id: input.message_id,
                    text: input.text,
                    context: None,
                    attachments: input.attachments,
                    title_seed: None,
                    model_selection: input.model_selection,
                    source_plan_ref: None,
                    restart_continuation_of_run_id: None,
                    usage_limit_continuation_of_run_id: None,
                    manual_continuation_of_run_id: None,
                    steer_follow_up_of_run_id: None,
                    steer_follow_up_after_run_ordinal: None,
                    usage_limit_recovery_request_id: None,
                    delivery_intent: (mode == SendMode::Auto).then_some(Intent::Auto),
                    explicit_queue: (mode == SendMode::Queue).then_some(lit::True),
                    delegated_completion: None,
                    dispatch_mode,
                },
            )))
            .await?;
        let id = message_id.clone();
        let (message, run, turn_item) = self
            .env
            .store
            .read(move |conn| sent_records(conn, &id))
            .await?;
        let missing = || ThreadError::NoDurableRun {
            thread_id: thread_id.clone(),
            message_id: message_id.clone(),
        };
        let message = message.ok_or_else(missing)?;
        let run = run.ok_or_else(missing)?;
        if turn_item.is_none() && run.status != RunStatus::Queued {
            return Err(missing());
        }
        let delivery = delivery(mode, &dispatch, &run, turn_item.as_deref());
        // A steer is written as completed at once; only a provider's later completion is a read.
        let read = turn_item
            .as_deref()
            .filter(|_| delivery == Delivery::Steered)
            .map(|item| {
                item.status == OrchestrationV2TurnItemStatus::Completed
                    && item
                        .started_at
                        .zip(item.completed_at)
                        .is_some_and(|(started, completed)| completed > started)
            });
        Ok(Sent {
            dispatch,
            message,
            run,
            turn_item,
            delivery,
            read,
        })
    }
}

fn delivery(
    mode: SendMode,
    dispatch: &DispatchResult,
    run: &OrchestrationV2Run,
    item: Option<&OrchestrationV2TurnItemUserMessage>,
) -> Delivery {
    // A provider that cannot restart its turn stops it and runs the message as the next turn.
    // Read from this command's own events, so a replay agrees.
    let restarted_as_next_turn = mode == SendMode::Restart
        && dispatch.stored_events.iter().any(|stored| {
            matches!(&stored.event, DomainEvent::TurnItemUpdated(event)
                if matches!(&event.payload, OrchestrationV2TurnItem::RunInterruptRequest(request)
                    if request.run_id.as_ref() != Some(&run.id)))
        });
    if restarted_as_next_turn {
        return Delivery::Restarted;
    }
    match item.map(|item| item.input_intent) {
        None | Some(InputIntent::QueuedTurn) => Delivery::Queued,
        Some(InputIntent::TurnStart) => Delivery::Started,
        Some(_) if mode == SendMode::Restart => Delivery::Restarted,
        Some(_) => Delivery::Steered,
    }
}
