//! The effects `provider-turn.start` and `provider-turn.restart`: open the native session, hand it
//! the history it lacks, store the run as running and send the prompt. What the provider then says
//! is stored by the sessions.

use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{
    ChatAttachment, MessageId, OrchestrationV2AppThread, OrchestrationV2ContextHandoff,
    OrchestrationV2ContextTransfer, OrchestrationV2ConversationMessage,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ProviderThread,
    OrchestrationV2TurnItem, ProviderInstanceId, ProviderSessionId, RunAttemptId, RunId, ThreadId,
    TurnItemId,
};

use crate::decide::citations::expand_for_provider;
use crate::decide::thread_state::{
    is_active_run, is_compaction_command, is_delegated_app_thread, run_modes,
};
use crate::decide::view::View;
use crate::ids;
use crate::model::{
    DomainEvent, Error, EventBody, EventMeta, ForkInput, Guard, IdRequest, OpenSession,
    ProjectRecord, ProviderError, ProviderErrorKind, RuntimePolicy, Write,
};
use crate::sessions::OpenedSession;
use crate::sessions::bridge::{Failure as BridgeFailure, provider_failure};
use crate::store::reads;

use super::checkpoint::record;
use super::delivery::{self, BACKGROUND_WORK, Refused, native_thread_id, wire};
use super::launches::Admission;
use super::start_context::{self, Load, Loaded, Native, after_run_rows, signal_item_id};
use super::{Effects, Failure, LaunchSlot, prompt};

/// Longest prompt a provider accepts, in UTF-16 units.
const MAX_INPUT_CHARS: usize = 120_000;
const INTERRUPT_LIMIT: std::time::Duration = std::time::Duration::from_secs(15);
const RESUME_PROMPT: &str = "Continue where you left off.";
pub(super) const START_GAVE_UP: &str = "Vanish could not start this turn. Send the message again; if it keeps failing, check the server logs.";
const WORKSPACE_MISSING: &str = "vanish_workspace_missing";

/// How a start ends before a provider turn.
struct Refusal<'a> {
    signal: &'a str,
    title: &'a str,
    class: &'a str,
    message: String,
    code: Option<&'a str>,
}

/// A row written without a provider turn, and the run it ends.
struct Outcome<'a> {
    signal: &'a str,
    status: &'a str,
    item_provider_thread_id: Option<String>,
    provider_instance_id: ProviderInstanceId,
    item: Value,
    provider_thread: Option<OrchestrationV2ProviderThread>,
    started: bool,
}

/// What the run became once the native session was loaded.
struct Opened {
    session: OpenedSession,
    /// The history of a fork source or of the thread itself, handed over ahead of the rest.
    extra: Option<OrchestrationV2ContextHandoff>,
    /// Whether `extra` replaces the handoffs that were for earlier runs.
    fell_back: bool,
    /// Set when a portable fork took the place of a native one.
    portable_fork: bool,
    /// The row that shows the recovered context, committed with the running write.
    recovery_item: Option<OrchestrationV2TurnItem>,
}

/// The parts a start keeps between its steps.
struct Start {
    loaded: Arc<Loaded>,
    policy: RuntimePolicy,
    session_id: ProviderSessionId,
    will_retry: bool,
    handoffs: Vec<OrchestrationV2ContextHandoff>,
    rewound: Option<OrchestrationV2ContextHandoff>,
    slash_command: bool,
    /// The prompt with its added references, for the history that carries it.
    prompt_reference: Option<(MessageId, String)>,
    budget_text: String,
    attachments: Vec<ChatAttachment>,
}

fn invalid<T>(message: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Execution(message.into()))
}

/// The cause a failed start shows: the provider's own text when there is one.
fn failure_text(error: &Error) -> String {
    match error {
        Error::Provider(error) => error.cause.clone().unwrap_or_else(|| error.message.clone()),
        other => other.to_string(),
    }
}

fn provider_kind(error: &Error) -> Option<ProviderErrorKind> {
    match error {
        Error::Provider(error) => Some(error.kind),
        _ => None,
    }
}

/// The message as its provider reads it: composer context projected, and for a delegated task
/// the sender named.
pub(super) fn prompt_text(message: &OrchestrationV2ConversationMessage) -> String {
    let records = message
        .context
        .as_ref()
        .map(|context| context.records.as_slice())
        .unwrap_or_default();
    prompt::project_composer_context(&message.text, records)
}

/// Whether no turn was sent yet in a chat that ran in another program before.
fn starts_import(loaded: &Loaded) -> bool {
    let origin = loaded.thread.history_origin.as_ref();
    origin.is_some_and(|origin| wire(origin) == "v1_import")
        && !loaded.turns.iter().any(|turn| {
            turn.provider_thread_id == loaded.provider_thread.id && start_context::delivered(turn)
        })
        && !loaded.handoffs.iter().any(|handoff| {
            handoff.to_provider_thread_id == loaded.provider_thread.id
                && wire(&handoff.strategy) == "manual_context"
        })
}

impl Effects {
    pub(super) fn meta(&self, thread_id: &ThreadId) -> Result<EventMeta, Error> {
        let env = &self.inner.env;
        let id = env.ids.allocate(IdRequest::Event);
        Ok(EventMeta::new(
            record(Value::from(id))?,
            thread_id.clone(),
            env.clock.now(),
        ))
    }

    /// Writes while the run still has this attempt and status. False: nothing was written.
    pub(super) async fn write_if_current(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        attempt_id: &RunAttemptId,
        status: &str,
        events: Vec<DomainEvent>,
        run_start_item: Option<TurnItemId>,
    ) -> Result<bool, Error> {
        let guard = Guard::RunCurrent {
            thread_id: thread_id.clone(),
            run_id: run_id.clone(),
            active_attempt_id: attempt_id.clone(),
            expected_status: record(Value::from(status))?,
        };
        self.inner.sessions.barrier(thread_id).await;
        let write = Write {
            events,
            guards: vec![guard],
            run_start_item,
            ..Write::default()
        };
        let written = self
            .inner
            .env
            .store
            .transact(move |tx| tx.write(write))
            .await?;
        Ok(written.is_some())
    }

    pub(super) async fn write_events(&self, events: Vec<DomainEvent>) -> Result<(), Error> {
        if let Some(event) = events.first() {
            let thread_id = crate::model::EventExt::event_thread_id(event);
            self.inner.sessions.barrier(thread_id).await;
        }
        let write = Write {
            events,
            ..Write::default()
        };
        self.inner
            .env
            .store
            .transact(move |tx| tx.write(write))
            .await
            .map(|_| ())
    }

    async fn still(&self, loaded: &Loaded, status: &str) -> Result<bool, Error> {
        let run_id = loaded.run.id.clone();
        let run = self
            .inner
            .env
            .store
            .read(move |conn| reads::run(conn, &run_id))
            .await?;
        Ok(run.is_some_and(|run| {
            run.active_attempt_id.as_ref() == Some(&loaded.attempt.id)
                && wire(&run.status) == status
        }))
    }

    /// The effects `provider-turn.start` and the second half of `provider-turn.restart`.
    pub(super) async fn start_run(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        will_retry: bool,
        slot: Option<LaunchSlot>,
    ) -> Result<(), Failure> {
        let (thread, project) = self.thread_and_project(thread_id).await?;
        // A delegated turn waits for room on its account, before it holds any lease.
        let mut admission = self.admission(&thread, run_id, slot).await?;
        // Storage cleanup removes worktrees under the same lease; only the start holds it.
        let cwd = thread.worktree_path.clone().or_else(|| {
            project
                .as_ref()
                .map(|project| project.workspace_root.clone())
        });
        let project = project.filter(|_| thread.worktree_path.is_none());
        loop {
            if let Some(admission) = &admission {
                admission.wait_for_computer(&*self.inner.host).await?;
            }
            let started = {
                let _lease = match &cwd {
                    Some(cwd) => Some(
                        self.inner
                            .host
                            .lease_turn_start(cwd, project.as_ref())
                            .await,
                    ),
                    None => None,
                };
                self.start_leased(
                    thread_id,
                    run_id,
                    will_retry,
                    admission.as_ref(),
                    cwd.as_deref(),
                )
                .await
            };
            match (started, admission.as_mut()) {
                (Err(Failure::NotAdmitted), Some(admission)) => admission.retry().await?,
                (started, _) => return started,
            }
        }
    }

    /// The place of a delegated start in its account's queue; `None` for a turn that starts at
    /// once. A delegated turn never starts without one.
    async fn admission(
        &self,
        thread: &OrchestrationV2AppThread,
        run_id: &RunId,
        slot: Option<LaunchSlot>,
    ) -> Result<Option<Admission>, Failure> {
        if !is_delegated_app_thread(thread) {
            return Ok(None);
        }
        let id = run_id.clone();
        let waiting = self
            .inner
            .env
            .store
            .read(move |conn| {
                let Some(run) = reads::run(conn, &id)? else {
                    return Ok(None);
                };
                let by_agent = reads::message(conn, &run.user_message_id)?
                    .is_some_and(|message| wire(&message.created_by) == "agent");
                Ok((wire(&run.status) == "starting" && by_agent).then_some(run))
            })
            .await?;
        let Some((run, attempt_id)) =
            waiting.and_then(|run| run.active_attempt_id.clone().map(|id| (run, id)))
        else {
            return Ok(None);
        };
        let Some(slot) = slot else {
            return invalid(format!("Delegated run {run_id} has no launch slot."));
        };
        let parent = thread
            .delegated_from
            .as_ref()
            .map(|from| from.thread_id.clone())
            .or_else(|| thread.lineage.parent_thread_id.clone())
            .unwrap_or_else(|| thread.id.clone());
        let checkout = thread.worktree_path.as_deref().map(|path| {
            std::path::absolute(path).map_or_else(
                |_| path.to_owned(),
                |path| path.to_string_lossy().into_owned(),
            )
        });
        let admission = self
            .inner
            .launches
            .acquire(
                &run.provider_instance_id,
                &parent,
                &attempt_id,
                &slot,
                &run.model_selection.model,
                checkout.as_deref(),
            )
            .await?;
        Ok(Some(admission))
    }

    /// Ends the run its effect gave up on. Nothing happens once the run no longer waits for a
    /// start.
    pub(super) async fn fail_start(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        message: &str,
    ) -> Result<(), Failure> {
        let (thread, run) = (thread_id.clone(), run_id.clone());
        let load = self
            .inner
            .env
            .store
            .read(move |conn| start_context::load(conn, &thread, &run))
            .await?;
        match load {
            Load::Skip | Load::NoRun => Ok(()),
            Load::MissingState => Err(Failure::RunStateMissing(format!(
                "Run {run_id} is missing its execution projection state."
            ))),
            Load::Ready(loaded) => Ok(self
                .refuse(
                    &loaded,
                    Refusal {
                        signal: "provider-turn-start-failure",
                        title: "Turn failed to start",
                        class: "provider_error",
                        message: message.to_owned(),
                        code: None,
                    },
                )
                .await?),
        }
    }

    async fn thread_and_project(
        &self,
        thread_id: &ThreadId,
    ) -> Result<(OrchestrationV2AppThread, Option<ProjectRecord>), Error> {
        let id = thread_id.clone();
        self.inner
            .env
            .store
            .read(move |conn| {
                let Some(thread) = reads::thread(conn, &id)? else {
                    return Err(Error::ThreadNotFound { thread_id: id });
                };
                let project = reads::project(conn, &thread.project_id)?;
                Ok((thread, project))
            })
            .await
    }

    async fn start_leased(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        will_retry: bool,
        admission: Option<&Admission>,
        leased: Option<&str>,
    ) -> Result<(), Failure> {
        let (thread, run) = (thread_id.clone(), run_id.clone());
        let load = self
            .inner
            .env
            .store
            .read(move |conn| start_context::load(conn, &thread, &run))
            .await?;
        let mut loaded = match load {
            Load::Skip => return Ok(()),
            Load::NoRun => return invalid(format!("Run {run_id} was not found.")),
            Load::MissingState => {
                return Err(Failure::RunStateMissing(format!(
                    "Run {run_id} is missing its execution projection state."
                )));
            }
            Load::Ready(loaded) => *loaded,
        };
        // For this turn only: the chat keeps what the user picked last.
        let modes = run_modes(&loaded.thread, loaded.run.modes.as_ref());
        let policy = self
            .runtime_policy(
                OrchestrationV2AppThread {
                    runtime_mode: modes.runtime_mode,
                    interaction_mode: modes.interaction_mode,
                    ..loaded.thread.clone()
                },
                loaded.run.model_selection.clone(),
                loaded.project.take(),
            )
            .await?;
        let Some(session_id) = loaded.provider_thread.provider_session_id.clone() else {
            return Ok(());
        };
        let handoffs = loaded.handoffs();
        if !handoffs.active_side_chat.is_empty()
            && loaded.run.fresh_context == Some(true)
            && !loaded.is_scheduled_fresh()
            && !self
                .retire_side_chat(&loaded, &handoffs.active_side_chat)
                .await?
        {
            return Ok(());
        }
        let manual_resume = loaded.manual_resume();
        let (unsent, provider_message) = match loaded.prompts.unsent.take() {
            Some((run, message)) => {
                loaded.run.import_destination = loaded
                    .runs
                    .iter()
                    .find(|source| source.id == run)
                    .and_then(|source| source.import_destination.clone());
                (Some(run), message)
            }
            None => (None, loaded.message.clone()),
        };
        // A moved instruction can carry a manual history handoff. Its approval belongs to
        // this prompt, independently of how the provider loads the rest of the conversation.
        let moved = loaded.run.import_destination.is_some()
            || (thread_id.as_str().starts_with("thread:import:")
                && provider_message.id.as_str().strip_suffix(":continue")
                    == Some(thread_id.as_str()));
        if moved && let Err(message) = self.check_import(&loaded, &policy, leased).await {
            self.refuse(
                &loaded,
                Refusal {
                    signal: "import-destination-changed",
                    title: "Check the destination before continuing",
                    class: "validation_error",
                    message,
                    code: None,
                },
            )
            .await?;
            return Ok(());
        }
        if self
            .refuse_before_opening(&loaded, &provider_message)
            .await?
        {
            return Ok(());
        }
        if !moved && starts_import(&loaded) && !self.choose_offered_model(&mut loaded).await? {
            return Ok(());
        }
        let compaction = is_compaction_command(
            &provider_message.text,
            !provider_message.attachments.is_empty(),
        ) && provider_message.idle_compaction.is_none()
            && !(wire(&provider_message.created_by) == "agent"
                && wire(&provider_message.creation_source) == "server");
        if let Err(failure) = self
            .inner
            .host
            .prepare_workspace(&loaded.thread, compaction)
            .await
        {
            if will_retry && failure.signal == "worktree-recreate-failure" {
                return Err(Failure::Execution(failure.message));
            }
            let removed = failure.signal == "removed-worktree-compaction";
            let item = json!({
                "type": "error",
                "title": failure.title,
                "failure": provider_failure(&BridgeFailure {
                    class: Some(record(Value::from(if removed { "validation_error" } else { "provider_error" }))?),
                    message: Some(&failure.message),
                    code: failure.code.as_deref(),
                    ..BridgeFailure::default()
                }),
            });
            self.write_before_start(
                &loaded,
                Outcome {
                    signal: failure.signal,
                    status: "failed",
                    item_provider_thread_id: Some(loaded.provider_thread.id.to_string()),
                    provider_instance_id: loaded.run.provider_instance_id.clone(),
                    item,
                    provider_thread: removed.then(|| self.rested(&loaded.provider_thread)),
                    started: removed,
                },
            )
            .await?;
            return Ok(());
        }
        if !self.still(&loaded, "starting").await? {
            return Ok(());
        }
        if !self
            .recover_abandoned_turns(&loaded, &session_id, will_retry)
            .await?
        {
            return Ok(());
        }
        let start = Start {
            policy,
            session_id,
            will_retry,
            handoffs: handoffs.pending.clone(),
            rewound: handoffs.rewound.clone(),
            slash_command: is_slash(&provider_message),
            prompt_reference: None,
            budget_text: String::new(),
            attachments: Vec::new(),
            loaded: Arc::new(loaded),
        };
        let request = send::Request {
            provider_message,
            unsent,
            manual_resume,
        };
        self.run_start(start, handoffs, request, admission).await
    }

    async fn check_import(
        &self,
        loaded: &Loaded,
        policy: &RuntimePolicy,
        leased: Option<&str>,
    ) -> Result<(), String> {
        let Some(destination) = &loaded.run.import_destination else {
            return Err("This older move has no confirmed destination. Check the account and folder, then send a new instruction.".to_owned());
        };
        let target = &destination.target;
        if leased != Some(&destination.worktree_path)
            || policy.cwd.as_deref() != leased
            || policy.runtime_mode != target.runtime_mode
            || policy.interaction_mode != target.interaction_mode
            || loaded.run.provider_instance_id != target.instance_id
            || loaded.run.model_selection.instance_id != target.instance_id
            || loaded.run.model_selection.model != target.model
            || loaded.provider_thread.driver != target.driver
            || loaded.provider_thread.provider_instance_id != target.instance_id
        {
            return Err("The account, model or folder changed. Review the destination and send a new instruction.".to_owned());
        }
        self.inner
            .host
            .check_import(&loaded.thread.id, destination, true)
            .await
    }

    /// Gives the run and its thread a model that the account has. False: the start ended here.
    async fn choose_offered_model(&self, loaded: &mut Loaded) -> Result<bool, Failure> {
        let before = loaded.run.model_selection.clone();
        let offered = self.inner.host.offered_selection(&before).await;
        // A move was confirmed for this exact model. Older, unrelated chat imports have no such choice.
        let offered = match offered {
            Ok(Some(_)) if loaded.thread.imported_turn.is_some() => Err(format!(
                "The chosen account no longer offers {}. Choose a model before continuing.",
                before.model
            )),
            other => other,
        };
        let selection = match offered {
            Ok(None) => return Ok(true),
            Ok(Some(selection)) => selection,
            Err(message) => {
                let refusal = Refusal {
                    signal: "models-unknown",
                    title: "Turn failed to start",
                    class: "provider_error",
                    message,
                    code: None,
                };
                self.refuse(loaded, refusal).await?;
                return Ok(false);
            }
        };
        loaded.run.model_selection = selection.clone();
        loaded.thread.model_selection = selection.clone();
        let run = loaded.run.clone();
        let mut run_meta = self.meta(&run.thread_id)?;
        run_meta.run_id = Some(run.id.clone());
        let thread_meta = self.meta(&run.thread_id)?;
        let guard = Guard::RunCurrent {
            thread_id: run.thread_id.clone(),
            run_id: run.id.clone(),
            active_attempt_id: loaded.attempt.id.clone(),
            expected_status: record(Value::from("starting"))?,
        };
        let now = self.inner.env.clock.now();
        self.inner.sessions.barrier(&run.thread_id).await;
        let store = &self.inner.env.store;
        let written = store.transact(move |tx| {
            let mut events = Vec::new();
            // The person may have chosen another one meanwhile, for the next message.
            if let Some(mut thread) = reads::thread(tx.conn(), &run.thread_id)?
                && thread.model_selection == before
            {
                thread.model_selection = selection;
                thread.updated_at = now;
                let kind = ThreadEvent::ThreadModelSelectionUpdated;
                events.push(thread_meta.event(EventBody::Thread(kind, Box::new(thread))));
            }
            events.push(run_meta.event(EventBody::RunUpdated(Box::new(run))));
            tx.write(Write {
                events,
                guards: vec![guard],
                ..Write::default()
            })
        });
        Ok(written.await?.is_some())
    }

    /// The row that ends a start without a provider turn.
    async fn write_before_start(&self, loaded: &Loaded, outcome: Outcome<'_>) -> Result<(), Error> {
        let now = self.inner.env.clock.now();
        let run = &loaded.run;
        let status = outcome.status;
        let mut item = json!({
            "id": signal_item_id(&run.id, outcome.signal),
            "threadId": run.thread_id,
            "runId": run.id,
            "nodeId": loaded.root.id,
            "providerThreadId": outcome.item_provider_thread_id,
            "providerTurnId": null,
            "nativeItemRef": null,
            "parentItemId": null,
            "ordinal": after_run_rows(&loaded.run_items, &run.id),
            "status": status,
            "startedAt": now,
            "completedAt": now,
            "updatedAt": now,
        });
        if let (Some(item), Value::Object(fields)) = (item.as_object_mut(), outcome.item) {
            item.extend(fields);
        }
        let item: OrchestrationV2TurnItem = record(item)?;
        let meta = || -> Result<EventMeta, Error> {
            let mut meta = self.meta(&run.thread_id)?;
            meta.run_id = Some(run.id.clone());
            meta.node_id = Some(loaded.root.id.clone());
            meta.provider_instance_id = Some(outcome.provider_instance_id.clone());
            Ok(meta)
        };
        let mut events = vec![meta()?.event(EventBody::TurnItemUpdated(Box::new(item)))];
        let mut settled = run.clone();
        settled.status = record(Value::from(status))?;
        settled.completed_at = Some(now);
        let mut attempt = loaded.attempt.clone();
        attempt.status = record(Value::from(status))?;
        attempt.completed_at = Some(now);
        let mut node = loaded.root.clone();
        node.status = record(Value::from(status))?;
        node.completed_at = Some(now);
        if outcome.started {
            settled.started_at = Some(now);
            attempt.started_at = Some(now);
            node.started_at = Some(now);
        }
        events.push(meta()?.event(EventBody::RunUpdated(Box::new(settled))));
        events.push(meta()?.event(EventBody::RunAttemptUpdated(Box::new(attempt))));
        events.push(meta()?.event(EventBody::NodeUpdated(Box::new(node))));
        if let Some(thread) = outcome.provider_thread {
            events.push(meta()?.event(EventBody::ProviderThreadUpdated(Box::new(thread))));
        }
        let written = self
            .write_if_current(
                &run.thread_id,
                &run.id,
                &loaded.attempt.id,
                "starting",
                events,
                None,
            )
            .await?;
        if written {
            self.inner.launches.finish(&loaded.attempt.id, false);
        }
        Ok(())
    }

    async fn refuse(&self, loaded: &Loaded, refusal: Refusal<'_>) -> Result<(), Error> {
        let item = json!({
            "type": "error",
            "title": refusal.title,
            "failure": provider_failure(&BridgeFailure {
                class: Some(record(Value::from(refusal.class))?),
                message: Some(&refusal.message),
                code: refusal.code,
                ..BridgeFailure::default()
            }),
        });
        self.write_before_start(
            loaded,
            Outcome {
                signal: refusal.signal,
                status: "failed",
                item_provider_thread_id: Some(loaded.provider_thread.id.to_string()),
                provider_instance_id: loaded.run.provider_instance_id.clone(),
                item,
                provider_thread: None,
                started: false,
            },
        )
        .await?;
        Ok(())
    }

    /// The provider thread once nothing works on it.
    fn rested(&self, thread: &OrchestrationV2ProviderThread) -> OrchestrationV2ProviderThread {
        let mut rested = thread.clone();
        if wire(&rested.status) != "error" {
            let status = if rested.native_thread_ref.is_none() {
                "not_loaded"
            } else {
                "idle"
            };
            if let Ok(status) = record(Value::from(status)) {
                rested.status = status;
            }
        }
        rested.updated_at = self.inner.env.clock.now();
        rested
    }

    async fn retire_side_chat(
        &self,
        loaded: &Loaded,
        handoffs: &[OrchestrationV2ContextHandoff],
    ) -> Result<bool, Error> {
        let run = &loaded.run;
        let mut events = Vec::with_capacity(handoffs.len());
        for handoff in handoffs {
            let mut retired = handoff.clone();
            retired.status = record(Value::from("superseded"))?;
            retired.updated_at = self.inner.env.clock.now();
            let mut meta = self.meta(&run.thread_id)?;
            meta.run_id = Some(run.id.clone());
            meta.provider_instance_id = Some(run.provider_instance_id.clone());
            events.push(meta.event(EventBody::ContextHandoffUpdated(Box::new(retired))));
        }
        self.write_if_current(
            &run.thread_id,
            &run.id,
            &loaded.attempt.id,
            "starting",
            events,
            None,
        )
        .await
    }

    /// Requests that end here: too long, a sign-out typed as a command, nothing to compact.
    async fn refuse_before_opening(
        &self,
        loaded: &Loaded,
        message: &OrchestrationV2ConversationMessage,
    ) -> Result<bool, Failure> {
        let expanded = expand_for_provider(&message.text);
        if expanded.encode_utf16().count() > MAX_INPUT_CHARS {
            self.refuse(
                loaded,
                Refusal {
                    signal: "expanded-input-too-long",
                    title: "Message is too long",
                    class: "validation_error",
                    message: "Message exceeds 120,000 characters after expanding quotes. Shorten it and try again.".to_owned(),
                    code: None,
                },
            )
            .await?;
            return Ok(true);
        }
        if !message.attachments.is_empty() || !message.text.trim_start().starts_with('/') {
            return Ok(false);
        }
        let empty_compaction = loaded.prompts.empty_compaction;
        // Preparation may select a new provider; account commands still target the last
        // native session.
        let native: Vec<_> = loaded
            .provider_threads
            .iter()
            .filter(|thread| thread.owner_node_id.is_none() && thread.native_thread_ref.is_some())
            .collect();
        let previous = loaded
            .runs
            .iter()
            .filter(|run| {
                run.ordinal < loaded.run.ordinal
                    && run
                        .provider_thread_id
                        .as_ref()
                        .is_some_and(|id| native.iter().any(|thread| &thread.id == id))
            })
            .max_by_key(|run| run.ordinal);
        let wanted = previous
            .and_then(|run| run.provider_thread_id.as_ref())
            .or(loaded.thread.active_provider_thread_id.as_ref())
            .unwrap_or(&loaded.provider_thread.id);
        let native = native.into_iter().find(|thread| &thread.id == wanted);
        let instance = native.map_or_else(
            || loaded.run.provider_instance_id.clone(),
            |thread| thread.provider_instance_id.clone(),
        );
        let signed_out = if empty_compaction {
            None
        } else {
            let sent_by_person =
                wire(&message.created_by) == "user" && message.scheduled_task_id.is_none();
            let handled = self
                .inner
                .host
                .prompt_command(&instance, &prompt_text(message), sent_by_person)
                .await;
            let Some(handled) = handled else {
                return Ok(false);
            };
            Some(handled)
        };
        let failed = match &signed_out {
            None => Some((
                "validation_error",
                "Start a conversation before compacting this thread.".to_owned(),
            )),
            Some(Err(detail)) => Some(("permission_error", detail.clone())),
            Some(Ok(())) => None,
        };
        let signal = if empty_compaction {
            "empty-compaction"
        } else {
            "provider-sign-out"
        };
        let item = match &failed {
            Some((class, text)) => json!({
                "type": "error",
                "title": if empty_compaction { "Cannot compact an empty thread" } else { "Provider sign-out failed" },
                "failure": provider_failure(&BridgeFailure {
                    class: Some(record(Value::from(*class))?),
                    message: Some(text),
                    ..BridgeFailure::default()
                }),
            }),
            None => json!({
                "type": "command_execution",
                "title": "Provider signed out",
                "input": message.text.trim(),
                "output": "Provider signed out",
                "exitCode": 0,
            }),
        };
        let provider_thread = self.rested(&loaded.provider_thread);
        self.write_before_start(
            loaded,
            Outcome {
                signal,
                status: if failed.is_some() {
                    "failed"
                } else {
                    "completed"
                },
                item_provider_thread_id: Some(
                    native
                        .map_or(&loaded.provider_thread.id, |thread| &thread.id)
                        .to_string(),
                ),
                provider_instance_id: instance,
                item,
                provider_thread: Some(provider_thread),
                started: true,
            },
        )
        .await?;
        Ok(true)
    }

    /// A run that ended without stopping its provider leaves a turn the session still works on.
    async fn recover_abandoned_turns(
        &self,
        loaded: &Loaded,
        session_id: &ProviderSessionId,
        will_retry: bool,
    ) -> Result<bool, Failure> {
        let abandoned = loaded.abandoned_turns();
        let Some((last, _)) = abandoned.last() else {
            return Ok(true);
        };
        let thread_id = &loaded.thread.id;
        if let Some(session) = self.inner.sessions.get(session_id, thread_id).await {
            let interrupted =
                tokio::time::timeout(INTERRUPT_LIMIT, session.interrupt(last.id.clone(), true))
                    .await;
            let failed = match interrupted {
                Ok(Ok(())) => None,
                Ok(Err(error)) if error.kind == ProviderErrorKind::NothingToInterrupt => None,
                Ok(Err(error)) => Some(Error::Provider(error)),
                Err(_) => Some(Error::Provider(ProviderError::new(
                    ProviderErrorKind::InterruptTimeout,
                    "The provider did not stop in time.",
                ))),
            };
            if let Some(error) = failed {
                if will_retry {
                    return Err(error.into());
                }
                self.refuse(
                    loaded,
                    Refusal {
                        signal: "provider-turn-recovery-failure",
                        title: "Provider turn recovery failed",
                        class: "provider_error",
                        message: failure_text(&error),
                        code: None,
                    },
                )
                .await?;
                return Ok(false);
            }
        }
        let now = self.inner.env.clock.now();
        let mut events = Vec::with_capacity(abandoned.len());
        for (turn, run) in abandoned {
            let mut stopped = turn.clone();
            stopped.status = record(Value::from("interrupted"))?;
            stopped.completed_at = Some(now);
            let mut meta = self.meta(thread_id)?;
            meta.run_id = Some(run.id.clone());
            meta.node_id = Some(turn.node_id.clone());
            meta.provider_instance_id = Some(run.provider_instance_id.clone());
            events.push(meta.event(EventBody::ProviderTurnUpdated(Box::new(stopped))));
        }
        Ok(self
            .write_if_current(
                thread_id,
                &loaded.run.id,
                &loaded.attempt.id,
                "starting",
                events,
                None,
            )
            .await?)
    }

    /// The ordinal of the checkpoint this run's baseline can be copied from.
    async fn baseline_source(&self, loaded: &Arc<Loaded>) -> Result<Option<u64>, Error> {
        let loaded = Arc::clone(loaded);
        self.inner
            .env
            .store
            .read(move |conn| {
                let run = &loaded.run;
                let mut owners: Vec<Option<RunId>> = Vec::new();
                let mut earlier = loaded
                    .runs
                    .iter()
                    .rev()
                    .filter(|other| other.ordinal < run.ordinal);
                for ordinal in (0..run.ordinal).rev() {
                    let Some(previous) = earlier.next().filter(|run| run.ordinal == ordinal) else {
                        break;
                    };
                    let status = wire(&previous.status);
                    if status == "cancelled" && previous.checkpoint_id.is_none() {
                        let prompt = reads::turn_item(
                            conn,
                            &ids::user_turn_item(&previous.user_message_id),
                        )?;
                        if let Some(OrchestrationV2TurnItem::UserMessage(prompt)) = prompt
                            && wire(&prompt.input_intent) == "promoted_queued_to_steer"
                        {
                            owners.push(prompt.run_id.clone());
                            continue;
                        }
                    }
                    let owned = !owners.is_empty()
                        && owners
                            .iter()
                            .all(|owner| owner.as_ref() == Some(&previous.id))
                        && matches!(status.as_str(), "completed" | "interrupted" | "cancelled");
                    let checkpoint = match previous.checkpoint_id.as_ref().filter(|_| owned) {
                        Some(id) => reads::checkpoint(conn, id)?,
                        None => None,
                    };
                    return Ok(checkpoint
                        .is_some_and(|checkpoint| {
                            wire(&checkpoint.status) == "ready"
                                && checkpoint.run_id.as_ref() == Some(&previous.id)
                                && checkpoint.app_run_ordinal == Some(ordinal)
                        })
                        .then_some(ordinal));
                }
                Ok(None)
            })
            .await
    }

    /// The snapshot of the workspace before the turn. A restarted run may already have edited
    /// it, so it keeps what it has; a side chat would capture its parent's edits.
    async fn run_baseline(&self, loaded: &Arc<Loaded>) -> Result<(), Error> {
        if loaded.run.started_at.is_some() || loaded.thread.lineage.side_chat == Some(true) {
            return Ok(());
        }
        let source = self.baseline_source(loaded).await?;
        self.capture_baseline(
            &loaded.scope,
            loaded.run.ordinal.saturating_sub(1),
            source,
            &loaded.thread,
        )
        .await;
        Ok(())
    }

    fn open_request(
        start: &Start,
        provider_thread: Option<OrchestrationV2ProviderThread>,
        initial_native_thread_id: Option<String>,
    ) -> OpenSession {
        let loaded = &start.loaded;
        let thread = &loaded.thread;
        OpenSession {
            thread_id: thread.id.clone(),
            provider_session_id: start.session_id.clone(),
            model_selection: loaded.run.model_selection.clone(),
            runtime_policy: start.policy.clone(),
            provider_thread: provider_thread.map(Box::new),
            resume_from_session: loaded.session.clone().map(Box::new),
            initial_native_thread_id,
            imported_native_session: starts_import(loaded),
            fork_native_session: false,
            restart_continuation_run_id: loaded
                .run
                .restart_continuation_of_run_id
                .is_some()
                .then(|| loaded.run.id.clone()),
        }
    }

    async fn open(&self, start: &Start, request: OpenSession) -> Result<OpenedSession, Error> {
        self.inner
            .sessions
            .open(&start.loaded.run.provider_instance_id, request)
            .await
    }

    /// A failed load ends the run, or the effect is tried again.
    async fn load_failed(&self, start: &Start, error: Error) -> Result<(), Failure> {
        if start.will_retry {
            return Err(error.into());
        }
        self.refuse(
            &start.loaded,
            Refusal {
                signal: "provider-thread-load-failure",
                title: "Provider turn failed to start",
                class: "provider_error",
                message: failure_text(&error),
                code: None,
            },
        )
        .await?;
        Ok(())
    }

    async fn open_failed(&self, start: &Start, error: Error) -> Result<(), Failure> {
        let sign_in = provider_kind(&error) == Some(ProviderErrorKind::SignInRequired);
        if start.will_retry && !sign_in {
            return Err(error.into());
        }
        self.refuse(
            &start.loaded,
            Refusal {
                signal: "provider-session-open-failure",
                title: "Provider session failed to open",
                class: "provider_error",
                message: failure_text(&error),
                code: None,
            },
        )
        .await?;
        Ok(())
    }

    /// The native session of the run: resumed, forked, or fresh with the history handed over.
    /// `None`: the start ended here.
    async fn load_thread(&self, start: &Start) -> Result<Option<Opened>, Failure> {
        let loaded = &start.loaded;
        if let Some(cwd) = &start.policy.cwd
            && !tokio::fs::metadata(cwd)
                .await
                .is_ok_and(|found| found.is_dir())
        {
            self.refuse(
                loaded,
                Refusal {
                    signal: "provider-session-open-failure",
                    title: "Provider session failed to open",
                    class: "provider_error",
                    message: format!(
                        "This thread's workspace folder no longer exists or is not a directory: {cwd}"
                    ),
                    code: Some(WORKSPACE_MISSING),
                },
            )
            .await?;
            return Ok(None);
        }
        if let Some(transfer) = loaded.native_fork().cloned() {
            return self.fork_thread(start, &transfer).await;
        }
        let stored = loaded.provider_thread.clone();
        let broken = wire(&stored.status) == "error";
        let native = native_thread_id(&stored);
        if native.is_none() {
            return match self
                .open(start, Self::open_request(start, Some(stored), None))
                .await
            {
                Ok(session) => Ok(Some(Opened::plain(session))),
                Err(error) => {
                    self.open_failed(start, error).await?;
                    Ok(None)
                }
            };
        }
        let lacks_kept = start.rewound.is_none()
            && !self
                .inner
                .sessions
                .adapter(&loaded.run.provider_instance_id)
                .is_some_and(|adapter| {
                    adapter
                        .capabilities()
                        .checkpointing
                        .provider_can_rollback_conversation
                })
            && loaded.native_session_misses_kept_turns();
        let unprompted = lacks_kept && loaded.native_session_unprompted();
        let uncertain = loaded.uncertain_delivery();
        let rejected = self.rejected_history(start).await?;
        if rejected && self.has_background_work(start).await {
            self.load_failed(start, background_work()).await?;
            return Ok(None);
        }
        // A session that is still open for a broken conversation would go on in it.
        if uncertain || (lacks_kept && !unprompted) || rejected || broken {
            return self.fresh_session(start).await;
        }
        let resumed = self
            .open(start, Self::open_request(start, Some(stored), native))
            .await;
        let session = match resumed {
            Ok(session) => session,
            Err(error) => {
                return match provider_kind(&error) {
                    Some(ProviderErrorKind::ResumeThread) => self.fresh_session(start).await,
                    Some(ProviderErrorKind::ThreadInUse) => {
                        self.load_failed(start, error).await?;
                        Ok(None)
                    }
                    _ => {
                        self.open_failed(start, error).await?;
                        Ok(None)
                    }
                };
            }
        };
        if lacks_kept {
            let recovery = self.recovery(start).await?;
            if !self
                .write_if_current(
                    &loaded.thread.id,
                    &loaded.run.id,
                    &loaded.attempt.id,
                    "starting",
                    recovery.events,
                    None,
                )
                .await?
            {
                return Ok(None);
            }
            return Ok(Some(Opened {
                extra: recovery.handoff,
                fell_back: true,
                recovery_item: recovery.item,
                ..Opened::plain(session)
            }));
        }
        if self.history_fits(start, &session).await? {
            return Ok(Some(Opened::plain(session)));
        }
        if self.has_background_work(start).await {
            self.load_failed(start, background_work()).await?;
            return Ok(None);
        }
        self.fresh_session(start).await
    }

    async fn has_background_work(&self, start: &Start) -> bool {
        let Some(session) = self
            .inner
            .sessions
            .get(&start.session_id, &start.loaded.thread.id)
            .await
        else {
            return false;
        };
        crate::sessions::has_background_work(session.as_ref()).await
    }

    /// The native resume can succeed while stored input still rejects every codex turn.
    async fn rejected_history(&self, start: &Start) -> Result<bool, Error> {
        let loaded = &start.loaded;
        if loaded.provider_thread.driver.as_str() != "codex" {
            return Ok(false);
        }
        let Some(previous) = loaded.unfinished_delivered_run() else {
            return Ok(false);
        };
        let (thread_id, run_id) = (loaded.thread.id.clone(), previous.id.clone());
        let items = self
            .inner
            .env
            .store
            .read(move |conn| View::new(conn).run_turn_items(&thread_id, &run_id))
            .await?;
        Ok(items.iter().any(|item| {
            matches!(item, OrchestrationV2TurnItem::Error(error)
                if error.node_id == previous.root_node_id
                    && (error.failure.code.as_deref() == Some("invalid_encrypted_content")
                        || error.failure.message.contains("invalid_encrypted_content")))
        }))
    }

    /// Whether the history that waits still fits in the resumed session, or else would not fit
    /// in a fresh one either. False: a fresh session is worth it.
    async fn history_fits(&self, start: &Start, session: &OpenedSession) -> Result<bool, Failure> {
        let mut resumed = (*session.provider_thread).clone();
        resumed.id = start.loaded.provider_thread.id.clone();
        let retry = self.retry_handoff(start, &resumed, false).await?;
        let mut handoffs = start.handoffs.clone();
        handoffs.extend(retry.handoff);
        if self
            .fits(start, &handoffs, &resumed, start.slash_command)
            .await?
        {
            return Ok(true);
        }
        let mut fresh = resumed.clone();
        fresh.native_thread_ref = None;
        let recovery = match &start.rewound {
            Some(rewound) => Some(rewound.clone()),
            None => self.recovery(start).await?.handoff,
        };
        let handoffs = with_recovery(start, recovery);
        // A fresh session that cannot take it either is no better: keep the resumed one.
        Ok(!self.fits(start, &handoffs, &fresh, false).await?)
    }

    async fn fits(
        &self,
        start: &Start,
        handoffs: &[OrchestrationV2ContextHandoff],
        target: &OrchestrationV2ProviderThread,
        defer_inline: bool,
    ) -> Result<bool, Error> {
        if handoffs.is_empty() {
            return Ok(true);
        }
        let budget = self.budget(start, target, &[]).await?;
        let native = Native::of(&start.loaded, target);
        let injects = target.driver.as_str() == "codex";
        Ok(!matches!(
            delivery::prepare(
                handoffs,
                target,
                budget,
                defer_inline,
                injects,
                &native.delivered_items
            ),
            Err(Refused::Budget)
        ))
    }

    /// The fresh session that takes over when the native one cannot be resumed.
    async fn fresh_session(&self, start: &Start) -> Result<Option<Opened>, Failure> {
        let loaded = &start.loaded;
        if !self.still(loaded, "starting").await? {
            return Ok(None);
        }
        let stored = &loaded.provider_thread;
        // Until a replacement starts, a retry must not resume or prompt the abandoned native
        // session, even when opening the replacement fails.
        if wire(&stored.status) != "error" {
            let mut abandoned = stored.clone();
            abandoned.status = record(Value::from("error"))?;
            abandoned.updated_at = self.inner.env.clock.now();
            let mut meta = self.meta(&loaded.thread.id)?;
            meta.driver = Some(stored.driver.clone());
            meta.provider_instance_id = Some(stored.provider_instance_id.clone());
            let events = vec![meta.event(EventBody::ProviderThreadUpdated(Box::new(abandoned)))];
            if !self
                .write_if_current(
                    &loaded.thread.id,
                    &loaded.run.id,
                    &loaded.attempt.id,
                    "starting",
                    events,
                    None,
                )
                .await?
            {
                return Ok(None);
            }
        }
        self.forget(start).await?;
        let mut blank = stored.clone();
        blank.native_thread_ref = None;
        let session = match self
            .open(start, Self::open_request(start, Some(blank), None))
            .await
        {
            Ok(session) => session,
            Err(error) => {
                self.load_failed(start, error).await?;
                return Ok(None);
            }
        };
        if session.provider_thread.native_thread_ref.is_some()
            && native_thread_id(&session.provider_thread) == native_thread_id(stored)
        {
            // Never retried. Forget the load first, or the next turn would skip resume and
            // start on the reused session without this error or the recovery handoff.
            self.forget(start).await?;
            self.refuse(
                loaded,
                Refusal {
                    signal: "provider-thread-load-failure",
                    title: "Provider turn failed to start",
                    class: "provider_error",
                    message: "the provider returned its existing session when asked for a fresh one, so the conversation context could not be moved to a new session".to_owned(),
                    code: None,
                },
            )
            .await?;
            return Ok(None);
        }
        let recovery = self.recovery(start).await?;
        if !self
            .write_if_current(
                &loaded.thread.id,
                &loaded.run.id,
                &loaded.attempt.id,
                "starting",
                recovery.events,
                None,
            )
            .await?
        {
            return Ok(None);
        }
        Ok(Some(Opened {
            extra: recovery.handoff,
            fell_back: true,
            recovery_item: recovery.item,
            ..Opened::plain(session)
        }))
    }

    /// Drops the loaded native thread, so the next open does not reuse it.
    async fn forget(&self, start: &Start) -> Result<(), Error> {
        if self.inner.sessions.is_live(&start.session_id) {
            self.inner
                .sessions
                .detach(&start.session_id, &start.loaded.thread.id, None)
                .await?;
        }
        Ok(())
    }

    /// A native fork of the source thread, or a fresh session that is handed its history.
    async fn fork_thread(
        &self,
        start: &Start,
        transfer: &OrchestrationV2ContextTransfer,
    ) -> Result<Option<Opened>, Failure> {
        let loaded = &start.loaded;
        let source = self.fork_source(transfer).await?;
        let Some(source) = source else {
            return invalid(format!(
                "Native fork transfer {} has no source provider execution.",
                transfer.id
            ));
        };
        let mut blank = loaded.provider_thread.clone();
        blank.forked_from = None;
        let mut failure = None;
        let status = wire(&source.run.status);
        let busy = source
            .runs
            .iter()
            .any(|run| run.ordinal > source.run.ordinal && is_active_run(run));
        let capabilities = self
            .inner
            .sessions
            .adapter(&loaded.run.provider_instance_id)
            .map(|adapter| adapter.capabilities());
        let busy_fork = capabilities.is_some_and(|capabilities| {
            capabilities.threads.can_fork_while_source_running == Some(true)
                && (source
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.native_turn_ref.is_some())
                    || !capabilities.turns.exposes_native_turn_id)
        });
        if (status == "completed" || status == "waiting") && (!busy || busy_fork) {
            let mut unopened = blank.clone();
            unopened.native_thread_ref = None;
            let session = match self
                .open(start, Self::open_request(start, Some(unopened), None))
                .await
            {
                Ok(session) => session,
                Err(error) => {
                    self.open_failed(start, error).await?;
                    return Ok(None);
                }
            };
            let forked = session
                .session
                .fork(ForkInput {
                    source_provider_thread: Box::new(source.provider_thread.clone()),
                    target_thread_id: loaded.thread.id.clone(),
                    source_turns: source.kept_turns.clone(),
                    provider_turn_id: source.turn.as_ref().map(|turn| turn.id.clone()),
                    model_selection: Some(loaded.run.model_selection.clone()),
                    runtime_policy: Some(start.policy.clone()),
                })
                .await;
            match forked {
                Ok(thread) => {
                    return Ok(Some(Opened::plain(OpenedSession {
                        provider_thread: Box::new(thread),
                        ..session
                    })));
                }
                Err(error) => {
                    if start.will_retry {
                        return Err(error.into());
                    }
                    if !self.still(loaded, "starting").await? {
                        return Ok(None);
                    }
                    tracing::warn!(run_id = %loaded.run.id, %error, "Starting a native fork in a fresh native session");
                    failure = Some(failure_text(&Error::Provider(error)));
                    // The failed fork may have left the session half switched.
                    self.forget(start).await?;
                }
            }
        }
        let handoff = self.fork_handoff(start, transfer, &source).await?;
        blank.native_thread_ref = None;
        let session = match self
            .open(start, Self::open_request(start, Some(blank), None))
            .await
        {
            Ok(session) => session,
            Err(error) => {
                self.load_failed(start, error).await?;
                return Ok(None);
            }
        };
        self.write_portable_fork(start, transfer, &handoff, failure)
            .await?;
        Ok(Some(Opened {
            extra: Some(handoff),
            portable_fork: true,
            ..Opened::plain(session)
        }))
    }
}

fn is_slash(message: &OrchestrationV2ConversationMessage) -> bool {
    wire(&message.role) == "user" && delivery::is_slash_command(&message.text)
}

fn background_work() -> Error {
    Error::Provider(ProviderError::new(
        ProviderErrorKind::TurnStart,
        BACKGROUND_WORK,
    ))
}

/// Delivery ranks later handoffs as newer history: pending handoffs of earlier runs predate the
/// summary, this run's own are newer and stay last.
fn with_recovery(
    start: &Start,
    recovery: Option<OrchestrationV2ContextHandoff>,
) -> Vec<OrchestrationV2ContextHandoff> {
    let Some(recovery) = recovery else {
        return start.handoffs.clone();
    };
    if start
        .rewound
        .as_ref()
        .is_some_and(|rewound| rewound.id == recovery.id)
    {
        return start.handoffs.clone();
    }
    let run_id = &start.loaded.run.id;
    let mut handoffs: Vec<_> = start
        .handoffs
        .iter()
        .filter(|handoff| &handoff.target_run_id != run_id)
        .cloned()
        .collect();
    handoffs.push(recovery);
    handoffs.extend(
        start
            .handoffs
            .iter()
            .filter(|handoff| &handoff.target_run_id == run_id)
            .cloned(),
    );
    handoffs
}

impl Opened {
    fn plain(session: OpenedSession) -> Self {
        Self {
            session,
            extra: None,
            fell_back: false,
            portable_fork: false,
            recovery_item: None,
        }
    }
}

mod history;
mod send;
