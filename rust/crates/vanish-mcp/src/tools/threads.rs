//! What an agent does with a chat: write to it, wait, stop its turn, sort it, change its model,
//! answer its questions and order its queue (`toolkits/thread`, `OrchestratorMcpService.ts`,
//! `ThreadMetadataMcpService.ts`).

use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value, json};
use vanish_contracts::{
    ModelSelection, OrchestrationV2Actor as Actor,
    OrchestrationV2AppThreadForkedFrom as ForkedFrom, OrchestrationV2CreationSource as Source,
    OrchestrationV2DomainEvent as Event,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind, OrchestrationV2Run as Run,
    OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2ThreadReference as Reference,
    OrchestrationV2ThreadShell as Shell, OrchestrationV2TurnItem as Item,
    OrchestrationV2UserInputQuestion as Question, OrchestratorMcpFailureCode as Code,
    OrchestratorMcpThreadInterruptInput, OrchestratorMcpThreadInterruptResult,
    OrchestratorMcpThreadInterruptResultStatus as InterruptStatus, OrchestratorMcpThreadSendInput,
    OrchestratorMcpThreadSendInputMode as Mode, OrchestratorMcpThreadSendResult,
    OrchestratorMcpThreadSendResultDelivery as DeliveryName, OrchestratorMcpThreadStatus,
    OrchestratorMcpThreadWaitInput, OrchestratorMcpThreadWaitResult,
    OrchestratorMcpThreadWaitResultResultRun, RunId, RuntimeRequestId, ThreadGroup, ThreadId,
    ThreadMetadataMcpAction as MetadataAction, ThreadMetadataMcpUpdateInput,
    ThreadMetadataMcpUpdateResult, ThreadTitleRegeneration,
};
use vanish_core::decide::View;
use vanish_core::decide::queue::queued_runs_in_delivery_order;
use vanish_core::model::{Command, DispatchResult, Error};
use vanish_core::store::reads;
use vanish_core::threads::{
    Delivery, Interrupt, Interrupted, Send, SendMode, Settled, StopTasks, ThreadError, Threads,
    Wait, run_outcome,
};

use super::tasks::{RUNNING_NEXT, stop_reason};
use crate::caller::{Call, command, is_native_subagent};
use crate::error::{Failure, ToolError, above_limit, dispatch_failure, told};
use crate::host::Fresh;
use crate::ids::new_command;
use crate::modes::refuse_agent_mode;
use crate::pins::top_key;
use crate::providers::all_descriptors;
use crate::text::{first_line, prefix};

const DEFAULT_WAIT: f64 = 30_000.0;
const MAX_WAIT: f64 = 45_000.0;
/// A snooze without an end.
const FOREVER: &str = "9999-12-31T23:59:59.000Z";
const QUEUE_PAGE: usize = 20;
const LISTED_CHARS: usize = 1000;
const READ_CHARS: usize = 16_000;

type Answer = Result<Value, ToolError>;

/// Tells `null`, which counts as given, from a field that is absent.
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}

fn required<T>(value: Option<T>, name: &str) -> Result<T, Failure> {
    value.ok_or_else(|| Failure::invalid(format!("This action needs `{name}`.")))
}

fn refused(error: ThreadError) -> Failure {
    match error {
        ThreadError::Core(error) => dispatch_failure(error),
        error => error.into(),
    }
}

/// A refused command, with the chat and what was tried.
fn failed(what: &str, error: Error) -> Failure {
    if matches!(error, Error::ThreadAboveModeLimit { .. }) {
        return error.into();
    }
    Failure::new(
        Code::OrchestrationError,
        format!("{what}: {}", told(&error)),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConfigureInput {
    thread_id: Option<ThreadId>,
    model_selection: Option<ModelSelection>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TransferAction {
    Fork,
    MergeBack,
    Status,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TransferInput {
    action: TransferAction,
    thread_id: Option<ThreadId>,
    source_point: Option<Value>,
    target_thread_id: Option<ThreadId>,
    title: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct OrganizeInput {
    thread_id: Option<ThreadId>,
    action: String,
    snoozed_until: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct GroupInput {
    thread_id: Option<ThreadId>,
    action: String,
    group: Option<ThreadGroup>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RequestAction {
    List,
    Read,
    Respond,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RequestInput {
    action: RequestAction,
    thread_id: Option<ThreadId>,
    request_id: Option<RuntimeRequestId>,
    answers: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum QueueAction {
    List,
    Read,
    Edit,
    Cancel,
    Reorder,
    PromoteToSteer,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct QueueInput {
    action: QueueAction,
    thread_id: Option<ThreadId>,
    queued_run_id: Option<RunId>,
    text: Option<String>,
    #[serde(default, deserialize_with = "given")]
    before_run_id: Option<Option<RunId>>,
    target_run_id: Option<RunId>,
    cursor: Option<usize>,
    limit: Option<usize>,
}

/// Some programs wrap a question's id in quotes of its own. Such a key is unwrapped when that
/// names exactly one question the answers do not name already.
fn answers_by_question(answers: Map<String, Value>, questions: &[Question]) -> Map<String, Value> {
    let known = |id: &str| questions.iter().any(|question| question.id.as_str() == id);
    let unwrapped = |key: &str| {
        let inner = key.strip_prefix('"')?.strip_suffix('"')?;
        let target = serde_json::from_str::<String>(key)
            .ok()
            .filter(|id| known(id))
            .or_else(|| known(inner).then(|| inner.to_owned()))?;
        (!known(key) && !answers.contains_key(&target)).then_some(target)
    };
    let targets: Vec<Option<String>> = answers.keys().map(|key| unwrapped(key)).collect();
    let mut wanted: HashMap<&str, usize> = HashMap::new();
    for target in targets.iter().flatten() {
        *wanted.entry(target).or_default() += 1;
    }
    let names: Vec<Option<String>> = targets
        .iter()
        .map(|target| {
            target
                .clone()
                .filter(|target| wanted.get(target.as_str()) == Some(&1))
        })
        .collect();
    answers
        .into_iter()
        .zip(names)
        .map(|((key, answer), name)| (name.unwrap_or(key), answer))
        .collect()
}

fn queue_entry(run: &RunId, text: &str, limit: usize) -> Value {
    let units = text.chars().take(limit).map(char::len_utf16).sum();
    let kept = prefix(text, units);
    json!({ "queuedRunId": run, "text": kept, "truncated": kept.len() < text.len() })
}

/// A message that signs an account out when its turn starts.
fn signs_out(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case("/logout")
}

fn wait_time(asked: Option<f64>) -> Result<Duration, Failure> {
    let asked = asked.unwrap_or(DEFAULT_WAIT);
    if !asked.is_finite() || asked < 1.0 {
        return Err(Failure::invalid(format!(
            "timeoutMs ({asked}) must be between 1 and {MAX_WAIT} ms for vanish_thread_wait (default {DEFAULT_WAIT})."
        )));
    }
    if asked > MAX_WAIT {
        return Err(Failure::invalid(format!(
            "timeoutMs ({asked}) exceeds the {MAX_WAIT} ms maximum for vanish_thread_wait. Pass timeoutMs <= {MAX_WAIT} (default {DEFAULT_WAIT}) and call again on timeout."
        )));
    }
    Ok(Duration::from_secs_f64(asked / 1000.0))
}

/// The run a stop interrupted, by the stop's own events: a repeated call names the same run even
/// when another has started since. Runs that were only taken from the queue do not count.
fn interrupted_run(stopped: &DispatchResult) -> Option<RunId> {
    stopped
        .stored_events
        .iter()
        .find_map(|stored| match &stored.event {
            Event::RunUpdated(event) if event.payload.status == RunStatus::Interrupted => {
                Some(event.payload.id.clone())
            }
            Event::TurnItemUpdated(event) => match &event.payload {
                Item::RunInterruptRequest(item) if item.provider_turn_id.is_some() => {
                    item.run_id.clone()
                }
                _ => None,
            },
            _ => None,
        })
}

impl Call<'_> {
    fn reference(&self) -> Reference {
        Reference {
            thread_id: self.thread_id().clone(),
        }
    }

    /// The chat a tool must name.
    async fn named(&self, id: &ThreadId) -> Result<Shell, Failure> {
        match self.shell(id).await? {
            Some(shell) => Ok(shell),
            None => Err(self
                .not_found(id, &format!("Thread {id} was not found."))
                .await),
        }
    }

    /// The chat a tool changes, the calling one by default, and the way to change it.
    async fn changes(&self, id: Option<&ThreadId>) -> Result<(Shell, Threads), Failure> {
        let id = id.unwrap_or(self.thread_id());
        let (_, threads) = self.acts_on(&[id]).await?;
        Ok((self.target(Some(id)).await?, threads))
    }

    async fn send_command(&self, threads: &Threads, body: Value) -> Answer {
        let sent = threads.dispatch(command(body)?).await;
        Ok(json!({ "sequence": sent.map_err(dispatch_failure)?.sequence }))
    }

    pub(super) async fn update_thread(
        &self,
        input: ThreadMetadataMcpUpdateInput,
    ) -> Result<ThreadMetadataMcpUpdateResult, ToolError> {
        if (input.action == MetadataAction::Rename) != input.title.is_some() {
            return Err(ToolError::Arguments(format!(
                "Invalid parameters for tool '{}': rename requires title; regenerate_title does not accept one.",
                self.tool.name
            )));
        }
        let id = input.thread_id.as_ref().unwrap_or(self.thread_id());
        let (_, threads) = self.acts_on(&[id]).await?;
        self.named(id).await?;
        let keys = self.keys(input.client_request_id.as_deref());
        let command_id = keys.metadata(id, input.action.as_str())?;
        let mut body = json!({
            "type": "thread.metadata.update",
            "commandId": command_id,
            "threadId": id,
        });
        match input.title.as_deref() {
            Some(title) => body["title"] = first_line(Some(title)).unwrap_or(title).into(),
            None => body["regenerateTitle"] = true.into(),
        }
        let sent = threads.dispatch(command(body)?).await.map_err(|error| {
            if matches!(error, Error::ThreadAboveModeLimit { .. }) {
                return error.into();
            }
            Failure::new(
                Code::OrchestrationError,
                format!("Unable to {} for thread {id}: {error}", input.action),
            )
        })?;
        let changed = sent
            .stored_events
            .iter()
            .find_map(|stored| match &stored.event {
                Event::ThreadMetadataUpdated(event) => Some(event.payload.clone()),
                _ => None,
            });
        // The events of a repeated command may be gone; the chat still tells its title.
        let thread = match changed {
            Some(thread) => Some(thread),
            None => {
                let id = id.clone();
                self.read(move |conn| reads::thread(conn, &id)).await?
            }
        };
        let Some(thread) = thread else {
            return Err(Failure::new(
                Code::OrchestrationError,
                format!("Thread {id} metadata update completed without a resultant state."),
            )
            .into());
        };
        Ok(ThreadMetadataMcpUpdateResult {
            thread_id: thread.id,
            action: input.action,
            command_id,
            sequence: sent.sequence,
            title: thread.title,
            title_regeneration: thread.title_regeneration.flatten().map(|running| {
                ThreadTitleRegeneration {
                    request_id: running.request_id,
                    started_at: running.started_at.to_string(),
                }
            }),
            linked_pull_request: thread.linked_pull_request.flatten(),
            updated_at: thread.updated_at.to_string(),
        })
    }

    pub(super) async fn send_message(
        &self,
        input: OrchestratorMcpThreadSendInput,
    ) -> Result<OrchestratorMcpThreadSendResult, Failure> {
        let id = &input.thread_id;
        let (_, threads) = self.acts_on(&[id]).await?;
        let target = self.named(id).await?;
        if is_native_subagent(&target) {
            let parent = target.lineage.parent_thread_id.as_ref();
            let next = match parent {
                Some(parent) if parent == self.thread_id() => {
                    " It is your own subagent: use your provider's subagent tool if it can still reach it.".to_owned()
                }
                Some(parent) => format!(" To change its work, message its parent thread {parent}."),
                None => String::new(),
            };
            return Err(Failure::new(
                Code::ThreadNotSendable,
                format!(
                    "Nothing was sent: thread {id} is a subagent its provider runs, so it is read-only. Do not send to it again. vanish_thread_read shows its work.{next}"
                ),
            ));
        }
        let keys = self.keys(input.client_request_id.as_deref());
        let message_id = keys.message("thread-send")?;
        let sent = threads
            .send(Send {
                thread_id: id.clone(),
                command_id: keys.command("thread-send")?,
                message_id: message_id.clone(),
                text: input.message.clone(),
                attachments: Vec::new(),
                mode: match input.mode {
                    None | Some(Mode::Auto) => SendMode::Auto,
                    Some(Mode::Queue) => SendMode::Queue,
                    Some(Mode::Steer) => SendMode::Steer,
                    Some(Mode::Restart) => SendMode::Restart,
                },
                model_selection: None,
                fresh_context: input.fresh_context == Some(true),
                output_schema: input.output_schema,
                scheduled_task_id: None,
                sender_thread_id: Some(self.thread_id().clone()),
                created_by: Actor::Agent,
                creation_source: Source::Mcp,
            })
            .await
            .map_err(|error| match error {
                ThreadError::Core(
                    error @ (Error::SteerBlockedByQuestion { .. }
                    | Error::SubagentThreadReadOnly { .. }),
                ) => Failure::new(Code::ThreadNotSendable, error.to_string()),
                ThreadError::Core(error) => {
                    failed(&format!("Unable to send to thread {id}"), error)
                }
                error => error.into(),
            })?;
        // The key alone names the send, so another message under it would be dropped unseen. What
        // counts is the text first sent, not one the user has edited since.
        let first = sent
            .dispatch
            .stored_events
            .iter()
            .find_map(|stored| match &stored.event {
                Event::MessageUpdated(event) if event.payload.id == message_id => {
                    Some(&event.payload.text)
                }
                _ => None,
            });
        if sent.dispatch.replayed && first.is_some_and(|text| *text != input.message) {
            return Err(Failure::invalid(format!(
                "clientRequestId {} was already used for a different message, so this message was not sent. Use a new clientRequestId.",
                keys.key
            )));
        }
        Ok(OrchestratorMcpThreadSendResult {
            thread_id: id.clone(),
            link: Some(self.link(id, &target.title)),
            message_id,
            run_id: sent.run.id,
            task_id: sent.run.delegated_task_id,
            status: sent.run.status,
            delivery: match sent.delivery {
                Delivery::Started => DeliveryName::Started,
                Delivery::Queued => DeliveryName::Queued,
                Delivery::Steered => DeliveryName::Steered,
                Delivery::Restarted => DeliveryName::Restarted,
            },
            read: sent.read,
        })
    }

    /// Whether the end of what was waited for wakes the caller anyway: it is an open task of its
    /// own, and no question holds it.
    async fn wakes_caller(&self, target: &Shell, run: Option<&Run>) -> Result<bool, Failure> {
        let tagged = run.and_then(|run| run.delegated_task_id.clone());
        // The first run of a task does not name it, and what follows it continues the task until
        // there is a result.
        let task = tagged.clone().or_else(|| match &target.forked_from {
            Some(ForkedFrom::Node(node)) => Some(node.node_id.clone()),
            _ => None,
        });
        let Some(task) = task else {
            return Ok(false);
        };
        let (own, child) = (self.thread_id().clone(), target.id.clone());
        self.read(move |conn| {
            let task = View::new(conn).subagent(&task)?.filter(|task| {
                task.origin == Origin::AppOwned
                    && task.thread_id == own
                    && task.child_thread_id.as_ref() == Some(&child)
                    && (tagged.is_some() || task.result.is_none())
                    && task
                        .completion_delivery
                        .as_ref()
                        .is_none_or(|delivery| delivery.state.as_str() != "disposed")
            });
            Ok(task.is_some()
                && !reads::pending_runtime_requests(conn, &child)?
                    .iter()
                    .any(|request| matches!(request.response_capability, Capability::Live(_))))
        })
        .await
    }

    pub(super) async fn wait_for_thread(
        &self,
        input: OrchestratorMcpThreadWaitInput,
    ) -> Result<OrchestratorMcpThreadWaitResult, Failure> {
        self.reads().await?;
        let target = self.named(&input.thread_id).await?;
        let mut wait = Wait::for_run(
            input.thread_id.clone(),
            input.run_id,
            wait_time(input.timeout_ms)?,
        );
        wait.until_delegated_work_settled = input.until_delegated_work_settled == Some(true);
        wait.until_output = input.until_output == Some(true);
        let waited = self.mcp.threads.wait(wait).await?;
        let run = waited.run.as_ref();
        let outcome = run.map(run_outcome);
        let next = waited.timed_out
            && outcome != Some(RunStatus::Waiting)
            && self.wakes_caller(&target, run).await?;
        let status = outcome.as_ref().map_or("idle", RunStatus::as_str);
        Ok(OrchestratorMcpThreadWaitResult {
            pending_question_request_ids: waited.pending_questions,
            thread_id: input.thread_id,
            run_id: run.map(|run| run.id.clone()),
            status: status
                .parse::<OrchestratorMcpThreadStatus>()
                .map_err(|error| Failure::internal(&error))?,
            timed_out: waited.timed_out,
            next: next.then(|| RUNNING_NEXT.to_owned()),
            result_run: waited
                .result_run
                .map(|run| OrchestratorMcpThreadWaitResultResultRun {
                    status: run_outcome(&run),
                    run_id: run.id,
                }),
            output: waited
                .run
                .and_then(|run| run.output)
                .map(|output| output.value),
        })
    }

    async fn stop_thread(
        &self,
        threads: &Threads,
        input: &OrchestratorMcpThreadInterruptInput,
    ) -> Result<Option<RunId>, Failure> {
        let id = &input.thread_id;
        let command_id = self
            .keys(input.client_request_id.as_deref())
            .command("thread-stop")?;
        let reason = stop_reason(input.reason.as_deref());
        let by = self.reference();
        let stop = command(json!({
            "type": "thread.stop",
            "commandId": command_id,
            "threadId": id,
            // The tasks are stopped below, within the caller's modes.
            "stopDelegatedTasks": false,
            "reason": reason,
            "stoppedBy": by,
        }))?;
        let stopped = async {
            let stopped = threads.dispatch(stop).await?;
            let tasks = StopTasks {
                thread_id: id.clone(),
                command_id,
                reason: Some(reason),
                stopped_by: Some(by),
            };
            // A repeated call sends only the stops that failed.
            threads.stop_tasks(&tasks).await?;
            Ok::<_, ThreadError>(stopped)
        };
        match stopped.await {
            Ok(stopped) => Ok(interrupted_run(&stopped)),
            Err(ThreadError::Core(error @ Error::ThreadAboveModeLimit { .. })) => {
                Err(above_limit(&error, "above this caller's."))
            }
            Err(error) => {
                tracing::warn!(thread = %id, %error, "an agent could not stop a thread");
                Err(Failure::new(
                    Code::OrchestrationError,
                    format!("Unable to stop thread {id}."),
                ))
            }
        }
    }

    pub(super) async fn interrupt_thread(
        &self,
        input: OrchestratorMcpThreadInterruptInput,
    ) -> Result<OrchestratorMcpThreadInterruptResult, Failure> {
        let id = &input.thread_id;
        let (_, threads) = self.acts_on(&[id]).await?;
        self.named(id).await?;
        let (run_id, status) = if input.stop == Some(true) {
            match self.stop_thread(&threads, &input).await? {
                Some(run) => (Some(run), InterruptStatus::InterruptRequested),
                None => (None, InterruptStatus::NoActiveRun),
            }
        } else {
            let interrupted = threads
                .interrupt(Interrupt {
                    thread_id: id.clone(),
                    command_id: self
                        .keys(input.client_request_id.as_deref())
                        .command("thread-interrupt")?,
                    run_id: input.run_id.clone(),
                    reason: Some(stop_reason(input.reason.as_deref())),
                    stopped_by: Some(self.reference()),
                    follow_restart: false,
                })
                .await
                .map_err(|error| match error {
                    ThreadError::Core(error) => {
                        failed(&format!("Unable to interrupt thread {id}"), error)
                    }
                    error => error.into(),
                })?;
            match interrupted {
                Interrupted::NoActiveRun => (None, InterruptStatus::NoActiveRun),
                Interrupted::Requested { run, .. } => {
                    (Some(run.id), InterruptStatus::InterruptRequested)
                }
                Interrupted::AlreadyEnded(run) => (
                    Some(run.id),
                    run.status
                        .as_str()
                        .parse()
                        .map_err(|error| Failure::internal(&error))?,
                ),
            }
        };
        Ok(OrchestratorMcpThreadInterruptResult {
            thread_id: id.clone(),
            run_id,
            status,
        })
    }

    pub(super) async fn organize_thread(&self, input: OrganizeInput) -> Answer {
        let (thread, threads) = self.changes(input.thread_id.as_ref()).await?;
        let command_id = new_command()?;
        let action = input.action.as_str();
        if action == "settle" {
            let own = thread.id == *self.thread_id();
            let settled = threads.settle(&thread.id, command_id, own).await;
            return Ok(match settled.map_err(refused)? {
                Settled::Now { sequence } => json!({ "sequence": sequence }),
                Settled::WhenTurnEnds => json!({ "settlesWhenTurnEnds": true }),
            });
        }
        let kind = if action == "mark_unread" {
            "mark-unread"
        } else {
            action
        };
        let mut body = json!({
            "type": format!("thread.{kind}"),
            "commandId": command_id,
            "threadId": thread.id,
        });
        match action {
            "snooze" => {
                body["snoozedUntil"] = input
                    .snoozed_until
                    .unwrap_or_else(|| FOREVER.to_owned())
                    .into();
            }
            "unsnooze" | "unsettle" => body["reason"] = "user".into(),
            // Without a key the pin would stand below all that have one.
            "pin" => {
                let first = self
                    .read(|conn| {
                        Ok(conn.query_row(
                            "SELECT min(json_extract(body, '$.pinOrderKey')) FROM threads
                             WHERE deleted_at IS NULL AND archived_at IS NULL
                               AND json_extract(body, '$.pinnedAt') IS NOT NULL",
                            [],
                            |row| row.get::<_, Option<String>>(0),
                        )?)
                    })
                    .await?;
                if let Some(key) = top_key(first.as_deref()) {
                    body["orderKey"] = key.into();
                }
            }
            _ => {}
        }
        self.send_command(&threads, body).await
    }

    pub(super) async fn group_thread(&self, input: GroupInput) -> Answer {
        let (thread, threads) = self.changes(input.thread_id.as_ref()).await?;
        // The tool is not listed while the setting is off, and may still be called.
        if !self.env().settings.settings().thread_groups_enabled {
            return Err(Failure::denied(
                "Thread groups is off on this machine. The user can turn it on in its Settings → Labs.",
            )
            .into());
        }
        let mut body = json!({
            "type": "thread.group.set",
            "commandId": new_command()?,
            "threadId": thread.id,
            "group": null,
        });
        if input.action == "group" {
            let Some(mut group) = input.group else {
                return Err(Failure::invalid("group requires `group` with an id and name.").into());
            };
            let current = thread.group.flatten();
            // Repeating the call or renaming the chat's own group is safe. Moving is the user's.
            if let Some(current) = current.as_ref().filter(|current| current.id != group.id) {
                return Err(Failure::invalid(format!(
                    "Thread is already in the group \"{}\" ({}). Use ungroup first to move it.",
                    current.name, current.id
                ))
                .into());
            }
            if group.icon.is_none() {
                group.icon = current.as_ref().and_then(|current| current.icon.clone());
            }
            body["group"] = json!(group);
            body["expectedGroup"] = json!(current);
        }
        self.send_command(&threads, body).await
    }

    pub(super) async fn configure_thread(&self, input: ConfigureInput) -> Answer {
        let Some(selection) = input.model_selection else {
            self.reads().await?;
            let thread = self.target(input.thread_id.as_ref()).await?;
            return Ok(json!({
                "threadId": thread.id,
                "modelSelection": thread.model_selection,
                "runtimeMode": thread.runtime_mode,
                "interactionMode": thread.interaction_mode,
            }));
        };
        let caller = self.reads().await?;
        let (thread, threads) = self.changes(input.thread_id.as_ref()).await?;
        let providers = self.mcp.host.providers(None, Fresh::Known).await;
        let descriptors = providers
            .iter()
            .find(|provider| provider.instance_id == selection.instance_id)
            .map(all_descriptors)
            .unwrap_or_default();
        let held = thread
            .model_selection
            .options
            .as_deref()
            .filter(|_| thread.model_selection.instance_id == selection.instance_id);
        refuse_agent_mode(
            caller.runtime_mode,
            selection.options.as_deref().unwrap_or_default(),
            &descriptors,
            held.unwrap_or_default(),
        )?;
        let kind = if thread.provider_instance_id == selection.instance_id {
            "thread.model-selection.set"
        } else {
            "provider.switch"
        };
        self.send_command(
            &threads,
            json!({
                "type": kind,
                "threadId": thread.id,
                "commandId": new_command()?,
                "modelSelection": selection,
            }),
        )
        .await
    }

    pub(super) async fn transfer_thread(&self, input: TransferInput) -> Answer {
        if input.action == TransferAction::Status {
            self.reads().await?;
            let id = self.target(input.thread_id.as_ref()).await?.id;
            let transfers = self
                .read(move |conn| reads::context_transfers(conn, &id))
                .await?;
            let transfers: Vec<Value> = transfers
                .iter()
                .map(|transfer| {
                    json!({
                        "id": transfer.id,
                        "sourceThreadId": transfer.source_thread_id,
                        "targetThreadId": transfer.target_thread_id,
                        "status": transfer.status,
                    })
                })
                .collect();
            return Ok(json!({ "transfers": transfers }));
        }
        let source = input.thread_id.as_ref().unwrap_or(self.thread_id());
        let mut touched = vec![source];
        touched.extend(input.target_thread_id.as_ref());
        let (_, threads) = self.acts_on(&touched).await?;
        let source = self.target(Some(source)).await?.id;
        let command_id = new_command()?;
        let merges = input.action == TransferAction::MergeBack;
        let target = if merges {
            let id = required(input.target_thread_id.as_ref(), "targetThreadId")?;
            self.target(Some(id)).await?.id
        } else {
            crate::ids::made(ThreadId::new(format!("{command_id}:fork")))?
        };
        let mut body = json!({
            "type": if merges { "thread.merge_back" } else { "thread.fork" },
            "commandId": command_id,
            "sourceThreadId": source,
            "targetThreadId": target,
            "sourcePoint": input.source_point.unwrap_or_else(|| json!({ "type": "latest_stable" })),
            "createdBy": "agent",
            "creationSource": "mcp",
        });
        if let Some(title) = first_line(input.title.as_deref()).filter(|_| !merges) {
            body["title"] = title.into();
        }
        let mut answer = self.send_command(&threads, body).await?;
        answer["targetThreadId"] = json!(target);
        Ok(answer)
    }

    async fn questions(
        &self,
        thread: &ThreadId,
        request_id: &RuntimeRequestId,
    ) -> Result<Vec<Question>, Failure> {
        let (thread, id) = (thread.clone(), request_id.clone());
        let found = self
            .read(move |conn| {
                let request = reads::runtime_request(conn, &id)?
                    .filter(|request| request.kind == RequestKind::UserInput);
                let Some(request) = request else {
                    return Ok(None);
                };
                let items = View::new(conn).turn_items_of_type(&thread, "user_input_request")?;
                Ok(items.into_iter().find_map(|item| match item {
                    Item::UserInputRequest(item) if item.request_id == id => {
                        Some((request.status, item.questions))
                    }
                    _ => None,
                }))
            })
            .await?;
        let Some((status, questions)) = found else {
            return Err(Failure::invalid(
                "The pending user-input request was not found.",
            ));
        };
        match status.as_str() {
            "pending" => Ok(questions),
            "resolved" => Err(Failure::invalid(
                "The user-input request was already answered.",
            )),
            status => Err(Failure::invalid(format!(
                "The user-input request is no longer pending ({status})."
            ))),
        }
    }

    pub(super) async fn pending_request(&self, input: RequestInput) -> Answer {
        let id = input.thread_id.as_ref();
        match input.action {
            RequestAction::List => {
                self.reads().await?;
                let thread = self.target(id).await?.id;
                let pending = self
                    .read(move |conn| reads::pending_runtime_requests(conn, &thread))
                    .await?;
                let ids: Vec<RuntimeRequestId> = pending
                    .into_iter()
                    .filter(|request| request.kind == RequestKind::UserInput)
                    .map(|request| request.id)
                    .collect();
                Ok(json!({ "requestIds": ids }))
            }
            RequestAction::Read => {
                self.reads().await?;
                let request = required(input.request_id, "requestId")?;
                let thread = self.target(id).await?.id;
                let questions = self.questions(&thread, &request).await?;
                Ok(json!({ "requestId": request, "questions": questions }))
            }
            RequestAction::Respond => {
                let id = id.unwrap_or(self.thread_id());
                let (_, threads) = self.acts_on(&[id]).await?;
                let request = required(input.request_id, "requestId")?;
                let answers = required(input.answers, "answers")?;
                let thread = self.target(Some(id)).await?.id;
                let questions = self.questions(&thread, &request).await?;
                let body = json!({
                    "type": "runtime-request.respond",
                    "threadId": thread,
                    "commandId": new_command()?,
                    "requestId": request,
                    "answers": answers_by_question(answers, &questions),
                    "createdBy": "agent",
                    "creationSource": "mcp",
                    "answeredBy": self.reference(),
                });
                self.send_command(&threads, body).await
            }
        }
    }

    /// The queued messages in the order they are sent, with their texts.
    async fn queued(&self, thread: ThreadId) -> Result<Vec<(RunId, Option<String>)>, Failure> {
        self.read(move |conn| {
            let view = View::new(conn);
            let mut runs = view.live_runs(&thread)?;
            runs.retain(|run| run.status == RunStatus::Queued);
            let mut messages = Vec::with_capacity(runs.len());
            for run in &runs {
                messages.extend(view.message(&thread, &run.user_message_id)?);
            }
            Ok(queued_runs_in_delivery_order(&runs, &messages)
                .into_iter()
                .map(|run| {
                    let message = messages
                        .iter()
                        .find(|message| message.id == run.user_message_id);
                    (run.id.clone(), message.map(|message| message.text.clone()))
                })
                .collect())
        })
        .await
    }

    pub(super) async fn queue(&self, input: QueueInput) -> Answer {
        let id = input.thread_id.as_ref();
        if matches!(input.action, QueueAction::List | QueueAction::Read) {
            self.reads().await?;
            let queued = self.queued(self.target(id).await?.id).await?;
            if matches!(input.action, QueueAction::List) {
                let start = input.cursor.unwrap_or_default();
                let end = start.saturating_add(input.limit.unwrap_or(QUEUE_PAGE));
                let items: Vec<Value> = queued
                    .iter()
                    .skip(start)
                    .take(end - start)
                    .filter_map(|(run, text)| {
                        Some(queue_entry(run, text.as_deref()?, LISTED_CHARS))
                    })
                    .collect();
                return Ok(json!({
                    "items": items,
                    "nextCursor": (end < queued.len()).then_some(end),
                }));
            }
            let wanted = required(input.queued_run_id, "queuedRunId")?;
            return queued
                .iter()
                .find(|(run, _)| *run == wanted)
                .and_then(|(run, text)| Some(queue_entry(run, text.as_deref()?, READ_CHARS)))
                .ok_or_else(|| Failure::invalid("The queued message was not found.").into());
        }
        let id = id.unwrap_or(self.thread_id());
        let (_, threads) = self.acts_on(&[id]).await?;
        let run = required(input.queued_run_id, "queuedRunId")?;
        let mut body = json!({ "commandId": new_command()?, "threadId": id });
        match input.action {
            QueueAction::Edit => {
                let text = required(input.text, "text")?;
                self.target(Some(id)).await?;
                body["type"] = "queued-run.edit".into();
                body["runId"] = json!(run);
                if signs_out(&text) {
                    body["attachments"] = self.attachments_of(id, &run).await?;
                }
                body["text"] = text.into();
            }
            QueueAction::Reorder => {
                body["type"] = "queued-run.reorder".into();
                body["beforeRunId"] = json!(required(input.before_run_id, "beforeRunId")?);
                body["runId"] = json!(run);
            }
            QueueAction::PromoteToSteer => {
                body["type"] = "queued-message.promote-to-steer".into();
                body["targetRunId"] = json!(required(input.target_run_id, "targetRunId")?);
                body["queuedRunId"] = json!(run);
            }
            _ => {
                body["type"] = "queued-run.cancel".into();
                body["runId"] = json!(run);
            }
        }
        self.target(Some(id)).await?;
        self.send_command(&threads, body).await
    }

    /// The attachments of a queued message, which keep a text from being the command to sign out.
    /// An agent must not turn someone's message into that.
    async fn attachments_of(&self, thread: &ThreadId, run: &RunId) -> Result<Value, Failure> {
        let (thread, run) = (thread.clone(), run.clone());
        let attachments = self
            .read(move |conn| {
                let view = View::new(conn);
                let queued = view
                    .run(&thread, &run)?
                    .filter(|run| run.status == RunStatus::Queued);
                Ok(match queued {
                    Some(run) => view.message(&thread, &run.user_message_id)?,
                    None => None,
                }
                .map(|message| message.attachments)
                .unwrap_or_default())
            })
            .await?;
        if attachments.is_empty() {
            return Err(Failure::invalid(
                "A queued message cannot be edited into a provider sign-out.",
            ));
        }
        Ok(json!(attachments))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_question_ids_are_unwrapped_when_it_is_clear() {
        let questions: Vec<Question> = serde_json::from_value(json!([
            { "id": "0", "header": "h", "question": "q", "options": [], "multiSelect": false },
            { "id": "color", "header": "h", "question": "q", "options": [], "multiSelect": false },
        ]))
        .unwrap();
        let answers = |value: Value| {
            let Value::Object(map) = value else {
                panic!("not an object")
            };
            Value::Object(answers_by_question(map, &questions))
        };
        assert_eq!(answers(json!({ "\"0\"": "a" })), json!({ "0": "a" }));
        assert_eq!(
            answers(json!({ "\"0\"": "a", "0": "b" })),
            json!({ "\"0\"": "a", "0": "b" })
        );
        assert_eq!(answers(json!({ "\"no\"": "a" })), json!({ "\"no\"": "a" }));
    }

    #[test]
    fn a_wait_says_what_it_takes() {
        assert_eq!(
            wait_time(Some(0.0)).unwrap_err().message,
            "timeoutMs (0) must be between 1 and 45000 ms for vanish_thread_wait (default 30000)."
        );
        assert_eq!(wait_time(None).unwrap(), Duration::from_secs(30));
    }
}
