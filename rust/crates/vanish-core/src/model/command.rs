//! Every command the core takes: those a client may send
//! ([`OrchestrationV2Command`]) and those only the server sends ([`ServerCommand`], today's
//! `OrchestrationV2InternalCommand`).

use serde::de::Error as _;
use serde::ser::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use vanish_contracts::{
    AuthMcpClientAccess, CommandId, EnvironmentId, MessageId, ModelSelection,
    MonitorNotificationSourcePullRequestSection, NodeId, OrchestrationV2Command,
    OrchestrationV2CommandRunInterrupt, OrchestrationV2HandoffRequestStatus,
    OrchestrationV2LinkRequestStatus, OrchestrationV2Notification, OrchestrationV2RemoteTaskChild,
    OrchestrationV2SecretRequestField, OrchestrationV2SecretRequestStatus,
    OrchestrationV2ThreadHandoff, ProjectIconOverride, ProjectId, ProjectScript,
    ProjectTrackedFolder, ProviderDriverKind, ProviderThreadId, ProviderTurnId, RunId,
    RuntimeRequestId, ThreadEnvMode, ThreadId, ThreadPullRequestWatch, TurnItemId, lit,
};

/// One command. Its JSON is today's: an object tagged with `type`.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Client(Box<OrchestrationV2Command>),
    Server(Box<ServerCommand>),
}

impl From<OrchestrationV2Command> for Command {
    fn from(command: OrchestrationV2Command) -> Self {
        Self::Client(Box::new(command))
    }
}

impl From<ServerCommand> for Command {
    fn from(command: ServerCommand) -> Self {
        Self::Server(Box::new(command))
    }
}

macro_rules! server_commands {
    ($($(#[$doc:meta])* $variant:ident($name:literal, $thread:ident) {
        $($(#[$attr:meta])* $field:ident: $type:ty,)*
    })*) => {
        /// Commands a client cannot send.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type")]
        pub enum ServerCommand {
            $($(#[$doc])* #[serde(rename = $name, rename_all = "camelCase")] $variant {
                command_id: CommandId,
                $($(#[$attr])* $field: $type,)*
            },)*
            /// `run.interrupt` with `allowAlreadySettled: true`: a run that already ended is
            /// accepted and nothing happens. [`Command`] reads and writes it in that form.
            #[serde(skip)]
            InterruptIfRunning(Box<OrchestrationV2CommandRunInterrupt>),
        }

        /// The `type` of every [`ServerCommand`].
        const SERVER_TYPES: &[&str] = &[$($name),*];

        impl ServerCommand {
            #[must_use]
            pub fn type_name(&self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => $name,)*
                    Self::InterruptIfRunning(_) => "run.interrupt",
                }
            }

            #[must_use]
            pub fn command_id(&self) -> &CommandId {
                match self {
                    $(Self::$variant { command_id, .. } => command_id,)*
                    Self::InterruptIfRunning(command) => &command.command_id,
                }
            }

            /// The thread whose lock and receipt the command belongs to.
            #[must_use]
            pub fn thread_id(&self) -> &ThreadId {
                match self {
                    $(Self::$variant { $thread, .. } => $thread,)*
                    Self::InterruptIfRunning(command) => &command.thread_id,
                }
            }
        }
    };
}

server_commands! {
    RunOutputSubmit("run.output.submit", thread_id) {
        thread_id: ThreadId,
        run_id: RunId,
        value: Value,
    }
    ThreadWorkspaceMove("thread.workspace.move", thread_id) {
        thread_id: ThreadId,
        project_id: ProjectId,
        worktree_path: Option<String>,
        expected_project_id: ProjectId,
        expected_worktree_path: Option<String>,
    }
    ThreadProjectAdoptFolder("thread.project.adopt-folder", thread_id) {
        thread_id: ThreadId,
        project_id: ProjectId,
    }
    ThreadPullRequestWatchChecksReopen("thread.pull-request-watch.checks-reopen", thread_id) {
        thread_id: ThreadId,
        #[serde(skip_serializing_if = "Option::is_none")]
        after_push: Option<bool>,
    }
    ThreadPullRequestWatchSync("thread.pull-request-watch.sync", thread_id) {
        thread_id: ThreadId,
        #[serde(flatten)]
        watch: Box<PullRequestWatchRead>,
        #[serde(skip_serializing_if = "Option::is_none")]
        others: Option<Vec<PullRequestWatchRead>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        wake: Option<Box<PullRequestWake>>,
    }
    ThreadLinkOriginAdopt("thread.link-origin.adopt", thread_id) {
        thread_id: ThreadId,
    }
    ThreadHandoffUpdate("thread.handoff.update", thread_id) {
        thread_id: ThreadId,
        /// `pending`, `departing`, `departed`, `failed` or null.
        expected: Option<String>,
        handoff: Option<Box<OrchestrationV2ThreadHandoff>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        accept_request_id: Option<TurnItemId>,
    }
    DelegatedTaskRemoteRequest("delegated_task.remote.request", parent_thread_id) {
        parent_thread_id: ThreadId,
        parent_run_id: RunId,
        parent_node_id: NodeId,
        task: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        driver: ProviderDriverKind,
        model_selection: Box<ModelSelection>,
        remote_child: Box<OrchestrationV2RemoteTaskChild>,
        /// `always` or `settled_only`.
        #[serde(skip_serializing_if = "Option::is_none")]
        completion_wake: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        queued: Option<bool>,
    }
    DelegatedTaskRemoteStart("delegated_task.remote.start", parent_thread_id) {
        parent_thread_id: ThreadId,
        task_id: NodeId,
    }
    DelegatedTaskRemoteComplete("delegated_task.remote.complete", parent_thread_id) {
        parent_thread_id: ThreadId,
        task_id: NodeId,
        /// `completed`, `failed`, `cancelled` or `interrupted`.
        status: String,
        result: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        executed_model: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        remote_result_run_id: Option<RunId>,
        /// `ran-out` or `stopped`.
        #[serde(skip_serializing_if = "Option::is_none")]
        stopped_there: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stop_count: Option<u64>,
    }
    DelegatedTaskRemoteStop("delegated_task.remote.stop", parent_thread_id) {
        parent_thread_id: ThreadId,
        task_id: NodeId,
    }
    /// A reaction: gives the child's finished tasks to the parent.
    DelegatedTaskFinalize("delegated_task.finalize", parent_thread_id) {
        parent_thread_id: ThreadId,
        child_thread_id: ThreadId,
        /// The child's run that just changed: an open follow-up's task reads as it does.
        #[serde(skip_serializing_if = "Option::is_none")]
        sync_run_id: Option<RunId>,
        /// A continuation just declined, so the task no longer waits for it.
        #[serde(skip_serializing_if = "Option::is_none")]
        settled_continuation_of: Option<RunId>,
    }
    /// A reaction: the run that carried a completion wake ended.
    DelegatedTaskDeliverySettle("delegated_task.completion-delivery.settle", parent_thread_id) {
        parent_thread_id: ThreadId,
        run_id: RunId,
    }
    /// A reaction: a run ended without reading a wake steered into it.
    DelegatedTaskDeliveryReopen("delegated_task.completion-delivery.reopen", parent_thread_id) {
        parent_thread_id: ThreadId,
        run_id: RunId,
    }
    /// A reaction: a finished delegated task lets its provider sessions go.
    DelegatedTaskSessionsRelease("delegated_task.sessions.release", thread_id) {
        thread_id: ThreadId,
    }
    /// A reaction: a completed run releases held messages nobody reviews.
    ThreadHoldsRelease("thread.holds.release", thread_id) {
        thread_id: ThreadId,
        completed_run_id: RunId,
    }
    /// A reaction: a restart continuation failed before its prompt landed.
    RestartContinuationRetry("thread.restart-continuation.retry", thread_id) {
        thread_id: ThreadId,
        run_id: RunId,
    }
    CheckpointRollbackFail("checkpoint.rollback.fail", thread_id) {
        thread_id: ThreadId,
        request_id: CommandId,
        message: String,
    }
    RuntimeRequestDeliveryFail("runtime-request.delivery.fail", thread_id) {
        thread_id: ThreadId,
        request_id: RuntimeRequestId,
    }
    ThreadInterruptUnresponsive("thread.interrupt.unresponsive", thread_id) {
        thread_id: ThreadId,
        provider_thread_id: ProviderThreadId,
        provider_turn_id: ProviderTurnId,
    }
    ThreadBackgroundWorkSettle("thread.background-work.settle", thread_id) {
        thread_id: ThreadId,
        provider_thread_id: ProviderThreadId,
        provider_turn_id: ProviderTurnId,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// `{id, stoppedAt, outcome: {status, completedAt, result}}`
        #[serde(skip_serializing_if = "Option::is_none")]
        subagent: Option<Box<StoppedSubagent>>,
    }
    SecretRequestRecord("secret_request.record", thread_id) {
        thread_id: ThreadId,
        run_id: RunId,
        node_id: NodeId,
        turn_item_id: TurnItemId,
        label: String,
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        delivery: Option<lit::File>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fields: Option<Vec<OrchestrationV2SecretRequestField>>,
        secret_status: OrchestrationV2SecretRequestStatus,
    }
    HandoffRequestRecord("handoff_request.record", thread_id) {
        thread_id: ThreadId,
        run_id: RunId,
        node_id: NodeId,
        turn_item_id: TurnItemId,
        #[serde(skip_serializing_if = "Option::is_none")]
        environment_id: Option<EnvironmentId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        project_id: Option<ProjectId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        continuation_prompt: Option<String>,
        handoff_status: OrchestrationV2HandoffRequestStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        accepted_environment_id: Option<EnvironmentId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        accepted_label: Option<String>,
    }
    LinkRequestRecord("link_request.record", thread_id) {
        thread_id: ThreadId,
        run_id: RunId,
        node_id: NodeId,
        turn_item_id: TurnItemId,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        environment_id: Option<EnvironmentId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        requested_access: Option<AuthMcpClientAccess>,
        link_status: OrchestrationV2LinkRequestStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        linked_environment_id: Option<EnvironmentId>,
        #[serde(skip_serializing_if = "Option::is_none")]
        linked_label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        linked_access: Option<AuthMcpClientAccess>,
        #[serde(skip_serializing_if = "Option::is_none")]
        failure: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        answering_turn_item_ids: Option<Vec<TurnItemId>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        wake: Option<Box<LinkWake>>,
    }
}

/// One watch as a read of the pull request left it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestWatchRead {
    pub host: String,
    pub repository: String,
    pub number: u64,
    pub started_at: String,
    pub watch: Option<ThreadPullRequestWatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks_pending_before: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pushed_at_before: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_watch: Option<ThreadPullRequestWatch>,
    /// Only inside `others`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub includes_remarks: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestWake {
    pub message_id: MessageId,
    pub text: String,
    pub notification: OrchestrationV2Notification,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub includes_remarks: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sections: Option<Vec<MonitorNotificationSourcePullRequestSection>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkWake {
    pub message_id: MessageId,
    pub text: String,
    pub notification: OrchestrationV2Notification,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoppedSubagent {
    pub id: NodeId,
    pub stopped_at: vanish_contracts::DateTimeUtc,
    pub outcome: SubagentOutcome,
}

/// How a subagent its provider stopped ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentOutcome {
    /// `completed`, `failed` or `cancelled`.
    pub status: String,
    pub completed_at: vanish_contracts::DateTimeUtc,
    pub result: Option<String>,
}

/// What every client command shares. The first list holds the commands whose thread is
/// `thread_id`; the others name the field.
macro_rules! client_commands {
    (own: $($own:ident)*; other: $($other:ident => $field:ident)*) => {
        fn client_parts(command: &OrchestrationV2Command) -> (String, &CommandId, &ThreadId) {
            use OrchestrationV2Command as C;
            match command {
                $(C::$own(c) => (c.r#type.to_string(), &c.command_id, &c.thread_id),)*
                $(C::$other(c) => (c.r#type.to_string(), &c.command_id, &c.$field),)*
            }
        }
    };
}

client_commands! {
    own: ThreadStop ThreadCreate ThreadArchive ThreadUnarchive ThreadDelete ThreadSettle ThreadAutoSettle ThreadUnsettle ThreadSnooze ThreadUnsnooze ThreadAutoSettleSet ThreadPin ThreadUnpin ThreadTagSet ThreadGroupSet ThreadToolOverridesSet ThreadPinReorder ThreadActiveReorder ThreadVisit ThreadMarkUnread ThreadMetadataUpdate ThreadPullRequestLink ThreadPullRequestUnlink ThreadPullRequestLinkSync ThreadPullRequestWatch ThreadPullRequestSync ThreadTitleRegenerationComplete ThreadRuntimeModeSet ThreadInteractionModeSet ThreadModelSelectionSet ProviderSessionDetach MessageDispatch PreparedRunRelease NotificationDeliveryAccept PreparedRunProgress PreparedRunFail PreparedRunRetry SubagentStop RunInterrupt QueuedMessagePromoteToSteer QueueResume QueuedRunStart QueuedRunReorder QueuedRunCancel QueuedRunEdit RuntimeRequestRespond ThreadUserInputDismiss CheckpointRollback ProviderSwitch;
    other:
        ThreadFork => target_thread_id
        ThreadMergeBack => target_thread_id
        DelegatedTaskRequest => parent_thread_id
        DelegatedTaskWakePolicy => parent_thread_id
        DelegatedTaskCompletionDeliveryAcknowledge => parent_thread_id
        DelegatedTaskCompletionDeliveryDispose => parent_thread_id
        ThreadCreatedRecord => parent_thread_id
}

impl Command {
    /// The `type` on the wire.
    #[must_use]
    pub fn type_name(&self) -> String {
        match self {
            Self::Client(command) => client_parts(command).0,
            Self::Server(command) => command.type_name().to_owned(),
        }
    }

    #[must_use]
    pub fn command_id(&self) -> &CommandId {
        match self {
            Self::Client(command) => client_parts(command).1,
            Self::Server(command) => command.command_id(),
        }
    }

    /// The thread whose lock and receipt the command belongs to (`commandThreadId`): the parent
    /// of a delegated task or created-thread record, the target of a fork or merge back.
    #[must_use]
    pub fn thread_id(&self) -> &ThreadId {
        match self {
            Self::Client(command) => client_parts(command).2,
            Self::Server(command) => command.thread_id(),
        }
    }
}

impl Serialize for Command {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Client(command) => command.serialize(serializer),
            Self::Server(command) => match command.as_ref() {
                ServerCommand::InterruptIfRunning(interrupt) => {
                    let mut value = serde_json::to_value(interrupt).map_err(S::Error::custom)?;
                    if let Some(object) = value.as_object_mut() {
                        object.insert("allowAlreadySettled".to_owned(), Value::Bool(true));
                    }
                    value.serialize(serializer)
                }
                command => command.serialize(serializer),
            },
        }
    }
}

impl<'de> Deserialize<'de> for Command {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind == "run.interrupt" && value.get("allowAlreadySettled") == Some(&Value::Bool(true)) {
            let command = serde_json::from_value(value).map_err(D::Error::custom)?;
            return Ok(ServerCommand::InterruptIfRunning(Box::new(command)).into());
        }
        if SERVER_TYPES.contains(&kind) {
            ServerCommand::deserialize(value).map(Self::from)
        } else {
            OrchestrationV2Command::deserialize(value).map(Self::from)
        }
        .map_err(D::Error::custom)
    }
}

/// Tells an absent field from `null`.
fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// `ProjectCommands.ts`. A project command is not an orchestration command: it has its own
/// receipt fields and writes one application project event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ProjectCommand {
    #[serde(rename = "project.create", rename_all = "camelCase")]
    Create {
        command_id: CommandId,
        project_id: ProjectId,
        title: String,
        workspace_root: String,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        default_model_selection: Option<Option<ModelSelection>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scripts: Option<Vec<ProjectScript>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracked_folders: Option<Vec<ProjectTrackedFolder>>,
    },
    /// A field that is absent stays; `null` clears it.
    #[serde(rename = "project.meta.update", rename_all = "camelCase")]
    MetaUpdate {
        command_id: CommandId,
        project_id: ProjectId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        workspace_root: Option<String>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        default_model_selection: Option<Option<ModelSelection>>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        default_thread_env_mode: Option<Option<ThreadEnvMode>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_pull: Option<bool>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        favicon_path: Option<Option<String>>,
        #[serde(
            default,
            deserialize_with = "present",
            skip_serializing_if = "Option::is_none"
        )]
        project_icon: Option<Option<ProjectIconOverride>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scripts: Option<Vec<ProjectScript>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tracked_folders: Option<Vec<ProjectTrackedFolder>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pinned: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archived: Option<bool>,
    },
    #[serde(rename = "project.delete", rename_all = "camelCase")]
    Delete {
        command_id: CommandId,
        project_id: ProjectId,
    },
}

impl ProjectCommand {
    #[must_use]
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Create { .. } => "project.create",
            Self::MetaUpdate { .. } => "project.meta.update",
            Self::Delete { .. } => "project.delete",
        }
    }

    #[must_use]
    pub fn command_id(&self) -> &CommandId {
        match self {
            Self::Create { command_id, .. }
            | Self::MetaUpdate { command_id, .. }
            | Self::Delete { command_id, .. } => command_id,
        }
    }

    #[must_use]
    pub fn project_id(&self) -> &ProjectId {
        match self {
            Self::Create { project_id, .. }
            | Self::MetaUpdate { project_id, .. }
            | Self::Delete { project_id, .. } => project_id,
        }
    }
}
