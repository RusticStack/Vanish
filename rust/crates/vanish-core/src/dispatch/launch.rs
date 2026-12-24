//! Starting a thread: claim it with its first message, make its workspace, run the project's
//! setup script, release the run (`ThreadLaunchService.ts`).
//!
//! Nothing is resumed when the server starts: recovery ends the runs a restart caught in
//! preparation, and a client that repeats a launch under its command id takes it up again.

mod branch;
mod check;
mod host;
mod prepare;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use vanish_contracts::{
    ChatAttachment, CommandId, MessageId, ModelSelection, OrchestrationMessageContext,
    OrchestrationV2Actor, OrchestrationV2AppThread, OrchestrationV2CreationSource,
    OrchestrationV2DelegatedFrom, OrchestrationV2LinkOrigin, OrchestrationV2LinkedSender,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2ThreadReference,
    ProjectId, ProviderInteractionMode, RunId, RuntimeMode, ScheduledTaskId, ThreadGroup, ThreadId,
    ThreadToolOverrides,
};
use vanish_setup::WorktreeSetups;

pub use host::{
    BranchNameRequest, LaunchHost, MayRun, OutputLine, SetupExit, SetupScript, SetupScriptRequest,
};
pub use vanish_contracts::OrchestrationV2ThreadLaunchWorkspaceStrategy as WorkspaceStrategy;

use super::Dispatcher;
use crate::decide::View;
use crate::model::{
    Command, DispatchOptions, DispatchResult, DomainEvent, Error, EventExt, IdRequest,
    ProjectRecord, ReceiptStatus,
};
use crate::threads::instance_enabled;
pub(super) use check::blocking;
use prepare::{Preparation, PreparedMessage};
#[derive(Debug, Clone)]
pub struct InitialMessage {
    pub message_id: Option<MessageId>,
    pub scheduled_task_id: Option<ScheduledTaskId>,
    pub sender_thread_id: Option<ThreadId>,
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    pub text: String,
    pub attachments: Vec<ChatAttachment>,
    pub context: Option<OrchestrationMessageContext>,
    /// Ask the first run for a result as data matching this JSON Schema.
    pub output_schema: Option<IndexMap<String, Value>>,
}

#[derive(Debug, Clone)]
pub struct LaunchInput {
    pub command_id: CommandId,
    pub thread_id: Option<ThreadId>,
    pub reuse_existing_thread: bool,
    /// When the client began to check the project, for the setup card's timing.
    pub project_check_started_at: Option<String>,
    pub project_id: ProjectId,
    pub title: String,
    pub review_pull_request:
        Option<vanish_contracts::OrchestrationV2CommandThreadCreateReviewPullRequest>,
    pub generate_title: bool,
    /// The caller chose `title`, so a first message keeps it.
    pub title_renamed: bool,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub tool_overrides: Option<ThreadToolOverrides>,
    pub group: Option<ThreadGroup>,
    pub workspace_strategy: WorkspaceStrategy,
    pub initial_message: Option<InitialMessage>,
    pub imported_native_thread:
        Option<vanish_contracts::OrchestrationV2CommandThreadCreateImportedNativeThread>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    pub launched_from: Option<OrchestrationV2ThreadReference>,
    pub workflow_run: Option<vanish_contracts::OrchestrationV2WorkflowOrigin>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Launched {
    pub thread_id: ThreadId,
    /// The run of the first message.
    pub run_id: Option<RunId>,
    /// The launch's last write was accepted before this call.
    pub resumed: bool,
    pub sequence: Option<u64>,
}

/// Why a launch failed. `operation` is one of `ThreadLaunchError`'s operations, or the tag
/// of the two base errors a client shows on their own.
#[derive(Debug, Clone, thiserror::Error)]
#[error("Thread launch failed during {operation}: {detail}")]
pub struct LaunchError {
    pub operation: &'static str,
    pub detail: String,
    pub thread_id: Option<ThreadId>,
    /// The new thread's id exists already, so the client picks another.
    pub thread_id_taken: bool,
    /// Nothing of the first message was stored, so the uploads claimed for it have no owner.
    pub not_accepted: bool,
}

impl LaunchError {
    fn new(operation: &'static str, detail: impl ToString, thread_id: Option<&ThreadId>) -> Self {
        Self {
            operation,
            detail: detail.to_string(),
            thread_id: thread_id.cloned(),
            thread_id_taken: false,
            not_accepted: false,
        }
    }

    /// Refused before anything was dispatched.
    fn early(operation: &'static str, detail: impl ToString) -> Self {
        Self {
            not_accepted: true,
            ..Self::new(operation, detail, None)
        }
    }

    /// What a refused command says about the first message.
    fn refused_with(mut self, error: &Error) -> Self {
        let creating = self.operation == "create-thread";
        self.thread_id_taken = creating && matches!(error, Error::ThreadAlreadyExists { .. });
        // Under create-thread a projection can fail after the message is committed.
        self.not_accepted = (creating || self.operation == "dispatch-message")
            && !(creating && matches!(error, Error::Projection { .. }))
            && matches!(
                error,
                Error::CommandRejected { .. }
                    | Error::ThreadAlreadyExists { .. }
                    | Error::Projection { .. }
                    | Error::ProviderAdapter { .. }
                    | Error::CommandPreviouslyRejected { .. }
                    | Error::CommandIdConflict { .. }
                    | Error::CommandTypeConflict { .. }
                    | Error::SubagentThreadReadOnly { .. }
                    | Error::ThreadMoved { .. }
                    | Error::ThreadAboveModeLimit { .. }
                    | Error::ProviderSelectionBusy { .. }
                    | Error::SteerBlockedByQuestion { .. }
            );
        self
    }
}

fn told(error: &Error) -> String {
    error.receipt_message()
}

/// Clones share the launches that are under way.
#[derive(Clone)]
pub struct Launches {
    dispatcher: Dispatcher,
    host: Arc<dyn LaunchHost>,
    setups: WorktreeSetups,
    /// The launches whose workspace is being prepared, so that a repeat does not do it twice.
    reserved: Arc<Mutex<HashSet<CommandId>>>,
}

/// One launch's claim on preparing its workspace.
struct Reservation {
    reserved: Arc<Mutex<HashSet<CommandId>>>,
    command_id: CommandId,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.reserved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.command_id);
    }
}

/// A command as a client would send it.
fn command(value: Value) -> Result<Command, Error> {
    serde_json::from_value(value).map_err(|error| Error::StoredRecord {
        table: "launch",
        cause: error.to_string(),
    })
}

/// Sets the fields that are there.
fn set<T: serde::Serialize>(object: &mut Map<String, Value>, key: &str, value: Option<&T>) {
    if let Some(value) = value {
        object.insert(key.to_owned(), json!(value));
    }
}

fn created_run(result: &DispatchResult) -> Option<RunId> {
    result
        .stored_events
        .iter()
        .find_map(|stored| match &stored.event {
            DomainEvent::RunCreated(event) => Some(event.payload.id.clone()),
            _ => None,
        })
}

impl Launches {
    #[must_use]
    pub fn new(dispatcher: Dispatcher, host: Arc<dyn LaunchHost>, setups: WorktreeSetups) -> Self {
        dispatcher.use_workspaces(setups.clone(), host.task_folders());
        Self {
            dispatcher,
            host,
            setups,
            reserved: Arc::default(),
        }
    }

    async fn project(&self, project_id: &ProjectId) -> Result<Option<ProjectRecord>, Error> {
        let project_id = project_id.clone();
        self.dispatcher
            .env
            .store
            .read(move |conn| View::new(conn).project(&project_id))
            .await
    }

    async fn thread(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<OrchestrationV2AppThread>, Error> {
        let thread_id = thread_id.clone();
        self.dispatcher
            .env
            .store
            .read(move |conn| {
                Ok(View::new(conn)
                    .thread(&thread_id)?
                    .map(|thread| (*thread).clone()))
            })
            .await
    }

    async fn run(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<Option<OrchestrationV2Run>, Error> {
        let (thread_id, run_id) = (thread_id.clone(), run_id.clone());
        self.dispatcher
            .env
            .store
            .read(move |conn| {
                View::new(conn).run(&thread_id, &run_id)
            })
            .await
    }

    async fn dispatch(&self, value: Value) -> Result<DispatchResult, Error> {
        self.dispatcher
            .dispatch_with(command(value)?, DispatchOptions::default())
            .await
    }

    fn reserve(&self, command_id: &CommandId) -> Option<Reservation> {
        self.reserved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(command_id.clone())
            .then(|| Reservation {
                reserved: Arc::clone(&self.reserved),
                command_id: command_id.clone(),
            })
    }

    /// Claims the thread and its first message and prepares the workspace in the background.
    /// Repeating it under the same command id resumes it.
    ///
    /// # Errors
    ///
    /// Why the thread could not be claimed. Later failures are stored on its run.
    pub async fn launch(&self, input: LaunchInput) -> Result<Launched, LaunchError> {
        // The message commits a preparing run that only this call schedules, so a caller that
        // goes away must not stop the launch between the two.
        let launches = self.clone();
        let thread_id = input.thread_id.clone();
        tokio::spawn(async move { launches.claim(input).await })
            .await
            .unwrap_or_else(|error| {
                Err(LaunchError::new("create-thread", error, thread_id.as_ref()))
            })
    }

    async fn claim(&self, mut input: LaunchInput) -> Result<Launched, LaunchError> {
        // Scratch has no repository.
        if matches!(input.workspace_strategy, WorkspaceStrategy::Worktree(_))
            && self.host.is_scratch_project(&input.project_id).await
        {
            input.workspace_strategy = WorkspaceStrategy::Root(
                serde_json::from_value(json!({ "type": "root" }))
                    .map_err(|error| LaunchError::early("resolve-project", error))?,
            );
        }
        let unresolved = |detail: &str| LaunchError::early("resolve-project", detail);
        if let Some(why) = self.host.project_blocked(&input.project_id) {
            return Err(unresolved(&why));
        }
        let project = self
            .project(&input.project_id)
            .await
            .map_err(|error| unresolved(&told(&error)))?
            .ok_or_else(|| unresolved("Project not found."))?;
        if input.reuse_existing_thread && input.thread_id.is_none() {
            return Err(LaunchError::new(
                "update-thread",
                "Reusing an existing thread requires a thread id.",
                None,
            ));
        }
        let receipt = self
            .dispatcher
            .receipt(&input.command_id)
            .await
            .map_err(|error| LaunchError::early("read-receipt", told(&error)))?;
        let instance = &input.model_selection.instance_id;
        if receipt.is_none()
            && !instance_enabled(
                &self.dispatcher.env.settings.settings(),
                Some(&input.project_id),
                instance,
            )
        {
            return Err(LaunchError::early(
                "ThreadManagementProviderInstanceDisabledError",
                format!(
                    "Provider instance \"{instance}\" is disabled for project {}.",
                    input.project_id
                ),
            ));
        }
        // An accepted launch kept the thread id a retry without one needs.
        let reusable = receipt.as_ref().filter(|receipt| {
            input.thread_id.is_none()
                && receipt.status == ReceiptStatus::Accepted
                && receipt.command_type == "thread.create"
        });
        let candidate = match input
            .thread_id
            .clone()
            .or_else(|| reusable.and_then(|receipt| receipt.thread_id.clone()))
        {
            Some(thread_id) => thread_id,
            None => ThreadId::new(self.dispatcher.env.ids.allocate(IdRequest::Thread {
                fixture_name: None,
                project_id: Some(&input.project_id),
            }))
            .map_err(|error| LaunchError::new("create-thread", error, None))?,
        };
        let failed = |operation: &'static str, detail: String| {
            LaunchError::new(operation, detail, Some(&candidate))
        };
        if reusable.is_some() {
            let thread = self
                .thread(&candidate)
                .await
                .map_err(|error| failed("create-thread", told(&error)))?
                .ok_or_else(|| failed("create-thread", "Thread not found.".to_owned()))?;
            if thread.project_id != input.project_id {
                return Err(LaunchError {
                    not_accepted: true,
                    ..failed("resolve-project", "Project identity changed.".to_owned())
                });
            }
        }
        if input.reuse_existing_thread && receipt.is_none() {
            self.validate_reusable(&candidate, &input.project_id)
                .await
                .map_err(|detail| failed("update-thread", detail))?;
        }
        // A thread of a managed project gets a folder of its own, once.
        let mut strategy = input.workspace_strategy.clone();
        if matches!(strategy, WorkspaceStrategy::Root(_)) && receipt.is_none() {
            let text = input
                .initial_message
                .as_ref()
                .map_or(input.title.as_str(), |message| message.text.as_str());
            let folder = self
                .host
                .folder_for_thread(&input.project_id, &candidate, text)
                .await
                .map_err(|detail| failed("provision-worktree", detail))?;
            if let Some(path) = folder {
                strategy = serde_json::from_value(
                    json!({ "type": "existing_worktree", "worktreePath": path }),
                )
                .map_err(|error| failed("provision-worktree", error.to_string()))?;
            }
        }
        let branch = self.launch_branch(&strategy, &project.workspace_root).await;
        let worktree_path = match &strategy {
            WorkspaceStrategy::ExistingWorktree(existing) => Some(existing.worktree_path.clone()),
            _ => None,
        };
        let message = match &input.initial_message {
            Some(message) => Some(self.message_fields(&input, message, &candidate)?),
            None => None,
        };
        let claim = if input.reuse_existing_thread {
            json!({
                "type": "thread.metadata.update",
                "commandId": input.command_id,
                "threadId": candidate,
                "expectedEmpty": true,
            })
        } else {
            let mut claim = Map::new();
            for (key, value) in [
                ("type", json!("thread.create")),
                ("commandId", json!(input.command_id)),
                ("threadId", json!(candidate)),
                ("projectId", json!(input.project_id)),
                ("title", json!(input.title)),
                ("modelSelection", json!(input.model_selection)),
                ("runtimeMode", json!(input.runtime_mode)),
                ("interactionMode", json!(input.interaction_mode)),
                ("branch", json!(branch)),
                ("worktreePath", json!(worktree_path)),
                ("createdBy", json!(input.created_by)),
                ("creationSource", json!(input.creation_source)),
            ] {
                claim.insert(key.to_owned(), value);
            }
            set(
                &mut claim,
                "titleRenamed",
                input.title_renamed.then_some(&true),
            );
            set(
                &mut claim,
                "reviewPullRequest",
                input.review_pull_request.as_ref(),
            );
            set(&mut claim, "toolOverrides", input.tool_overrides.as_ref());
            set(&mut claim, "group", input.group.as_ref());
            set(
                &mut claim,
                "importedNativeThread",
                input.imported_native_thread.as_ref(),
            );
            set(&mut claim, "linkOrigin", input.link_origin.as_ref());
            set(&mut claim, "delegatedFrom", input.delegated_from.as_ref());
            set(&mut claim, "launchedFrom", input.launched_from.as_ref());
            set(&mut claim, "workflowRun", input.workflow_run.as_ref());
            if let Some(message) = &message {
                let mut message = message.clone();
                message.insert("workspaceStrategy".to_owned(), json!(strategy));
                claim.insert("initialMessage".to_owned(), Value::Object(message));
            }
            Value::Object(claim)
        };
        let claim_operation = if input.reuse_existing_thread {
            "update-thread"
        } else {
            "create-thread"
        };
        let claimed = self
            .dispatch(claim)
            .await
            .map_err(|error| failed(claim_operation, told(&error)).refused_with(&error))?;
        let thread_id = claimed
            .stored_events
            .iter()
            .find(|stored| stored.event.event_type().starts_with("thread."))
            .map_or_else(
                || candidate.clone(),
                |stored| stored.event.event_thread_id().clone(),
            );
        let claim_has_message = created_run(&claimed).is_some();
        // Only a fresh claim carrying the message owns this attempt's attachment copies.
        let verify = if claim_has_message && !claimed.replayed {
            "verify-thread"
        } else {
            "resolve-project"
        };
        let unverified = |detail: String| LaunchError {
            not_accepted: verify == "resolve-project",
            ..LaunchError::new(verify, detail, Some(&thread_id))
        };
        let committed = self
            .thread(&thread_id)
            .await
            .map_err(|error| unverified(told(&error)))?
            .filter(|thread| thread.project_id == input.project_id)
            .ok_or_else(|| unverified("Project identity changed.".to_owned()))?;

        let mut run_id = None;
        let mut sequence = None;
        let mut already_accepted = false;
        if let Some(message) = message {
            let dispatched =
                |detail: String| LaunchError::new("dispatch-message", detail, Some(&thread_id));
            let accepted = if claim_has_message {
                claimed.clone()
            } else {
                let command_id = CommandId::new(format!("{}:initial-message", input.command_id))
                    .map_err(|error| dispatched(error.to_string()))?;
                already_accepted = self
                    .dispatcher
                    .receipt(&command_id)
                    .await
                    .map_err(|error| LaunchError::early("read-receipt", told(&error)))?
                    .is_some();
                let mut send = message;
                send.insert("type".to_owned(), json!("message.dispatch"));
                send.insert("commandId".to_owned(), json!(command_id));
                send.insert("threadId".to_owned(), json!(thread_id));
                send.insert("modelSelection".to_owned(), json!(input.model_selection));
                send.insert(
                    "dispatchMode".to_owned(),
                    json!({ "type": "defer_start", "workspaceStrategy": strategy }),
                );
                send.insert("createdBy".to_owned(), json!(input.created_by));
                send.insert("creationSource".to_owned(), json!(input.creation_source));
                // An agent's launch can land on a thread that a replay created with broader
                // modes; the user's own clients launch into their own drafts, whatever they hold.
                let options = DispatchOptions {
                    mode_limit: (input.created_by == OrchestrationV2Actor::Agent)
                        .then_some((input.runtime_mode, input.interaction_mode)),
                    ..DispatchOptions::default()
                };
                let send =
                    command(Value::Object(send)).map_err(|error| dispatched(told(&error)))?;
                self.dispatcher
                    .dispatch_with(send, options)
                    .await
                    .map_err(|error| dispatched(told(&error)).refused_with(&error))?
            };
            already_accepted |= accepted.replayed;
            sequence = Some(accepted.sequence);
            run_id = created_run(&accepted);
            if run_id.is_none() {
                return Err(dispatched(
                    "Initial message was accepted without a durable run.".to_owned(),
                ));
            }
        }

        // A launch without a message has no run to resume: its retry prepares the worktree
        // again while the thread has none, as a failed or cancelled setup leaves it.
        let resumes_empty = run_id.is_none()
            && receipt.is_some()
            && matches!(strategy, WorkspaceStrategy::Worktree(_))
            && committed.worktree_path.is_none();
        if (run_id.is_some() || receipt.is_none() || resumes_empty)
            && let Some(reservation) = self.reserve(&input.command_id)
        {
            self.schedule_claimed(
                &input,
                &strategy,
                &committed,
                run_id.as_ref(),
                receipt.is_some(),
                resumes_empty,
                reservation,
            )
            .await
            .map_err(|error| LaunchError::new("update-thread", told(&error), Some(&thread_id)))?;
        }
        Ok(Launched {
            thread_id,
            run_id,
            // An attempt that failed after claiming the thread recorded nothing, so only a
            // repeat of the final write counts as resumed.
            resumed: if input.initial_message.is_none() {
                receipt.is_some() || claimed.replayed
            } else {
                already_accepted
            },
            sequence,
        })
    }

    async fn validate_reusable(
        &self,
        thread_id: &ThreadId,
        project_id: &ProjectId,
    ) -> Result<(), String> {
        let (id, project_id) = (thread_id.clone(), project_id.clone());
        let empty = self
            .dispatcher
            .env
            .store
            .read(move |conn| {
                let Some(thread) = View::new(conn).thread(&id)? else {
                    return Ok(false);
                };
                if thread.project_id != project_id
                    || thread.archived_at.is_some()
                    || thread.deleted_at.is_some()
                {
                    return Ok(false);
                }
                let used: bool = conn
                    .prepare_cached(
                        "SELECT EXISTS (SELECT 1 FROM messages WHERE thread_id = ?1)
                             OR EXISTS (SELECT 1 FROM runs WHERE thread_id = ?1)",
                    )?
                    .query_row([id.as_str()], |row| row.get(0))?;
                Ok(!used)
            })
            .await
            .map_err(|error| told(&error))?;
        if empty {
            Ok(())
        } else {
            Err("Only an empty active thread in the target project can change workspace during launch.".to_owned())
        }
    }

    /// A launch in the project's folder that names no branch records the folder's checkout, as
    /// the composer does.
    async fn launch_branch(
        &self,
        strategy: &WorkspaceStrategy,
        workspace_root: &str,
    ) -> Option<String> {
        match strategy {
            WorkspaceStrategy::Root(root) if root.branch.is_none() => {
                self.current_branch(workspace_root).await
            }
            WorkspaceStrategy::Root(root) => root.branch.clone(),
            WorkspaceStrategy::ExistingWorktree(existing) => existing.branch.clone(),
            WorkspaceStrategy::Worktree(worktree) => worktree.branch.clone(),
        }
    }

    /// The first message as both `thread.create` and `message.dispatch` carry it.
    fn message_fields(
        &self,
        input: &LaunchInput,
        message: &InitialMessage,
        thread_id: &ThreadId,
    ) -> Result<Map<String, Value>, LaunchError> {
        let message_id = match &message.message_id {
            Some(message_id) => message_id.clone(),
            None => MessageId::new(self.dispatcher.env.ids.allocate(IdRequest::Message {
                thread_id,
                ordinal: 1,
            }))
            .map_err(|error| LaunchError::new("dispatch-message", error, Some(thread_id)))?,
        };
        let mut fields = Map::new();
        fields.insert("messageId".to_owned(), json!(message_id));
        fields.insert("text".to_owned(), json!(message.text));
        fields.insert("attachments".to_owned(), json!(message.attachments));
        set(
            &mut fields,
            "scheduledTaskId",
            message.scheduled_task_id.as_ref(),
        );
        set(
            &mut fields,
            "senderThreadId",
            message.sender_thread_id.as_ref(),
        );
        set(&mut fields, "linkedSender", message.linked_sender.as_ref());
        set(&mut fields, "context", message.context.as_ref());
        set(&mut fields, "outputSchema", message.output_schema.as_ref());
        set(
            &mut fields,
            "titleSeed",
            input.generate_title.then_some(&input.title),
        );
        Ok(fields)
    }

    /// Prepares what the accepted launch asked for, which a retry's own defaults may not be.
    #[allow(clippy::too_many_arguments)]
    async fn schedule_claimed(
        &self,
        input: &LaunchInput,
        strategy: &WorkspaceStrategy,
        committed: &OrchestrationV2AppThread,
        run_id: Option<&RunId>,
        repeated: bool,
        resumes_empty: bool,
        reservation: Reservation,
    ) -> Result<(), Error> {
        let thread_id = &committed.id;
        // An overlapping retry may have bound a worktree since the claim was read; only a read
        // under the reservation is current.
        if resumes_empty
            && self
                .thread(thread_id)
                .await?
                .is_none_or(|thread| thread.worktree_path.is_some())
        {
            return Ok(());
        }
        let run = match run_id {
            Some(run_id) => match self.run(thread_id, run_id).await? {
                Some(run) if run.status == RunStatus::Preparing => Some(run),
                _ => return Ok(()),
            },
            None => None,
        };
        let bound = match &run {
            Some(_) => self
                .thread(thread_id)
                .await?
                .and_then(|thread| thread.worktree_path),
            None => None,
        };
        let accepted = run
            .as_ref()
            .and_then(|run| run.workspace_preparation.clone());
        let prepared = match (&accepted, repeated) {
            (
                Some(
                    accepted @ (WorkspaceStrategy::Worktree(_)
                    | WorkspaceStrategy::ExistingWorktree(_)),
                ),
                true,
            ) => accepted.clone(),
            (Some(accepted @ WorkspaceStrategy::Root(root)), true) => match &bound {
                Some(path) => serde_json::from_value(json!({
                    "type": "existing_worktree",
                    "worktreePath": path,
                    "branch": root.branch,
                }))
                .unwrap_or_else(|_| accepted.clone()),
                None => accepted.clone(),
            },
            _ => strategy.clone(),
        };
        // The accepted run's message says who asked: a repeated request may name someone else.
        let message = match &run {
            Some(run) => self.message(thread_id, &run.user_message_id).await?,
            None => None,
        };
        let asked_by_agent = match &message {
            Some(message) => (message.created_by == OrchestrationV2Actor::Agent)
                .then(|| message.sender_thread_id.clone()),
            None => (input.created_by == OrchestrationV2Actor::Agent).then(|| {
                input
                    .initial_message
                    .as_ref()
                    .and_then(|message| message.sender_thread_id.clone())
            }),
        };
        // The earlier attempt's workspace commands are recorded, so a resumed setup needs ids
        // of its own to bind the new worktree.
        let command_id = if resumes_empty {
            CommandId::new(format!(
                "{}:resume:{}",
                input.command_id,
                branch::random_hex(16)
            ))
            .map_err(|error| Error::StoredRecord {
                table: "launch",
                cause: error.to_string(),
            })?
        } else {
            input.command_id.clone()
        };
        let preparation = Preparation {
            command_id,
            project_id: input.project_id.clone(),
            strategy: prepared,
            model_selection: committed.model_selection.clone(),
            message: input
                .initial_message
                .as_ref()
                .map(|message| PreparedMessage {
                    text: message.text.clone(),
                    attachments: message.attachments.clone(),
                    context: message.context.clone(),
                    scheduled: message.scheduled_task_id.is_some(),
                }),
            link_origin: committed.link_origin.clone(),
            project_check_started_at: input.project_check_started_at.clone(),
            reused_base_ref: None,
            asked_by_agent,
        };
        self.schedule(preparation, thread_id.clone(), run_id.cloned(), reservation);
        Ok(())
    }

    /// `prepared-run.retry`: the command, then the preparation it asks for.
    ///
    /// # Errors
    ///
    /// Why the command was refused.
    pub async fn retry_preparation(
        &self,
        command_id: CommandId,
        thread_id: ThreadId,
        run_id: RunId,
    ) -> Result<DispatchResult, Error> {
        let launches = self.clone();
        let retry = self.setups.track_workspace_retry(&thread_id);
        let attempt = tokio::spawn(async move {
            // The interrupted preparation can still be removing its checkout.
            let interrupted = launches
                .run(&thread_id, &run_id)
                .await?
                .is_some_and(|run| run.status == RunStatus::Interrupted);
            if interrupted {
                tokio::select! {
                    () = launches.setups.workspace_released(&thread_id) => {}
                    () = retry.stopped() => {}
                }
            }
            let dispatched = launches
                .dispatcher
                .dispatch_retry(
                    command(json!({
                        "type": "prepared-run.retry",
                        "commandId": command_id,
                        "threadId": thread_id,
                        "runId": run_id,
                    }))?,
                    &retry,
                )
                .await?;
            launches.prepare_run(command_id, thread_id, run_id).await;
            Ok(dispatched)
        });
        match attempt.await {
            Ok(result) => result,
            Err(error) => std::panic::resume_unwind(error.into_panic()),
        }
    }

    /// Prepares the workspace of a run that is stored as preparing. A failure is stored on the
    /// run.
    pub async fn prepare_run(&self, command_id: CommandId, thread_id: ThreadId, run_id: RunId) {
        if let Err(error) = self.schedule_run(&command_id, &thread_id, &run_id).await {
            let detail = told(&error);
            self.fail_run(&command_id, &thread_id, Some(&run_id), &detail, false)
                .await;
        }
    }

    async fn schedule_run(
        &self,
        command_id: &CommandId,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<(), Error> {
        let Some(run) = self
            .run(thread_id, run_id)
            .await?
            .filter(|run| run.status == RunStatus::Preparing)
        else {
            return Ok(());
        };
        let Some(accepted) = run.workspace_preparation.clone() else {
            return Ok(());
        };
        let Some(reservation) = self.reserve(command_id) else {
            return Ok(());
        };
        let Some(thread) = self.thread(thread_id).await? else {
            return Ok(());
        };
        let message = self.message(thread_id, &run.user_message_id).await?;
        let reuse = match (&accepted, &thread.worktree_path, &thread.branch) {
            (WorkspaceStrategy::Worktree(worktree), Some(path), Some(branch)) => {
                let existing = serde_json::from_value(json!({
                    "type": "existing_worktree",
                    "worktreePath": path,
                    "branch": branch,
                }))
                .map_err(|error| Error::StoredRecord {
                    table: "threads",
                    cause: error.to_string(),
                })?;
                Some((existing, worktree.base_ref.clone()))
            }
            _ => None,
        };
        let (strategy, reused_base_ref) = match reuse {
            Some((strategy, base_ref)) => (strategy, Some(base_ref)),
            None => (accepted, None),
        };
        // Who sent the run's message asked for the run; preparing it again asks for the same.
        let sender = message
            .as_ref()
            .and_then(|message| message.sender_thread_id.clone());
        let agent = message
            .as_ref()
            .map_or(&thread.created_by, |message| &message.created_by)
            == &OrchestrationV2Actor::Agent;
        let preparation = Preparation {
            command_id: command_id.clone(),
            project_id: thread.project_id.clone(),
            strategy,
            model_selection: thread.model_selection.clone(),
            message: message.map(|message| PreparedMessage {
                text: message.text,
                attachments: message.attachments,
                context: message.context,
                scheduled: message.scheduled_task_id.is_some(),
            }),
            link_origin: thread.link_origin.clone(),
            project_check_started_at: None,
            reused_base_ref,
            asked_by_agent: agent.then_some(sender),
        };
        self.schedule(
            preparation,
            thread_id.clone(),
            Some(run_id.clone()),
            reservation,
        );
        Ok(())
    }

    async fn message(
        &self,
        thread_id: &ThreadId,
        message_id: &MessageId,
    ) -> Result<Option<vanish_contracts::OrchestrationV2ConversationMessage>, Error> {
        let (thread_id, message_id) = (thread_id.clone(), message_id.clone());
        self.dispatcher
            .env
            .store
            .read(move |conn| {
                Ok(View::new(conn)
                    .message(&message_id)?
                    .filter(|message| message.thread_id == thread_id))
            })
            .await
    }
}
