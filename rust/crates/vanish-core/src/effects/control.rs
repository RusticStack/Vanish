//! Stop, steer, restart, answers and settings for a turn that is under way
//! (`ProviderTurnControlService.ts`, `RuntimeRequestService.ts`).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;
use vanish_contracts::{
    MessageId, ModelSelection, OrchestrationV2ConversationMessage, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderTurn, OrchestrationV2Run, ProviderSessionId, ProviderThreadId,
    ProviderTurnId, RunAttemptId, RuntimeRequestId, ThreadId,
};

use crate::model::{
    EventExt as _, Effect, EffectRequest, Error, ProviderError, ProviderErrorKind, ProviderSession,
    SessionTransition, SteerInput, StoppedOutcome, TurnMessage,
};
use crate::store::reads;

use super::{Effects, Failure, prompt};

/// How long a stop may take before the provider counts as unresponsive.
const INTERRUPT_LIMIT: Duration = Duration::from_secs(15);
/// How long a stopped turn may take to end.
const SETTLE_WAIT: Duration = Duration::from_secs(2);

const INVALID_TARGET: &str = "The recorded provider execution target is no longer valid.";

/// The turn an effect was queued for.
struct Target {
    session_id: ProviderSessionId,
    provider_thread: OrchestrationV2ProviderThread,
    provider_turn: OrchestrationV2ProviderTurn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Interrupt,
    Restart,
    Steer,
}

/// Why a steer did not reach its turn.
struct SteerFailure {
    failure: Failure,
    turn_completed: bool,
    declined: bool,
}

impl From<Failure> for SteerFailure {
    fn from(failure: Failure) -> Self {
        Self {
            failure,
            turn_completed: false,
            declined: false,
        }
    }
}

impl From<Error> for SteerFailure {
    fn from(error: Error) -> Self {
        Failure::from(error).into()
    }
}

/// The messages an adapter uses when there is nothing left to stop.
fn already_stopped(failure: &Failure) -> bool {
    if matches!(failure, Failure::Error(Error::Provider(error))
        if error.kind == ProviderErrorKind::NothingToInterrupt)
    {
        return true;
    }
    let text = failure.describe().to_lowercase();
    [
        "is not active",
        "hard teardown is already in progress",
        "treating as already interrupted",
        "treating as already stopped",
    ]
    .iter()
    .any(|phrase| text.contains(phrase))
}

impl Effects {
    /// The recorded turn, when it still runs where the effect says it does.
    async fn target(
        &self,
        thread_id: &ThreadId,
        session_id: &ProviderSessionId,
        replacement: Option<&ProviderSessionId>,
        provider_thread_id: &ProviderThreadId,
        provider_turn_id: &ProviderTurnId,
    ) -> Result<Target, Failure> {
        let thread_id = thread_id.clone();
        let provider_thread_id = provider_thread_id.clone();
        let provider_turn_id = provider_turn_id.clone();
        let (provider_thread, provider_turn) = self
            .inner
            .env
            .store
            .read(move |conn| {
                if reads::thread(conn, &thread_id)?.is_none() {
                    return Err(Error::ThreadNotFound { thread_id });
                }
                Ok((
                    reads::provider_thread(conn, &provider_thread_id)?,
                    reads::provider_turn(conn, &provider_turn_id)?,
                ))
            })
            .await?;
        let invalid = || Failure::Execution(INVALID_TARGET.to_owned());
        let (mut provider_thread, provider_turn) =
            provider_thread.zip(provider_turn).ok_or_else(invalid)?;
        let recorded = provider_thread.provider_session_id.as_ref() == Some(session_id);
        let replaced =
            replacement.is_some() && provider_thread.provider_session_id.as_ref() == replacement;
        if !(recorded || replaced) || provider_turn.provider_thread_id != provider_thread.id {
            return Err(invalid());
        }
        // A restart commits the replacement binding before this runs; the old session still
        // gets the interrupt.
        provider_thread.provider_session_id = Some(session_id.clone());
        Ok(Target {
            session_id: session_id.clone(),
            provider_thread,
            provider_turn,
        })
    }

    async fn session_of(
        &self,
        target: &Target,
        thread_id: &ThreadId,
    ) -> Option<Arc<dyn ProviderSession>> {
        self.inner.sessions.get(&target.session_id, thread_id).await
    }

    async fn interrupt_turn(
        &self,
        session: &dyn ProviderSession,
        turn: &ProviderTurnId,
        restart_runtime: bool,
    ) -> Result<(), ProviderError> {
        tokio::time::timeout(INTERRUPT_LIMIT, session.interrupt(turn.clone(), restart_runtime))
            .await
            .unwrap_or_else(|_| {
                Err(ProviderError::new(
                    ProviderErrorKind::InterruptTimeout,
                    "The provider did not confirm the stop in time.",
                ))
            })
    }

    /// Waits until neither the turn nor its attempt runs any more.
    async fn settled(
        &self,
        thread_id: &ThreadId,
        turn_id: &ProviderTurnId,
        attempt_id: Option<&RunAttemptId>,
    ) -> Result<bool, Error> {
        let mut published = self.inner.env.store.subscribe();
        let wait = async {
            loop {
                if !self.turn_running(thread_id, turn_id, attempt_id).await? {
                    return Ok::<_, Error>(());
                }
                loop {
                    match published.recv().await {
                        Ok(publication)
                            if !publication
                                .events
                                .iter()
                                .any(|stored| stored.event.event_thread_id() == thread_id) => {}
                        Ok(_) | Err(RecvError::Lagged(_)) => break,
                        Err(RecvError::Closed) => return Ok(()),
                    }
                }
            }
        };
        match tokio::time::timeout(SETTLE_WAIT, wait).await {
            Ok(result) => result.map(|()| true),
            Err(_) => Ok(false),
        }
    }

    async fn turn_running(
        &self,
        thread_id: &ThreadId,
        turn_id: &ProviderTurnId,
        attempt_id: Option<&RunAttemptId>,
    ) -> Result<bool, Error> {
        let thread_id = thread_id.clone();
        let turn_id = turn_id.clone();
        let attempt_id = attempt_id.cloned();
        self.inner
            .env
            .store
            .read(move |conn| {
                let turn = reads::provider_turn(conn, &turn_id)?;
                let attempt = match attempt_id {
                    Some(id) => reads::run_attempts(conn, &thread_id)?
                        .into_iter()
                        .find(|attempt| attempt.id == id),
                    None => None,
                };
                Ok(turn.is_some_and(|turn| is_running(&turn.status))
                    || attempt.is_some_and(|attempt| is_running(&attempt.status)))
            })
            .await
    }

    pub(super) async fn interrupt(&self, effect: &Effect) -> Result<(), Failure> {
        let EffectRequest::ProviderTurnInterrupt {
            provider_session_id,
            provider_thread_id,
            provider_turn_id,
            subagent,
        } = &effect.request
        else {
            return Ok(());
        };
        let thread_id = &effect.thread_id;
        let stopped: Result<Option<StoppedOutcome>, Failure> = async {
            let target = self
                .target(
                    thread_id,
                    provider_session_id,
                    None,
                    provider_thread_id,
                    provider_turn_id,
                )
                .await?;
            // A settled turn still reaches the adapter, which alone knows whether background
            // work remains.
            let session = self.session_of(&target, thread_id).await;
            let Some(session) = session else {
                return match subagent {
                    Some(_) => Err(Failure::Execution(
                        "No live provider session can confirm this subagent's outcome.".to_owned(),
                    )),
                    None => Ok(None),
                };
            };
            if let Some(subagent) = subagent {
                let outcome = session
                    .stop_subagent(subagent.native_task_id.clone(), Some(effect.created_at))
                    .await?;
                return Ok(outcome);
            }
            self.interrupt_turn(session.as_ref(), provider_turn_id, true)
                .await?;
            if is_running(&target.provider_turn.status) {
                // The native terminal ends the attempt before the follow-up below repairs it.
                self.settled(
                    thread_id,
                    provider_turn_id,
                    target.provider_turn.run_attempt_id.as_ref(),
                )
                .await?;
            }
            Ok(None)
        }
        .await;
        let outcome = match stopped {
            Ok(outcome) => outcome,
            // Ending the run here would claim a stop while the agent may still run.
            Err(Failure::Error(Error::Provider(error)))
                if subagent.is_none() && error.kind == ProviderErrorKind::InterruptTimeout =>
            {
                return Ok(self
                    .dispatch(json!({
                        "type": "thread.interrupt.unresponsive",
                        "commandId": format!("{}:unresponsive", effect.id),
                        "threadId": thread_id,
                        "providerThreadId": provider_thread_id,
                        "providerTurnId": provider_turn_id,
                    }))
                    .await?);
            }
            Err(failure) if subagent.is_none() && already_stopped(&failure) => None,
            Err(failure) => {
                if subagent.is_some() {
                    tracing::warn!(effect_id = %effect.id, error = %failure.describe(), "Failed to stop a subagent");
                }
                return Err(failure);
            }
        };
        let mut command = json!({
            "type": "thread.background-work.settle",
            "commandId": format!("{}:background-work-settled", effect.id),
            "threadId": thread_id,
            "providerThreadId": provider_thread_id,
            "providerTurnId": provider_turn_id,
        });
        if let Some(subagent) = subagent {
            let Some(outcome) = outcome else {
                return Ok(());
            };
            command["subagent"] = json!({
                "id": subagent.id,
                "stoppedAt": effect.created_at,
                "outcome": {
                    "status": outcome.status,
                    "completedAt": outcome.completed_at,
                    "result": outcome.result,
                },
            });
        }
        Ok(self.dispatch(command).await?)
    }

    /// The first half of a restart: the running turn ends before its replacement starts.
    pub(super) async fn interrupt_for_restart(&self, effect: &Effect) -> Result<(), Failure> {
        let EffectRequest::ProviderTurnRestart {
            provider_session_id,
            provider_thread_id,
            provider_turn_id,
            interrupted_attempt_id,
            session_transition,
            ..
        } = &effect.request
        else {
            return Ok(());
        };
        let thread_id = &effect.thread_id;
        let replacement = match session_transition {
            Some(SessionTransition::Replace {
                replacement_provider_session_id,
            }) => Some(replacement_provider_session_id),
            _ => None,
        };
        let target = self
            .target(
                thread_id,
                provider_session_id,
                replacement,
                provider_thread_id,
                provider_turn_id,
            )
            .await?;
        // Without a live adapter no end can arrive; go on with the new turn.
        if let Some(session) = self.session_of(&target, thread_id).await {
            self.interrupt_turn(session.as_ref(), provider_turn_id, false)
                .await?;
            if !self
                .settled(thread_id, provider_turn_id, Some(interrupted_attempt_id))
                .await?
            {
                return Err(Failure::Execution(format!(
                    "Provider turn {provider_turn_id} did not terminalize before restart."
                )));
            }
        }
        let detail = match session_transition {
            Some(SessionTransition::Replace { .. }) => {
                "Selection change requires a provider session restart."
            }
            Some(SessionTransition::Detach) => {
                "Provider thread handoff replaced this session binding."
            }
            None => return Ok(()),
        };
        Ok(self
            .inner
            .sessions
            .detach(provider_session_id, thread_id, Some(detail.to_owned()))
            .await?)
    }

    pub(super) async fn steer(&self, effect: &Effect) -> Result<(), Failure> {
        let EffectRequest::ProviderTurnSteer {
            provider_session_id,
            provider_thread_id,
            provider_turn_id,
            message_id,
            model_selection,
            steer_follow_up_after_run_ordinal,
        } = &effect.request
        else {
            return Ok(());
        };
        let thread_id = &effect.thread_id;
        let delivered = self
            .deliver_steer(
                thread_id,
                provider_session_id,
                provider_thread_id,
                provider_turn_id,
                message_id,
                model_selection.as_deref(),
            )
            .await;
        match delivered {
            Ok(()) => {
                let Some(message) = self.message(message_id).await? else {
                    return Ok(());
                };
                if message.delegated_completion.is_some() {
                    self.dispatch(json!({
                        "type": "notification.delivery.accept",
                        "commandId": format!("command:mailbox-accepted:{}", effect.id),
                        "threadId": thread_id,
                        "messageId": message.id,
                    }))
                    .await?;
                }
                Ok(())
            }
            // The turn ended first, or the provider will not take it: the message is queued as
            // the next turn.
            Err(steer) if steer.turn_completed || steer.declined => {
                let Some(message) = self.message(message_id).await? else {
                    return Err(steer.failure);
                };
                let Some(run) = self.run_of(&message).await? else {
                    return Err(steer.failure);
                };
                let selection = match model_selection {
                    Some(selection) if steer.declined => Some(selection.as_ref().clone()),
                    _ => message
                        .delegated_completion
                        .is_some()
                        .then(|| run.model_selection.clone()),
                };
                let command = follow_up(
                    effect,
                    &message,
                    &run,
                    *steer_follow_up_after_run_ordinal,
                    selection,
                )?;
                match self.dispatch(command).await {
                    // A disabled instance cannot retry a turn that ended; its result stands.
                    Err(error) if error.to_string().contains("is disabled for project") => {
                        tracing::info!(%thread_id, message_id = %message.id, %error, "Steer follow-up skipped");
                        Ok(())
                    }
                    result => Ok(result?),
                }
            }
            Err(steer) => Err(steer.failure),
        }
    }

    async fn message(
        &self,
        message_id: &MessageId,
    ) -> Result<Option<OrchestrationV2ConversationMessage>, Error> {
        let message_id = message_id.clone();
        self.inner
            .env
            .store
            .read(move |conn| reads::message(conn, &message_id))
            .await
    }

    async fn run_of(
        &self,
        message: &OrchestrationV2ConversationMessage,
    ) -> Result<Option<OrchestrationV2Run>, Error> {
        let Some(run_id) = message.run_id.clone() else {
            return Ok(None);
        };
        self.inner
            .env
            .store
            .read(move |conn| reads::run(conn, &run_id))
            .await
    }

    /// Whether a mailbox notice about delegated tasks still waits for this delivery.
    async fn delivery_open(
        &self,
        message: &OrchestrationV2ConversationMessage,
    ) -> Result<bool, Error> {
        let Some(ownership) = &message.delegated_completion else {
            return Ok(true);
        };
        let run_id = ownership.parent_run_id.clone();
        let run = self
            .inner
            .env
            .store
            .read(move |conn| reads::run(conn, &run_id))
            .await?;
        let cohort = run
            .and_then(|run| serde_json::to_value(run.delegated_completion).ok())
            .unwrap_or(Value::Null);
        let delivery = &cohort["delivery"];
        Ok(cohort["disposition"] == "open"
            && delivery["messageId"] == json!(message.id)
            && delivery["generation"] == json!(ownership.generation)
            && delivery["taskIds"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty()))
    }

    async fn deliver_steer(
        &self,
        thread_id: &ThreadId,
        session_id: &ProviderSessionId,
        provider_thread_id: &ProviderThreadId,
        turn_id: &ProviderTurnId,
        message_id: &MessageId,
        model_selection: Option<&ModelSelection>,
    ) -> Result<(), SteerFailure> {
        let message = self.message(message_id).await?;
        if let Some(message) = &message
            && !self.delivery_open(message).await?
        {
            return Ok(());
        }
        let target = self
            .target(thread_id, session_id, None, provider_thread_id, turn_id)
            .await?;
        let run = match target.provider_turn.run_attempt_id.clone() {
            Some(attempt_id) => {
                let thread_id = thread_id.clone();
                self.inner
                    .env
                    .store
                    .read(move |conn| {
                        let attempt = reads::run_attempts(conn, &thread_id)?
                            .into_iter()
                            .find(|attempt| attempt.id == attempt_id);
                        let Some(attempt) = attempt else {
                            return Ok(None);
                        };
                        Ok(reads::run(conn, &attempt.run_id)?
                            .filter(|run| run.active_attempt_id.as_ref() == Some(&attempt.id)))
                    })
                    .await?
            }
            None => None,
        };
        let status = &target.provider_turn.status;
        let continuing = run.as_ref().is_some_and(|run| is_running(&run.status));
        if !is_running(status) && !continuing {
            return Err(SteerFailure {
                failure: Failure::Execution(
                    "The provider turn ended before the steering message was delivered."
                        .to_owned(),
                ),
                turn_completed: is_completed(status),
                declined: false,
            });
        }
        let Some(session) = self.session_of(&target, thread_id).await else {
            return Err(
                Failure::Execution(format!("Provider session {session_id} is not active.")).into(),
            );
        };
        let (Some(message), Some(run)) = (message, run) else {
            return Err(Failure::Execution(
                "The persisted steering message or target run is missing.".to_owned(),
            )
            .into());
        };
        let codex = target.provider_thread.driver.as_str() == "codex";
        let text = provider_text(&message, &message.text, codex, false);
        let app_context = self.inner.host.app_context(thread_id).await;
        let requeued_if_unread = prompt::is_launch_completion(&message);
        let steered = session
            .steer(SteerInput {
                run_id: run.id,
                provider_turn_id: turn_id.clone(),
                message: TurnMessage {
                    message_id: message.id.clone(),
                    text,
                    attachments: message.attachments.clone(),
                    carried_steer_message_ids: Vec::new(),
                    origin: Box::new(message),
                },
                model_selection: model_selection.cloned(),
                app_context,
                requeued_if_unread,
            })
            .await;
        let Err(error) = steered else {
            return Ok(());
        };
        if error.kind == ProviderErrorKind::SteerDeclined {
            return Err(SteerFailure {
                failure: error.into(),
                turn_completed: false,
                declined: true,
            });
        }
        let turn_id = turn_id.clone();
        let turn = self
            .inner
            .env
            .store
            .read(move |conn| reads::provider_turn(conn, &turn_id))
            .await?;
        Err(SteerFailure {
            failure: error.into(),
            turn_completed: turn.is_some_and(|turn| is_completed(&turn.status)),
            declined: false,
        })
    }

    /// Best effort: a turn that ended or moved picks the selection up when it next starts.
    pub(super) async fn apply_model_selection(
        &self,
        thread_id: &ThreadId,
        session_id: &ProviderSessionId,
        provider_thread_id: &ProviderThreadId,
        selection: &ModelSelection,
    ) -> Result<(), Failure> {
        let id = thread_id.clone();
        let wanted = provider_thread_id.clone();
        let (run, provider_thread, turns) = self
            .inner
            .env
            .store
            .read(move |conn| {
                let run = reads::runs(conn, &id)?
                    .into_iter()
                    .find(|run| is_running(&run.status));
                Ok((
                    run,
                    reads::provider_thread(conn, &wanted)?,
                    reads::provider_turns(conn, &id)?,
                ))
            })
            .await?;
        let Some((run, provider_thread)) = run.zip(provider_thread) else {
            return Ok(());
        };
        let running = turns.iter().any(|turn| {
            turn.run_attempt_id == run.active_attempt_id && is_running(&turn.status)
        });
        if run.provider_thread_id.as_ref() != Some(&provider_thread.id)
            || provider_thread.provider_session_id.as_ref() != Some(session_id)
            || !running
        {
            return Ok(());
        }
        let Some(session) = self.inner.sessions.get(session_id, thread_id).await else {
            return Ok(());
        };
        Ok(session.apply_model_selection(selection.clone()).await?)
    }

    pub(super) async fn apply_thread_title(
        &self,
        thread_id: &ThreadId,
        title: &str,
    ) -> Result<(), Failure> {
        let id = thread_id.clone();
        let session_id = self
            .inner
            .env
            .store
            .read(move |conn| {
                let active = reads::thread(conn, &id)?
                    .and_then(|thread| thread.active_provider_thread_id);
                let Some(active) = active else {
                    return Ok(None);
                };
                Ok(reads::provider_thread(conn, &active)?
                    .and_then(|thread| thread.provider_session_id))
            })
            .await?;
        let Some(session_id) = session_id else {
            return Ok(());
        };
        let Some(session) = self.inner.sessions.get(&session_id, thread_id).await else {
            return Ok(());
        };
        Ok(session.apply_title(title.to_owned()).await?)
    }

    pub(super) async fn respond(&self, effect: &Effect, will_retry: bool) -> Result<(), Failure> {
        let EffectRequest::RuntimeRequestRespond {
            provider_session_id,
            request_id,
            decision,
            feedback,
            answers,
        } = &effect.request
        else {
            return Ok(());
        };
        let delivered = self
            .deliver_answer(
                &effect.thread_id,
                provider_session_id,
                request_id,
                crate::model::RequestAnswer {
                    request_id: request_id.clone(),
                    decision: decision.clone(),
                    feedback: feedback.clone(),
                    answers: answers.clone(),
                },
            )
            .await;
        if delivered.is_err() && !will_retry {
            let recorded = self
                .dispatch(json!({
                    "type": "runtime-request.delivery.fail",
                    "commandId": format!("{}:delivery-failed", effect.command_id),
                    "threadId": effect.thread_id,
                    "requestId": request_id,
                }))
                .await;
            if let Err(error) = recorded {
                tracing::warn!(effect_id = %effect.id, %error, "Failed to record answer delivery failure");
            }
        }
        delivered
    }

    async fn deliver_answer(
        &self,
        thread_id: &ThreadId,
        session_id: &ProviderSessionId,
        request_id: &RuntimeRequestId,
        answer: crate::model::RequestAnswer,
    ) -> Result<(), Failure> {
        let wanted = request_id.clone();
        let request = self
            .inner
            .env
            .store
            .read(move |conn| reads::runtime_request(conn, &wanted))
            .await?;
        let fail = |message: String| Err(Failure::Execution(message));
        let Some(request) = request else {
            return fail(format!(
                "Runtime request {request_id} no longer exists on thread {thread_id}."
            ));
        };
        let request = serde_json::to_value(&request).unwrap_or(Value::Null);
        if request["status"] != "resolved" {
            return fail(format!(
                "Runtime request {request_id} on thread {thread_id} is not ready for response execution."
            ));
        }
        let capability = &request["responseCapability"];
        if capability["type"] != "live" || capability["providerSessionId"] != json!(session_id) {
            return fail(format!(
                "Runtime request {request_id} on thread {thread_id} is not resumable on provider session {session_id}."
            ));
        }
        let Some(session) = self.inner.sessions.get(session_id, thread_id).await else {
            return fail(format!(
                "Provider session {session_id} is not active for runtime request {request_id} on thread {thread_id}."
            ));
        };
        session.respond(answer).await.map_err(|error| {
            Failure::Execution(format!(
                "Failed to respond to runtime request {request_id} on thread {thread_id} via provider session {session_id}. {error}"
            ))
        })
    }
}

/// The text a provider reads for `message`, whose stored text is `text`. Codex reads long
/// messages of other threads itself; `opens_thread` keeps the thread's own task as it is.
pub(super) fn provider_text(
    message: &OrchestrationV2ConversationMessage,
    text: &str,
    codex: bool,
    opens_thread: bool,
) -> String {
    let referenced = if codex {
        prompt::with_message_references(message, opens_thread)
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let records = message
        .context
        .as_ref()
        .map_or(&[][..], |context| context.records.as_slice());
    let projected = prompt::project_composer_context(&referenced, records);
    prompt::with_sender_note(message, &projected).into_owned()
}

/// The follow-up a steer becomes when its turn is over.
fn follow_up(
    effect: &Effect,
    message: &OrchestrationV2ConversationMessage,
    run: &OrchestrationV2Run,
    after_ordinal: Option<u64>,
    selection: Option<ModelSelection>,
) -> Result<Value, Failure> {
    let stored = serde_json::to_value(message).map_err(|error| Error::StoredRecord {
        table: "message",
        cause: error.to_string(),
    })?;
    let mut command = json!({
        "type": "message.dispatch",
        "commandId": format!("command:steer-follow-up:{}", effect.id),
        "threadId": effect.thread_id,
        "messageId": message.id,
        "steerFollowUpOfRunId": run.id,
        "text": message.text,
        "attachments": message.attachments,
        "dispatchMode": { "type": "queue_after_active" },
    });
    if let Some(ordinal) = after_ordinal {
        command["steerFollowUpAfterRunOrdinal"] = ordinal.into();
    }
    if let Some(selection) = selection {
        command["modelSelection"] = json!(selection);
    }
    for key in [
        "context",
        "createdBy",
        "creationSource",
        "delegatedCompletion",
        "notification",
        "scheduledTaskId",
        "senderThreadId",
        "linkedSender",
    ] {
        if let Some(value) = stored.get(key).filter(|value| !value.is_null()) {
            command[key] = value.clone();
        }
    }
    Ok(command)
}

fn is_running<S: serde::Serialize>(status: &S) -> bool {
    serde_json::to_value(status).is_ok_and(|status| status == "running")
}

fn is_completed<S: serde::Serialize>(status: &S) -> bool {
    serde_json::to_value(status).is_ok_and(|status| status == "completed")
}
