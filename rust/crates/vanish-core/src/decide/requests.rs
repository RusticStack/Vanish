//! Approvals and questions a run waits on, and the cards an agent asks the user with: a secret, a
//! link to another machine, a move of the thread.

use std::fmt::Write as _;

use serde_json::Value;
use vanish_contracts::{
    ChatAttachment, DateTimeUtc, MessageId, ModelSelection, NodeId, OrchestrationV2Actor,
    OrchestrationV2Command, OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2CommandMessageDispatchDispatchModeSteerActive as SteerActive,
    OrchestrationV2CommandRuntimeRequestRespond as Respond, OrchestrationV2ConversationMessage,
    OrchestrationV2CreationSource, OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeStatus as NodeStatus,
    OrchestrationV2HandoffRequestStatus as HandoffStatus,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2LinkRequestStatus as LinkStatus,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind, OrchestrationV2ProviderFailure,
    OrchestrationV2ProviderFailureClass, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequest, OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2RuntimeRequestResponseCapabilityNotResumable as NotResumable,
    OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2SecretRequestStatus as SecretStatus, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemError, OrchestrationV2TurnItemHandoffRequest,
    OrchestrationV2TurnItemLinkRequest, OrchestrationV2TurnItemSecretRequest,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2TurnItemUserInputRequest,
    OrchestrationV2TurnItemUserMessage, OrchestrationV2UserInputQuestion,
    OrchestrationV2UserMessageInputIntent, ProviderApprovalDecision as ApprovalDecision,
    ProviderInteractionMode, ProviderThreadId, ProviderTurnId, ProviderUserInputAnswers, RunId,
    RuntimeMode, RuntimeRequestId, ThreadId, TurnItemId, UserInputAttachmentAnswerPayload,
    UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem as AnswerAttachment, lit,
};

use super::items::TurnItemExt as _;
use super::plan::invalid_id;
use super::queue::disabled_for_project;
use super::thread_change::{Change, missing_thread, queued_message};
use super::{PlanBuilder, delegation, messages, policy, thread_state};
use crate::ids;
use crate::model::{Command, EffectRequest, Error, EventBody, EventMeta, ServerCommand};
use crate::store::reads;

const DELIVERY_FAILED: &str = "T3 Code could not confirm that your answer reached the agent. If the run stays stuck, stop it and try again.";
const UNANSWERED: &str = "Answer each question before sending.";

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    match command {
        Command::Client(command) => match command.as_ref() {
            OrchestrationV2Command::RuntimeRequestRespond(command) => respond(plan, command),
            OrchestrationV2Command::ThreadUserInputDismiss(command) => {
                let request = stored_request(plan, &command.thread_id, &command.request_id)?;
                let refuse = |cause: &str| {
                    policy::refused(&command.command_id, "thread.user-input.dismiss", cause)
                };
                let Some(request) =
                    request.filter(|request| request.status == RequestStatus::Pending)
                else {
                    return Err(refuse("This question has already been answered."));
                };
                if !is_message_question(&request) {
                    return Err(refuse(
                        "This question needs an answer. Answer it or stop the turn.",
                    ));
                }
                cancel(plan, &command.command_id, &command.thread_id, &request.id)
            }
            _ => Ok(()),
        },
        Command::Server(server) => match server.as_ref() {
            ServerCommand::RuntimeRequestDeliveryFail {
                thread_id,
                request_id,
                ..
            } => record_delivery_failure(plan, command, thread_id, request_id),
            ServerCommand::SecretRequestRecord { .. } => record_secret(plan, command, server),
            ServerCommand::LinkRequestRecord { .. } => record_link(plan, command, server),
            ServerCommand::HandoffRequestRecord { .. } => record_handoff(plan, command, server),
            _ => Ok(()),
        },
    }
}

/// A question the agent asked without waiting: the answer reaches it as a message.
pub(super) fn is_message_question(request: &OrchestrationV2RuntimeRequest) -> bool {
    request.kind == RequestKind::UserInput
        && matches!(request.response_capability, Capability::Message(_))
}

/// The request an approval or question card belongs to.
pub(super) fn request_of(item: &OrchestrationV2TurnItem) -> Option<&RuntimeRequestId> {
    match item {
        OrchestrationV2TurnItem::ApprovalRequest(item) => Some(&item.request_id),
        OrchestrationV2TurnItem::UserInputRequest(item) => Some(&item.request_id),
        _ => None,
    }
}

/// Closes a request nobody can answer any more.
pub(super) fn cancel_request(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    mut request: OrchestrationV2RuntimeRequest,
    reason: &str,
) -> Result<(), Error> {
    request.status = RequestStatus::Cancelled;
    request.response_capability = Capability::NotResumable(NotResumable {
        r#type: lit::NotResumable,
        reason: reason.to_owned(),
    });
    request.resolved_at = Some(plan.decision().now);
    let meta = plan.meta(thread_id)?.node(&request.node_id);
    plan.push(meta, EventBody::RuntimeRequestUpdated(Box::new(request)));
    Ok(())
}

/// Answers a request with "cancel".
pub(super) fn cancel(
    plan: &mut PlanBuilder<'_>,
    command_id: &vanish_contracts::CommandId,
    thread_id: &ThreadId,
    request_id: &RuntimeRequestId,
) -> Result<(), Error> {
    respond(
        plan,
        &Respond {
            r#type: lit::RuntimeRequestRespond,
            command_id: command_id.clone(),
            thread_id: thread_id.clone(),
            request_id: request_id.clone(),
            decision: Some(ApprovalDecision::Cancel),
            feedback: None,
            answers: None,
            model_selection: None,
            attachments_by_question_id: None,
            created_by: None,
            creation_source: None,
            answered_by: None,
        },
    )
}

/// Closes the link cards that still wait for the user. Their agent stopped waiting long ago, so
/// nobody is woken: stopping, settling or archiving the thread means the user is done with it.
pub(super) fn close_pending_link_requests(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<(), Error> {
    for item in plan.decision().view.open_turn_items(thread_id)? {
        if let OrchestrationV2TurnItem::LinkRequest(item) = item
            && item.status == ItemStatus::Waiting
            && item.link_status == LinkStatus::Pending
        {
            cancel_link_card(plan, thread_id, *item)?;
        }
    }
    Ok(())
}

fn cancel_link_card(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    mut card: OrchestrationV2TurnItemLinkRequest,
) -> Result<(), Error> {
    let now = plan.decision().now;
    card.status = ItemStatus::Cancelled;
    card.link_status = LinkStatus::Cancelled;
    card.completed_at = Some(now);
    card.updated_at = now;
    let mut meta = plan.meta(thread_id)?;
    meta.run_id.clone_from(&card.run_id);
    meta.node_id.clone_from(&card.node_id);
    plan.push(
        meta,
        EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::LinkRequest(Box::new(
            card,
        )))),
    );
    Ok(())
}

fn stored_request(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    request_id: &RuntimeRequestId,
) -> Result<Option<OrchestrationV2RuntimeRequest>, Error> {
    let conn = plan.decision().view.conn();
    let mut statement = conn.prepare_cached(
        "SELECT 1 FROM records WHERE id = ?1 AND kind = 'request' AND thread_id = ?2",
    )?;
    if !statement.exists([request_id.as_str(), thread_id.as_str()])? {
        return Ok(None);
    }
    reads::runtime_request(conn, request_id)
}

// ---------------------------------------------------------------------------------------------
// Answers

/// What the answer to a request needs of the state.
struct Asked {
    request: OrchestrationV2RuntimeRequest,
    node: Option<OrchestrationV2ExecutionNode>,
    /// The approval or question card.
    item: Option<OrchestrationV2TurnItem>,
    /// The session that waits for a live answer.
    session: Option<OrchestrationV2ProviderSession>,
}

impl Asked {
    fn load(
        plan: &PlanBuilder<'_>,
        thread_id: &ThreadId,
        request: OrchestrationV2RuntimeRequest,
    ) -> Result<Self, Error> {
        let view = plan.decision().view;
        let node = reads::node(view.conn(), &request.node_id)?;
        let mut items = match node.as_ref().and_then(|node| node.run_id.as_ref()) {
            Some(run_id) => {
                let mut items = view.run_items_of_type(thread_id, run_id, "approval_request")?;
                items.extend(view.run_items_of_type(thread_id, run_id, "user_input_request")?);
                items
            }
            None => view.open_turn_items(thread_id)?,
        };
        items.retain(|item| {
            request_of(item) == Some(&request.id) && item.item_node_id() == Some(&request.node_id)
        });
        let session = match &request.response_capability {
            Capability::Live(live) => view
                .provider_sessions(thread_id)?
                .iter()
                .find(|session| session.id == live.provider_session_id)
                .cloned(),
            _ => None,
        };
        Ok(Self {
            request,
            node,
            item: items.into_iter().min_by_key(|item| item.item_ordinal()),
            session,
        })
    }

    fn questions(&self) -> Option<&OrchestrationV2TurnItemUserInputRequest> {
        match &self.item {
            Some(OrchestrationV2TurnItem::UserInputRequest(item)) => Some(item),
            _ => None,
        }
    }

    fn run_id(&self) -> Option<&RunId> {
        self.node.as_ref()?.run_id.as_ref()
    }

    /// Event fields of the waiting session's provider.
    fn of_session(&self, meta: EventMeta) -> EventMeta {
        match &self.session {
            Some(session) => meta
                .driver(&session.driver)
                .instance(&session.provider_instance_id),
            None => meta,
        }
    }
}

/// `runtime-request.respond`: the request, its node and card are closed at once; the provider
/// gets the answer by an effect, or, when nothing waits for it, as a message.
pub(super) fn respond(plan: &mut PlanBuilder<'_>, command: &Respond) -> Result<(), Error> {
    let thread_id = &command.thread_id;
    let refuse =
        |cause: String| policy::refused(&command.command_id, "runtime-request.respond", cause);
    let request = stored_request(plan, thread_id, &command.request_id)?.ok_or_else(|| {
        refuse(format!(
            "Runtime request {} was not found.",
            command.request_id
        ))
    })?;
    if request.status != RequestStatus::Pending {
        return Err(refuse(format!(
            "Runtime request {} is {}.",
            command.request_id,
            request.status.as_str()
        )));
    }
    let live = match &request.response_capability {
        Capability::NotResumable(capability) => return Err(refuse(capability.reason.clone())),
        Capability::Live(live) => Some(live.clone()),
        _ => None,
    };
    if let Some(feedback) = &command.feedback {
        let supported = live
            .as_ref()
            .is_some_and(|live| live.supports_feedback == Some(true));
        if !supported
            || request.kind == RequestKind::UserInput
            || command.decision != Some(ApprovalDecision::Decline)
            || feedback.trim().is_empty()
        {
            return Err(refuse(
                "Feedback requires a live approval that supports it and a decline decision."
                    .to_owned(),
            ));
        }
    }
    let asked = Asked::load(plan, thread_id, request)?;
    if live.is_some() {
        ensure_answer_within_modes(plan, command, asked.run_id())?;
    }
    if let Some(live) = &live
        && asked.session.is_none()
    {
        return Err(refuse(format!(
            "Provider session {} was not found.",
            live.provider_session_id
        )));
    }
    let answers = match &command.answers {
        Some(answers) if asked.request.kind == RequestKind::UserInput => {
            Some(plain_answers(answers).map_err(refuse)?)
        }
        answers => answers.clone(),
    };
    // Providers forward answer keys as they are, so a key that names no question is lost silently.
    if live.is_some()
        && let (Some(card), Some(answers)) = (asked.questions(), &answers)
        && let Some(unknown) = answers
            .keys()
            .find(|key| card.questions.iter().all(|question| question.id != **key))
    {
        return Err(refuse(format!(
            "No question has the id \"{unknown}\". Key each answer by a question id."
        )));
    }
    let cancelled = matches!(
        command.decision,
        Some(ApprovalDecision::Decline | ApprovalDecision::Cancel)
    );
    let mut answer_model = None;
    let replies = match (cancelled, &live, asked.questions()) {
        (true, ..) => Vec::new(),
        (false, Some(_), None) => Vec::new(),
        (false, Some(_), Some(card)) => card
            .questions
            .iter()
            .filter_map(|question| {
                let answer = answers.as_ref()?.get(&question.id)?;
                is_answer(answer).then(|| reply_text(question, answer))
            })
            .collect(),
        (false, None, card) => {
            let card = card
                .ok_or_else(|| refuse("The question for this request was not found.".to_owned()))?;
            answer_model = message_answer_model(plan, command)?;
            message_replies(command, card, answers.as_ref())
                .map_err(|cause| refuse(cause.to_owned()))?
        }
    };
    record_reply(plan, command, &asked, live.is_some(), &replies)?;
    close(plan, command, &asked, answers.as_ref(), cancelled)?;
    match live {
        None if cancelled => Ok(()),
        None => send_answer(plan, command, replies.join("\n\n"), answer_model),
        Some(live) => {
            if asked.request.kind == RequestKind::UserInput && !cancelled {
                unsnooze(plan, thread_id)?;
            }
            plan.push_effect(crate::model::PendingEffect {
                id: format!(
                    "effect:{}:runtime-request.respond:{}",
                    command.command_id, command.request_id
                ),
                command_id: command.command_id.clone(),
                thread_id: thread_id.clone(),
                request: EffectRequest::RuntimeRequestRespond {
                    provider_session_id: live.provider_session_id,
                    request_id: command.request_id.clone(),
                    decision: command.decision.clone(),
                    feedback: command.feedback.clone(),
                    answers,
                },
                available_at: None,
            });
            Ok(())
        }
    }
}

/// The answer goes into the turn that asked, which keeps the modes it started with.
fn ensure_answer_within_modes(
    plan: &PlanBuilder<'_>,
    command: &Respond,
    run_id: Option<&RunId>,
) -> Result<(), Error> {
    let decision = plan.decision();
    if decision.context.mode_limit.is_none() {
        return Ok(());
    }
    let thread_id = &command.thread_id;
    let mut modes = (RuntimeMode::FullAccess, ProviderInteractionMode::Default);
    if let Some(run_id) = run_id
        && let Some(run) = decision.view.run(thread_id, run_id)?
    {
        let attempts: Vec<OrchestrationV2RunAttempt> =
            decision.view.run_records(thread_id, "attempt", run_id)?;
        let started = attempts
            .into_iter()
            .find(|attempt| Some(&attempt.id) == run.active_attempt_id.as_ref())
            .and_then(|attempt| attempt.started_modes);
        if let Some(started) = started {
            modes = (started.runtime_mode, started.interaction_mode);
        }
    }
    policy::ensure_within_mode_limit(decision, &command.command_id, thread_id, &modes.0, &modes.1)
}

/// The model the answer starts its run with: a pick counts only while nothing runs or waits.
fn message_answer_model(
    plan: &PlanBuilder<'_>,
    command: &Respond,
) -> Result<Option<ModelSelection>, Error> {
    let decision = plan.decision();
    let change = Change::load(
        plan,
        command.command_id.clone(),
        "runtime-request.respond".to_owned(),
        &command.thread_id,
    )?;
    change.ensure_not_moved()?;
    let idle = decision.view.live_runs(&command.thread_id)?.is_empty();
    let model = command.model_selection.clone().filter(|_| idle);
    let instance = model
        .as_ref()
        .map_or(&change.thread.provider_instance_id, |model| {
            &model.instance_id
        });
    let facts = decision.facts;
    // Without settings of its own an instance is on or off as its driver is by default.
    let off_by_default = !facts.settings.provider_instances.contains_key(instance)
        && facts
            .providers
            .get(instance)
            .is_some_and(|provider| !provider.enabled);
    if off_by_default || disabled_for_project(&facts.settings, &change.thread.project_id, instance)
    {
        return Err(change.refuse("The provider for this project is disabled."));
    }
    Ok(model)
}

/// The lines of the message that carries the answers. An answer to every question is needed,
/// except to an optional one.
fn message_replies(
    command: &Respond,
    card: &OrchestrationV2TurnItemUserInputRequest,
    answers: Option<&ProviderUserInputAnswers>,
) -> Result<Vec<String>, &'static str> {
    let named = |id: &str| card.questions.iter().any(|question| question.id == id);
    if answers
        .into_iter()
        .flatten()
        .any(|(id, answer)| !named(id) && !is_answer(answer))
    {
        return Err(UNANSWERED);
    }
    let mut replies = Vec::with_capacity(card.questions.len());
    for question in &card.questions {
        let answer = answers.and_then(|answers| answers.get(&question.id));
        let nothing_selected = question.multi_select == Some(true)
            && question.required != Some(true)
            && answer.and_then(Value::as_array).is_some_and(Vec::is_empty);
        if nothing_selected {
            replies.push(format!("{}\nNone selected", question.question));
            continue;
        }
        if let Some(answer) = answer.filter(|answer| is_answer(answer)) {
            replies.push(reply_text(question, answer));
            continue;
        }
        // Clients send "" for a skipped optional question or an answer that is only a file.
        let has_files = command
            .attachments_by_question_id
            .as_ref()
            .and_then(|files| files.get(&question.id))
            .is_some_and(|files| !files.is_empty());
        if has_files {
            replies.push(question.question.clone());
        } else if question.required != Some(false) {
            return Err(UNANSWERED);
        }
    }
    if replies.is_empty() {
        return Err("Enter an answer before sending.");
    }
    Ok(replies)
}

/// Text that is not blank, or a list of such texts that is not empty.
fn is_answer(answer: &Value) -> bool {
    let is_text = |value: &Value| value.as_str().is_some_and(|text| !text.trim().is_empty());
    match answer {
        Value::Array(entries) => !entries.is_empty() && entries.iter().all(is_text),
        answer => is_text(answer),
    }
}

/// The question, then the labels of the chosen options or what was typed.
fn reply_text(question: &OrchestrationV2UserInputQuestion, answer: &Value) -> String {
    let label = |entry: &Value| {
        let entry = entry.as_str().unwrap_or_default();
        question
            .options
            .iter()
            .find(|option| option.value.as_deref() == Some(entry))
            .map_or(entry, |option| option.label.as_str())
            .to_owned()
    };
    let text = match answer {
        Value::Array(entries) => entries.iter().map(label).collect::<Vec<_>>().join(", "),
        answer => label(answer),
    };
    format!("{}\n{}", question.question, text.trim())
}

/// Takes the answers out of `{"answers": […]}`. The error names the first value that is neither
/// text, a list of texts nor that object, as the schema of today's server words it.
fn plain_answers(answers: &ProviderUserInputAnswers) -> Result<ProviderUserInputAnswers, String> {
    let at = |expected: &str, path: String| format!("{expected}\n  at {path}");
    let texts = |entries: &[Value], path: &str| match entries.iter().position(|e| !e.is_string()) {
        Some(index) => Err(at("Expected string", format!("{path}[{index}]"))),
        None => Ok(()),
    };
    let mut plain = ProviderUserInputAnswers::with_capacity(answers.len());
    for (id, answer) in answers {
        let mut path = String::new();
        let _ = write!(path, "[{}]", Value::String(id.clone()));
        let answer = match answer {
            Value::String(_) => answer.clone(),
            Value::Array(entries) => {
                texts(entries, &path)?;
                answer.clone()
            }
            Value::Object(fields) => {
                path.push_str("[\"answers\"]");
                match fields.get("answers") {
                    Some(Value::Array(entries)) => {
                        texts(entries, &path)?;
                        Value::Array(entries.clone())
                    }
                    Some(_) => return Err(at("Expected array", path)),
                    None => return Err(at("Missing key", path)),
                }
            }
            _ => return Err(at("Expected string | array | object", path)),
        };
        plain.insert(id.clone(), answer);
    }
    Ok(plain)
}

fn message_id(
    thread_id: &ThreadId,
    prefix: &str,
    request_id: &RuntimeRequestId,
) -> Result<MessageId, Error> {
    let id = format!("{prefix}:{request_id}");
    MessageId::new(id.as_str()).map_err(|_| invalid_id(thread_id, "message", &id))
}

/// The user's words as a message of the timeline, without a prompt for the agent: a live answer
/// reaches it by itself. Without a stamped sender the answer stays only on the question.
fn record_reply(
    plan: &mut PlanBuilder<'_>,
    command: &Respond,
    asked: &Asked,
    live: bool,
    replies: &[String],
) -> Result<(), Error> {
    let thread_id = &command.thread_id;
    let (id, text, created_by, creation_source) = if let Some(feedback) = &command.feedback {
        (
            message_id(thread_id, "approval-feedback", &command.request_id)?,
            feedback.clone(),
            OrchestrationV2Actor::User,
            OrchestrationV2CreationSource::Server,
        )
    } else if let Some(created_by) = &command.created_by
        && live
        && !replies.is_empty()
    {
        (
            message_id(thread_id, "async-answer", &command.request_id)?,
            replies.join("\n\n"),
            created_by.clone(),
            command
                .creation_source
                .clone()
                .unwrap_or(OrchestrationV2CreationSource::Server),
        )
    } else {
        return Ok(());
    };
    let now = plan.decision().now;
    let request = &asked.request;
    let run_id = asked.run_id().cloned();
    let mut meta = plan.meta(thread_id)?.node(&request.node_id);
    meta.run_id.clone_from(&run_id);
    plan.push(
        meta,
        EventBody::MessageUpdated(Box::new(OrchestrationV2ConversationMessage {
            notification: None,
            created_by: created_by.clone(),
            creation_source: creation_source.clone(),
            scheduled_task_id: None,
            follows_thread_selection: None,
            sender_thread_id: None,
            linked_sender: None,
            idle_compaction: None,
            workflow_script: None,
            id: id.clone(),
            thread_id: thread_id.clone(),
            run_id: run_id.clone(),
            node_id: Some(request.node_id.clone()),
            role: Role::User,
            text: text.clone(),
            context: None,
            attachments: Vec::new(),
            media_sizes: None,
            streaming: false,
            created_at: now,
            updated_at: now,
            delegated_completion: None,
        })),
    );
    let provider_thread_id = asked
        .item
        .as_ref()
        .and_then(|item| item.item_provider_thread_id())
        .or_else(|| asked.node.as_ref()?.provider_thread_id.as_ref())
        .cloned();
    let ordinal = plan.next_turn_item_ordinal(thread_id)?;
    let mut meta = plan.meta(thread_id)?.node(&request.node_id);
    meta.run_id.clone_from(&run_id);
    plan.push(
        meta,
        EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::UserMessage(Box::new(
            OrchestrationV2TurnItemUserMessage {
                deferred_work: None,
                tool_non_execution_kind: None,
                tool_surface: None,
                tool_icon: None,
                tool_source: None,
                id: ids::user_turn_item(&id),
                thread_id: thread_id.clone(),
                run_id,
                node_id: Some(request.node_id.clone()),
                provider_thread_id,
                provider_turn_id: request.provider_turn_id.clone(),
                native_item_ref: None,
                parent_item_id: None,
                ordinal,
                status: ItemStatus::Completed,
                title: None,
                started_at: Some(now),
                completed_at: Some(now),
                updated_at: now,
                created_by,
                creation_source,
                r#type: lit::UserMessage,
                message_id: id,
                scheduled_task_id: None,
                sender_thread_id: None,
                linked_sender: None,
                idle_compaction: None,
                workflow_script: None,
                fresh_context: None,
                input_intent: OrchestrationV2UserMessageInputIntent::Steer,
                text,
                text_omitted: None,
                context: None,
                attachments: Vec::new(),
                model_switch: None,
            },
        )))),
    );
    Ok(())
}

/// Records the answer on the request, its node and its card.
fn close(
    plan: &mut PlanBuilder<'_>,
    command: &Respond,
    asked: &Asked,
    answers: Option<&ProviderUserInputAnswers>,
    cancelled: bool,
) -> Result<(), Error> {
    let thread_id = &command.thread_id;
    let now = plan.decision().now;
    let mut request = asked.request.clone();
    request.status = RequestStatus::Resolved;
    request.resolved_at = Some(now);
    request.decision = command.decision.clone().or(request.decision);
    request.feedback = command.feedback.clone().or(request.feedback);
    request.answers = answers.cloned().or(request.answers);
    let mut meta = asked
        .of_session(plan.meta(thread_id)?)
        .node(&request.node_id);
    meta.run_id = asked.run_id().cloned();
    plan.push(meta, EventBody::RuntimeRequestUpdated(Box::new(request)));
    if let Some(node) = &asked.node {
        let mut node = node.clone();
        node.status = if cancelled {
            NodeStatus::Cancelled
        } else {
            NodeStatus::Completed
        };
        node.completed_at = Some(now);
        let mut meta = asked.of_session(plan.meta(thread_id)?).node(&node.id);
        meta.run_id.clone_from(&node.run_id);
        plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    }
    let Some(mut item) = asked.item.clone() else {
        return Ok(());
    };
    if let OrchestrationV2TurnItem::UserInputRequest(card) = &mut item
        && let Some(answers) = answers
    {
        card.question_answer = Some(UserInputAttachmentAnswerPayload {
            request_id: command.request_id.to_string(),
            question_text_by_id: Some(
                card.questions
                    .iter()
                    .map(|question| (question.id.clone(), question.question.clone()))
                    .collect(),
            ),
            answers: answers.clone(),
            attachments_by_question_id: command
                .attachments_by_question_id
                .clone()
                .unwrap_or_default(),
        });
        card.answered_by = command.answered_by.clone().or(card.answered_by.take());
    }
    item.settle(
        if cancelled {
            ItemStatus::Cancelled
        } else {
            ItemStatus::Completed
        },
        Some(now),
        now,
    );
    let mut meta = asked.of_session(plan.meta(thread_id)?);
    meta.run_id = item.item_run_id().cloned();
    meta.node_id = item.item_node_id().cloned();
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    Ok(())
}

/// Sends the answers to an agent that did not wait: into the running turn when that takes a
/// steer, else after it.
fn send_answer(
    plan: &mut PlanBuilder<'_>,
    command: &Respond,
    text: String,
    model_selection: Option<ModelSelection>,
) -> Result<(), Error> {
    let thread_id = &command.thread_id;
    let id = message_id(thread_id, "async-answer", &command.request_id)?;
    let mut message = queued_message(&command.command_id, thread_id, id, text);
    message.created_by = OrchestrationV2Actor::User;
    // A person's answer keeps their client, so that it counts like a typed reply.
    if command.created_by == Some(OrchestrationV2Actor::User)
        && let Some(source) = &command.creation_source
    {
        message.creation_source = source.clone();
    }
    message.attachments = command
        .attachments_by_question_id
        .iter()
        .flatten()
        .flat_map(|(_, files)| files)
        .map(|file| match file {
            AnswerAttachment::Image(file) => ChatAttachment::Image(file.clone()),
            AnswerAttachment::File(file) => ChatAttachment::File(file.clone()),
        })
        .collect();
    message.model_selection = model_selection;
    if let Some(run_id) = steerable_run(plan, thread_id)? {
        message.dispatch_mode = DispatchMode::SteerActive(SteerActive {
            r#type: lit::SteerActive,
            target_run_id: run_id,
        });
    }
    messages::send(plan, &message, true)?;
    delegation::record_followup(plan, &message)
}

/// The running run, when its turn runs in an open session that takes steers.
fn steerable_run(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<Option<RunId>, Error> {
    let decision = plan.decision();
    let runs = decision.view.live_runs(thread_id)?;
    let Some(run) = runs
        .iter()
        .filter(|run| run.status == RunStatus::Running)
        .min_by_key(|run| run.ordinal)
    else {
        return Ok(None);
    };
    let Some(provider_thread_id) = &run.provider_thread_id else {
        return Ok(None);
    };
    let turns: Vec<OrchestrationV2ProviderTurn> =
        decision
            .view
            .run_records(thread_id, "provider_turn", &run.id)?;
    let running = turns.iter().any(|turn| {
        turn.provider_thread_id == *provider_thread_id
            && turn.run_attempt_id == run.active_attempt_id
            && Some(&turn.node_id) == run.root_node_id.as_ref()
            && turn.status == TurnStatus::Running
    });
    if !running {
        return Ok(None);
    }
    let session_id = reads::provider_thread(decision.view.conn(), provider_thread_id)?
        .and_then(|thread| thread.provider_session_id);
    let steers = session_id
        .and_then(|id| decision.facts.sessions.get(&id))
        .is_some_and(|open| {
            open.provider_session
                .capabilities
                .turns
                .supports_active_steering
        });
    Ok(steers.then(|| run.id.clone()))
}

/// The answer of the user brings a snoozed thread back.
fn unsnooze(plan: &mut PlanBuilder<'_>, thread_id: &ThreadId) -> Result<(), Error> {
    let Some(thread) = plan.thread(thread_id)? else {
        return Ok(());
    };
    if thread.snoozed_until.flatten().is_none() {
        return Ok(());
    }
    let mut thread = (*thread).clone();
    thread.snoozed_until = Some(None);
    thread.snoozed_at = Some(None);
    thread.updated_at = plan.decision().now;
    let meta = plan.meta(thread_id)?.instance(&thread.provider_instance_id);
    plan.push(
        meta,
        EventBody::Thread(ThreadEvent::ThreadUnsnoozed, Box::new(thread)),
    );
    Ok(())
}

/// `runtime-request.delivery.fail`: the request was closed before the delivery, and a failed one
/// cannot tell whether the provider still waits. So the answer stays, and the timeline shows the
/// failure instead of a run that waits with no question.
fn record_delivery_failure(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    thread_id: &ThreadId,
    request_id: &RuntimeRequestId,
) -> Result<(), Error> {
    let thread = plan
        .thread(thread_id)?
        .ok_or_else(|| refuse(command, policy::thread_not_found(thread_id).to_string()))?;
    if thread.deleted_at.is_some() {
        return Ok(());
    }
    let Some(request) = stored_request(plan, thread_id, request_id)? else {
        return Ok(());
    };
    let Some(node) = reads::node(plan.decision().view.conn(), &request.node_id)? else {
        return Ok(());
    };
    let now = plan.decision().now;
    let id = format!("turn-item:runtime-request-delivery-failure:{request_id}");
    let item = OrchestrationV2TurnItemError {
        deferred_work: None,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id: TurnItemId::new(id.as_str()).map_err(|_| invalid_id(thread_id, "turn item", &id))?,
        thread_id: thread_id.clone(),
        run_id: node.run_id.clone(),
        node_id: Some(node.id.clone()),
        provider_thread_id: node.provider_thread_id.clone(),
        provider_turn_id: node.provider_turn_id.clone(),
        native_item_ref: None,
        parent_item_id: None,
        ordinal: plan.next_turn_item_ordinal(thread_id)?,
        status: ItemStatus::Failed,
        title: Some("Answer delivery not confirmed".to_owned()),
        started_at: Some(now),
        completed_at: Some(now),
        updated_at: now,
        r#type: lit::Error,
        failure: OrchestrationV2ProviderFailure {
            class: OrchestrationV2ProviderFailureClass::TransportError,
            message: DELIVERY_FAILED.to_owned(),
            code: None,
            retryable: None,
            reset_at: None,
            verification_url: None,
        },
        retry: None,
    };
    let mut meta = plan
        .meta(thread_id)?
        .node(&node.id)
        .instance(&thread.provider_instance_id);
    meta.run_id.clone_from(&node.run_id);
    plan.push(
        meta,
        EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::Error(Box::new(item)))),
    );
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Cards an agent asks the user with

/// Where a card sits. An update keeps where it was asked, also after the run restarted.
struct Place {
    node_id: Option<NodeId>,
    provider_thread_id: Option<ProviderThreadId>,
    provider_turn_id: Option<ProviderTurnId>,
    ordinal: u64,
    started_at: Option<DateTimeUtc>,
}

impl Place {
    fn of(
        plan: &PlanBuilder<'_>,
        thread_id: &ThreadId,
        run: &OrchestrationV2Run,
        node_id: &NodeId,
        existing: Option<&OrchestrationV2TurnItem>,
    ) -> Result<Self, Error> {
        Ok(match existing {
            Some(card) => Self {
                node_id: card.item_node_id().or(Some(node_id)).cloned(),
                provider_thread_id: card.item_provider_thread_id().cloned(),
                provider_turn_id: card.item_provider_turn_id().cloned(),
                ordinal: card.item_ordinal(),
                started_at: card.item_started_at().or(Some(plan.decision().now)),
            },
            None => Self {
                node_id: Some(node_id.clone()),
                provider_thread_id: run.provider_thread_id.clone(),
                provider_turn_id: delegation::provider_turn_id(plan, thread_id, run)?,
                ordinal: plan.next_turn_item_ordinal(thread_id)?,
                started_at: Some(plan.decision().now),
            },
        })
    }
}

fn push_card(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run: &OrchestrationV2Run,
    card: OrchestrationV2TurnItem,
) -> Result<(), Error> {
    let mut meta = plan
        .meta(thread_id)?
        .run(&run.id)
        .instance(&run.provider_instance_id);
    meta.node_id = card.item_node_id().cloned();
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(card)));
    Ok(())
}

fn refuse(command: &Command, cause: String) -> Error {
    policy::refused(command.command_id(), &command.type_name(), cause)
}

/// The run of a card and the card as it is stored. Only a new card needs its run's current root:
/// a steer restarts the run under a new root, and a card asked before it must still close.
fn asked_card(
    plan: &PlanBuilder<'_>,
    command: &Command,
    (thread_id, run_id, node_id, item_id): (&ThreadId, &RunId, &NodeId, &TurnItemId),
    (kind, name): (&str, &str),
) -> Result<(OrchestrationV2Run, Option<OrchestrationV2TurnItem>), Error> {
    let view = plan.decision().view;
    let run = view
        .run(thread_id, run_id)?
        .ok_or_else(|| refuse(command, format!("Run {run_id} was not found.")))?;
    let Some(card) = view.turn_item(item_id)? else {
        if run.root_node_id.as_ref() != Some(node_id) {
            return Err(refuse(
                command,
                format!("Node {node_id} is not the root of run {run_id}."),
            ));
        }
        return Ok((run, None));
    };
    if card.item_type() != kind {
        return Err(refuse(
            command,
            format!("Turn item {item_id} is not a {name}."),
        ));
    }
    if card.item_run_id() != Some(run_id) {
        let mut name = name.to_owned();
        name[..1].make_ascii_uppercase();
        return Err(refuse(
            command,
            format!("{name} {item_id} belongs to another run."),
        ));
    }
    Ok((run, Some(card)))
}

fn record_secret(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    record: &ServerCommand,
) -> Result<(), Error> {
    let ServerCommand::SecretRequestRecord {
        thread_id,
        run_id,
        node_id,
        turn_item_id,
        label,
        reason,
        url,
        placeholder,
        delivery,
        fields,
        secret_status,
        ..
    } = record
    else {
        return Ok(());
    };
    let (run, existing) = asked_card(
        plan,
        command,
        (thread_id, run_id, node_id, turn_item_id),
        ("secret_request", "secret request"),
    )?;
    let pending = *secret_status == SecretStatus::Pending;
    // A request is answered once, and a retry finds its card as it was asked.
    if let Some(OrchestrationV2TurnItem::SecretRequest(card)) = &existing
        && (pending || card.secret_status != SecretStatus::Pending)
    {
        let card = OrchestrationV2TurnItem::SecretRequest(card.clone());
        return push_card(plan, thread_id, &run, card);
    }
    let now = plan.decision().now;
    let place = Place::of(plan, thread_id, &run, node_id, existing.as_ref())?;
    let card = OrchestrationV2TurnItemSecretRequest {
        deferred_work: None,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id: turn_item_id.clone(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: place.node_id,
        provider_thread_id: place.provider_thread_id,
        provider_turn_id: place.provider_turn_id,
        native_item_ref: None,
        parent_item_id: None,
        ordinal: place.ordinal,
        status: match secret_status {
            SecretStatus::Pending => ItemStatus::Waiting,
            SecretStatus::Saved => ItemStatus::Completed,
            _ => ItemStatus::Cancelled,
        },
        title: Some(label.clone()),
        started_at: place.started_at,
        completed_at: (!pending).then_some(now),
        updated_at: now,
        r#type: lit::SecretRequest,
        label: label.clone(),
        reason: reason.clone(),
        url: url.clone(),
        placeholder: placeholder.clone(),
        delivery: *delivery,
        fields: fields.clone(),
        secret_status: secret_status.clone(),
    };
    if *secret_status == SecretStatus::Saved {
        unsnooze(plan, thread_id)?;
    }
    push_card(
        plan,
        thread_id,
        &run,
        OrchestrationV2TurnItem::SecretRequest(Box::new(card)),
    )
}

/// The card for a move an agent asked the user to make.
fn record_handoff(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    record: &ServerCommand,
) -> Result<(), Error> {
    let ServerCommand::HandoffRequestRecord {
        thread_id,
        run_id,
        node_id,
        turn_item_id,
        environment_id,
        label,
        project_id,
        continuation_prompt,
        handoff_status,
        accepted_environment_id,
        accepted_label,
        ..
    } = record
    else {
        return Ok(());
    };
    if plan.thread(thread_id)?.is_none() {
        return Err(missing_thread(thread_id));
    }
    let view = plan.decision().view;
    let existing = view.turn_item(turn_item_id)?;
    let status = match &existing {
        Some(OrchestrationV2TurnItem::HandoffRequest(card))
            if card.run_id.as_ref() == Some(run_id) =>
        {
            Some(&card.handoff_status)
        }
        Some(_) => {
            return Err(refuse(
                command,
                format!("Turn item {turn_item_id} is not a move request of run {run_id}."),
            ));
        }
        None => None,
    };
    // An answered card stays answered, so a late close cannot reopen or relabel it.
    if status.is_some_and(|status| *status != HandoffStatus::Pending) {
        if *handoff_status == HandoffStatus::Declined {
            return Err(refuse(
                command,
                "This request to move the thread was already answered.".to_owned(),
            ));
        }
        return Ok(());
    }
    let pending = *handoff_status == HandoffStatus::Pending;
    if existing.is_some() && pending {
        return Ok(());
    }
    let run = view
        .run(thread_id, run_id)?
        .ok_or_else(|| refuse(command, format!("Run {run_id} does not exist.")))?;
    if existing.is_none() && run.root_node_id.as_ref() != Some(node_id) {
        return Err(refuse(
            command,
            format!("Node {node_id} is not the root of run {run_id}."),
        ));
    }
    let now = plan.decision().now;
    let place = Place::of(plan, thread_id, &run, node_id, existing.as_ref())?;
    let card = OrchestrationV2TurnItemHandoffRequest {
        deferred_work: None,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id: turn_item_id.clone(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: place.node_id,
        provider_thread_id: place
            .provider_thread_id
            .or_else(|| run.provider_thread_id.clone()),
        provider_turn_id: place.provider_turn_id,
        native_item_ref: None,
        parent_item_id: None,
        ordinal: place.ordinal,
        status: match handoff_status {
            HandoffStatus::Pending => ItemStatus::Waiting,
            HandoffStatus::Accepted => ItemStatus::Completed,
            _ => ItemStatus::Cancelled,
        },
        title: Some("Move this thread".to_owned()),
        started_at: place.started_at,
        completed_at: (!pending).then_some(now),
        updated_at: now,
        r#type: lit::HandoffRequest,
        environment_id: environment_id.clone(),
        label: label.clone(),
        project_id: project_id.clone(),
        continuation_prompt: continuation_prompt.clone(),
        handoff_status: handoff_status.clone(),
        accepted_environment_id: accepted_environment_id.clone(),
        accepted_label: accepted_label.clone(),
        accepted_handoff_id: None,
        failure: None,
    };
    push_card(
        plan,
        thread_id,
        &run,
        OrchestrationV2TurnItem::HandoffRequest(Box::new(card)),
    )
}

/// The card for a link an agent asked the user to make. The pairing code goes straight to the
/// link and never through here.
fn record_link(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    record: &ServerCommand,
) -> Result<(), Error> {
    let ServerCommand::LinkRequestRecord {
        thread_id,
        run_id,
        node_id,
        turn_item_id,
        url,
        reason,
        environment_id,
        label,
        hint,
        requested_access,
        link_status,
        linked_environment_id,
        linked_label,
        linked_access,
        failure,
        answering_turn_item_ids,
        wake,
        ..
    } = record
    else {
        return Ok(());
    };
    let view = plan.decision().view;
    let (run, existing) = asked_card(
        plan,
        command,
        (thread_id, run_id, node_id, turn_item_id),
        ("link_request", "link request"),
    )?;
    // An answer may land long after the run ended, and the link it reports is already made.
    if existing.is_none()
        && (!thread_state::is_active_run(&run) || view.stop_reached(thread_id, run_id)?)
    {
        return Err(refuse(command, format!("Run {run_id} is not active.")));
    }
    let pending = *link_status == LinkStatus::Pending;
    if let Some(OrchestrationV2TurnItem::LinkRequest(card)) = &existing
        && (pending || card.link_status != LinkStatus::Pending)
    {
        let card = OrchestrationV2TurnItem::LinkRequest(card.clone());
        return push_card(plan, thread_id, &run, card);
    }
    let now = plan.decision().now;
    let place = Place::of(plan, thread_id, &run, node_id, existing.as_ref())?;
    let ordinal = place.ordinal;
    let card = OrchestrationV2TurnItemLinkRequest {
        deferred_work: None,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id: turn_item_id.clone(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: place.node_id,
        provider_thread_id: place.provider_thread_id,
        provider_turn_id: place.provider_turn_id,
        native_item_ref: None,
        parent_item_id: None,
        ordinal,
        status: match link_status {
            LinkStatus::Pending => ItemStatus::Waiting,
            LinkStatus::Linked => ItemStatus::Completed,
            LinkStatus::Failed => ItemStatus::Failed,
            _ => ItemStatus::Cancelled,
        },
        title: Some(
            label
                .as_ref()
                .or(url.as_ref())
                .map_or("Link an environment", String::as_str)
                .to_owned(),
        ),
        started_at: place.started_at,
        completed_at: (!pending).then_some(now),
        updated_at: now,
        r#type: lit::LinkRequest,
        url: url.clone(),
        reason: reason.clone(),
        environment_id: environment_id.clone(),
        label: label.clone(),
        hint: hint.clone(),
        requested_access: requested_access.clone(),
        link_status: link_status.clone(),
        linked_environment_id: linked_environment_id.clone(),
        linked_label: linked_label.clone(),
        linked_access: linked_access.clone(),
        failure: failure.clone(),
    };
    let linked = *link_status == LinkStatus::Linked;
    if linked {
        unsnooze(plan, thread_id)?;
    }
    push_card(
        plan,
        thread_id,
        &run,
        OrchestrationV2TurnItem::LinkRequest(Box::new(card.clone())),
    )?;
    if linked {
        // The link answers the older cards that asked for the same machine and access. They end
        // without waking anyone: the agent hears of this link. A card that is being answered
        // stays open for its own answer to end.
        let answering = answering_turn_item_ids.as_deref().unwrap_or_default();
        for item in view.open_turn_items(thread_id)? {
            if let OrchestrationV2TurnItem::LinkRequest(older) = item
                && older.link_status == LinkStatus::Pending
                && older.ordinal < ordinal
                && !answering.contains(&older.id)
                && asked_for_linked_machine(&older, &card)
            {
                cancel_link_card(plan, thread_id, *older)?;
            }
        }
    }
    // The agent asked without waiting, so the answer that closes the card reaches it as a
    // notification. A closed thread is never woken.
    let Some(wake) = wake else {
        return Ok(());
    };
    let open = plan
        .thread(thread_id)?
        .is_some_and(|thread| thread.archived_at.is_none() && thread.deleted_at.is_none());
    if !open {
        return Ok(());
    }
    let mut message = queued_message(
        command.command_id(),
        thread_id,
        wake.message_id.clone(),
        wake.text.clone(),
    );
    let mut notification = wake.notification.clone();
    notification.source_run_id = Some(run.id);
    message.notification = Some(notification);
    messages::send(plan, &message, false)
}

fn asked_for_linked_machine(
    older: &OrchestrationV2TurnItemLinkRequest,
    linked: &OrchestrationV2TurnItemLinkRequest,
) -> bool {
    if older.requested_access != linked.requested_access {
        return false;
    }
    if older.environment_id.is_some() {
        return older.environment_id == linked.linked_environment_id;
    }
    if older.url.is_some() {
        return older.url == linked.url;
    }
    let normal = |text: &Option<String>| {
        text.as_deref()
            .map(|text| text.trim().to_lowercase())
            .unwrap_or_default()
    };
    let hint = normal(&older.hint);
    !hint.is_empty() && hint == normal(&linked.hint) && hint == normal(&linked.linked_label)
}
